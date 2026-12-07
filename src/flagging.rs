//! Pre-marking ("flagging") of frames whose quality metrics deviate from comparable frames.
//!
//! Flags are advice only: they never change a Keep/Reject decision by themselves.
//!
//! - Baseline: frames with the same filter and exposure time, across all sessions
//!   (see `docs/adr/0001-flag-baseline-across-sessions.md`; the grouping lives in [`baseline_key`]).
//! - Robust statistics: median and σ = 1.4826 · MAD (with a small relative floor).
//! - Elongation is the exception: it is judged on a fixed scale, independent of other frames
//!   (see `docs/adr/0002-absolute-elongation-limits.md`).
//! - One-sided: only the bad direction of each metric counts.
//! - Levels: 🟡 Check (> 2σ) and 🔴 Likely bad (> 3.5σ, or two metrics > 2σ).
//! - A user limit (set in the Analyze window) replaces the automatic rule for that filter and metric;
//!   frames beyond it are Likely bad.
use crate::{i18n::t, tf};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::types::{normalize_filter_name, FrameMeta};

pub const CHECK_SIGMA: f64 = 2.0;
pub const LIKELY_BAD_SIGMA: f64 = 3.5;
/// Groups smaller than this are never auto-flagged (not enough data).
pub const MIN_GROUP_SIZE: usize = 5;
/// σ is never smaller than this fraction of the median, so a very uniform session
/// does not flag frames over meaningless differences.
const MIN_RELATIVE_SIGMA: f64 = 0.04;

/// Fixed elongation limits (Check / Likely bad).
/// Calibrated on five hand-rated demo frames and 180 frames of NGC 7635 sorted by eye (ADR-0002).
pub const ELONGATION_CHECK: f64 = 0.35;
pub const ELONGATION_BAD: f64 = 0.50;

// ─── Metrics ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Metric {
    Fwhm,
    Stars,
    Eccentricity,
    Snr,
    Sky,
}

impl Metric {
    pub const ALL: [Metric; 5] = [
        Metric::Fwhm,
        Metric::Stars,
        Metric::Eccentricity,
        Metric::Snr,
        Metric::Sky,
    ];

    /// Metrics shown as numbers in the UI. SNR is computed and flagged, but only surfaces as a
    /// flag reason — its raw value is not meaningful to judge by eye.
    pub const SHOWN: [Metric; 4] = [Metric::Fwhm, Metric::Stars, Metric::Eccentricity, Metric::Sky];

    /// Display name, e.g. in the inspector and metric cards.
    pub fn label(self) -> &'static str {
        match self {
            Metric::Fwhm => "FWHM",
            Metric::Stars => t("Stars"),
            Metric::Eccentricity => t("Elongation"),
            Metric::Snr => t("Star SNR"),
            Metric::Sky => t("Sky background"),
        }
    }

    /// Short lowercase name used inside reason sentences.
    pub fn short(self) -> &'static str {
        match self {
            Metric::Fwhm => "FWHM",
            Metric::Stars => t("stars"),
            Metric::Eccentricity => t("elongation"),
            Metric::Snr => "SNR",
            Metric::Sky => t("sky"),
        }
    }

    /// True if a high value is bad (FWHM, eccentricity, sky); false if a low value is bad (stars, SNR).
    pub fn bad_when_high(self) -> bool {
        matches!(self, Metric::Fwhm | Metric::Eccentricity | Metric::Sky)
    }

    pub fn value(self, meta: &FrameMeta) -> Option<f64> {
        let v = match self {
            Metric::Fwhm => meta.fwhm,
            Metric::Stars => meta.star_count.map(|s| s as f64),
            Metric::Eccentricity => meta.eccentricity,
            Metric::Snr => meta.snr,
            Metric::Sky => meta.sky_background,
        }?;
        v.is_finite().then_some(v)
    }

    /// Formats a value of this metric for display (without unit).
    pub fn format(self, v: f64) -> String {
        match self {
            Metric::Fwhm => format!("{:.2}", v),
            Metric::Eccentricity => format!("{:.2}", v),
            Metric::Snr => format!("{:.3}", v),
            Metric::Stars | Metric::Sky => group_thousands(v.round() as i64),
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Metric::Fwhm => "px",
            _ => "",
        }
    }

    /// Plain-language explanation of what a bad value of this metric usually means.
    pub fn bad_meaning(self) -> &'static str {
        match self {
            Metric::Fwhm => t("stars are bloated (focus drift or poor seeing)"),
            Metric::Stars => t("fewer stars than usual (clouds or haze)"),
            Metric::Eccentricity => t("stars are elongated (tracking or wind)"),
            Metric::Snr => t("weak star signal (clouds, haze or double stars from a wobble)"),
            Metric::Sky => t("bright sky (twilight, moon or clouds)"),
        }
    }
}

/// 2087 → "2 087" (thin grouping used throughout the UI).
pub fn group_thousands(v: i64) -> String {
    let digits = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('\u{2009}');
        }
        out.push(ch);
    }
    if v < 0 {
        format!("−{}", out)
    } else {
        out
    }
}

// ─── Baselines ────────────────────────────────────────────────────────────────

/// Which frames a frame is compared against. ADR-0001: same filter and exposure, all sessions.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BaselineKey {
    pub filter: String,
    /// Exposure in tenths of a second (−1 when unknown).
    pub exposure_ds: i64,
}

pub fn baseline_key(meta: &FrameMeta) -> BaselineKey {
    BaselineKey {
        filter: normalize_filter_name(meta.filter.as_deref()),
        exposure_ds: meta.exposure.map(|e| (e * 10.0).round() as i64).unwrap_or(-1),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Baseline {
    pub median: f64,
    pub sigma: f64,
    pub count: usize,
}

impl Baseline {
    pub fn from_values(values: &mut [f64]) -> Option<Self> {
        if values.is_empty() {
            return None;
        }
        let median = median_of(values);
        let mut devs: Vec<f64> = values.iter().map(|v| (v - median).abs()).collect();
        let mad = median_of(&mut devs);
        let sigma = (mad * 1.4826).max(median.abs() * MIN_RELATIVE_SIGMA).max(1e-9);
        Some(Self { median, sigma, count: values.len() })
    }

    /// Deviation of `v` in σ, positive in the metric's bad direction.
    pub fn badness(&self, metric: Metric, v: f64) -> f64 {
        let d = (v - self.median) / self.sigma;
        if metric.bad_when_high() {
            d
        } else {
            -d
        }
    }

    /// The value at which `badness` reaches `sigmas`.
    pub fn threshold(&self, metric: Metric, sigmas: f64) -> f64 {
        if metric.bad_when_high() {
            self.median + sigmas * self.sigma
        } else {
            self.median - sigmas * self.sigma
        }
    }

    /// The "normal range" shown in the UI: median ± CHECK_SIGMA·σ.
    pub fn normal_range(&self) -> (f64, f64) {
        (
            self.median - CHECK_SIGMA * self.sigma,
            self.median + CHECK_SIGMA * self.sigma,
        )
    }
}

fn median_of(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        0.5 * (values[n / 2 - 1] + values[n / 2])
    }
}

/// Picks the elongation of every frame: measured at the 5 % contour, or at the 10 % contour for a
/// whole series (same [`baseline_key`]) in which no frame has enough stars for 5 %. The contours
/// are never mixed within a series, because 10 % hides faint tails and reads lower.
pub fn resolve_elongation(metas: &mut HashMap<PathBuf, FrameMeta>) {
    let measurable: HashSet<BaselineKey> =
        metas.values().filter(|m| m.eccentricity_contours[0].is_some()).map(baseline_key).collect();
    for meta in metas.values_mut() {
        let contour = if measurable.contains(&baseline_key(meta)) { 0 } else { 1 };
        meta.eccentricity = meta.eccentricity_contours[contour];
    }
}

/// Places an elongation on the σ scale of the other metrics, so that its fixed limits coincide with
/// [`CHECK_SIGMA`] and [`LIKELY_BAD_SIGMA`].
fn elongation_sigmas(v: f64) -> f64 {
    CHECK_SIGMA + (v - ELONGATION_CHECK) / (ELONGATION_BAD - ELONGATION_CHECK) * (LIKELY_BAD_SIGMA - CHECK_SIGMA)
}

// ─── User limits ──────────────────────────────────────────────────────────────

/// Limits the user dragged in the Analyze window, per filter and metric. A limit replaces the
/// automatic rule for that metric: frames beyond it (in the bad direction) are Likely bad.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UserLimits {
    limits: HashMap<(String, Metric), f64>,
}

impl UserLimits {
    pub fn get(&self, filter_key: &str, metric: Metric) -> Option<f64> {
        self.limits.get(&(filter_key.to_string(), metric)).copied()
    }

    pub fn set(&mut self, filter_key: &str, metric: Metric, value: f64) {
        self.limits.insert((filter_key.to_string(), metric), value);
    }

    pub fn clear(&mut self, filter_key: &str, metric: Metric) {
        self.limits.remove(&(filter_key.to_string(), metric));
    }

    pub fn clear_all(&mut self) {
        self.limits.clear();
    }

    pub fn is_beyond(metric: Metric, value: f64, limit: f64) -> bool {
        if metric.bad_when_high() {
            value > limit
        } else {
            value < limit
        }
    }
}

// ─── Flags ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub enum FlagLevel {
    #[default]
    None,
    Check,
    LikelyBad,
}

impl FlagLevel {
    pub fn label(self) -> &'static str {
        match self {
            FlagLevel::None => t("Looks good"),
            FlagLevel::Check => t("Check"),
            FlagLevel::LikelyBad => t("Likely bad"),
        }
    }
}

/// One metric of one frame that is off in its bad direction.
#[derive(Debug, Clone, PartialEq)]
pub struct Deviation {
    pub metric: Metric,
    /// `None`: too few stars to measure the elongation.
    pub value: Option<f64>,
    pub median: f64,
    /// Deviation in σ, in the bad direction (0 when no baseline exists). Elongation: equivalent on its fixed scale.
    pub sigmas: f64,
    pub level: FlagLevel,
    /// True when this deviation comes from a user limit rather than the automatic rule.
    pub by_user_limit: bool,
}

impl Deviation {
    /// Signed relative difference to the median in percent (e.g. +42.0).
    pub fn percent(&self) -> f64 {
        match self.value {
            Some(v) if self.median.abs() >= 1e-12 => (v - self.median) / self.median.abs() * 100.0,
            _ => 0.0,
        }
    }

    /// The fixed limit this elongation is beyond.
    pub fn fixed_limit(&self) -> f64 {
        if self.level == FlagLevel::LikelyBad { ELONGATION_BAD } else { ELONGATION_CHECK }
    }

    /// e.g. "FWHM +42%" or "elongation 0.52"
    pub fn short_text(&self) -> String {
        let Some(v) = self.value else {
            return t("too few stars").to_string();
        };
        if self.metric == Metric::Eccentricity {
            return format!("{} {}", self.metric.short(), self.metric.format(v));
        }
        let pct = self.percent();
        let sign = if pct >= 0.0 { "+" } else { "−" };
        format!("{} {}{:.0}%", self.metric.short(), sign, pct.abs())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrameFlag {
    pub level: FlagLevel,
    /// Flagged metrics, worst first.
    pub deviations: Vec<Deviation>,
    /// Largest bad-direction deviation in σ over all metrics (flagged or not; 0 if none).
    pub worst_sigmas: f64,
}

impl FrameFlag {
    /// Overall quality in 0.15..=1.0 for the session strip (1 = typical or better).
    pub fn quality(&self) -> f32 {
        if self.level == FlagLevel::LikelyBad {
            return 0.15 + 0.15 * (1.0 - ((self.worst_sigmas - LIKELY_BAD_SIGMA) / 4.0).clamp(0.0, 1.0)) as f32;
        }
        let q = 1.0 - (self.worst_sigmas / (LIKELY_BAD_SIGMA * 1.4)).clamp(0.0, 1.0);
        (0.3 + 0.7 * q as f32).clamp(0.15, 1.0)
    }

    /// e.g. "FWHM +42% · stars −38%"
    pub fn reason_short(&self) -> String {
        let parts: Vec<String> = self.deviations.iter().take(2).map(|d| d.short_text()).collect();
        parts.join(" · ")
    }

    /// e.g. "stars are bloated (FWHM 42% above median)"
    pub fn reason_sentence(&self) -> String {
        let Some(d) = self.deviations.first() else {
            return String::new();
        };
        let Some(v) = d.value else {
            return t("too few stars to measure the elongation").to_string();
        };
        let pct = d.percent().abs();
        let dir = if v >= d.median { t("above") } else { t("below") };
        if d.by_user_limit {
            tf!("{} beyond your limit", d.metric.label())
        } else if d.metric == Metric::Eccentricity {
            tf!("{} ({}, limit {})", d.metric.bad_meaning(), d.metric.format(v), d.metric.format(d.fixed_limit()))
        } else {
            tf!("{} ({} {}% {} median)", d.metric.bad_meaning(), d.metric.short(), format!("{:.0}", pct), dir)
        }
    }
}

/// Flags for every frame plus the baselines they were derived from.
#[derive(Debug, Clone, Default)]
pub struct FlagReport {
    flags: HashMap<PathBuf, FrameFlag>,
    baselines: HashMap<(BaselineKey, Metric), Baseline>,
}

static NO_FLAG: FrameFlag = FrameFlag {
    level: FlagLevel::None,
    deviations: Vec::new(),
    worst_sigmas: 0.0,
};

impl FlagReport {
    pub fn compute<'a>(metas: impl IntoIterator<Item = &'a FrameMeta>, limits: &UserLimits) -> Self {
        let metas: Vec<&FrameMeta> = metas.into_iter().collect();

        // 1. Baselines per (group, metric).
        let mut values: HashMap<(BaselineKey, Metric), Vec<f64>> = HashMap::new();
        for meta in &metas {
            let key = baseline_key(meta);
            for metric in Metric::ALL {
                if let Some(v) = metric.value(meta) {
                    values.entry((key.clone(), metric)).or_default().push(v);
                }
            }
        }
        let baselines: HashMap<(BaselineKey, Metric), Baseline> = values
            .into_iter()
            .filter_map(|(k, mut v)| Baseline::from_values(&mut v).map(|b| (k, b)))
            .collect();

        // 2. Per-frame flags.
        let mut flags = HashMap::with_capacity(metas.len());
        for meta in &metas {
            let key = baseline_key(meta);
            let mut deviations = Vec::new();
            let mut worst_sigmas: f64 = 0.0;

            for metric in Metric::ALL {
                let fixed_scale = metric == Metric::Eccentricity;
                let Some(v) = metric.value(meta) else {
                    // No star count either: the frame could not be analysed at all.
                    if fixed_scale && meta.star_count.is_some() {
                        worst_sigmas = worst_sigmas.max(CHECK_SIGMA);
                        deviations.push(Deviation {
                            metric,
                            value: None,
                            median: 0.0,
                            sigmas: CHECK_SIGMA,
                            level: FlagLevel::Check,
                            by_user_limit: false,
                        });
                    }
                    continue;
                };
                let baseline = baselines.get(&(key.clone(), metric));
                let sigmas = if fixed_scale {
                    elongation_sigmas(v)
                } else {
                    baseline.map(|b| b.badness(metric, v)).unwrap_or(0.0)
                };
                let median = baseline.map(|b| b.median).unwrap_or(v);
                let enough_data = fixed_scale || baseline.map(|b| b.count >= MIN_GROUP_SIZE).unwrap_or(false);
                if enough_data {
                    worst_sigmas = worst_sigmas.max(sigmas);
                }

                let level = match limits.get(&key.filter, metric) {
                    Some(limit) => {
                        if UserLimits::is_beyond(metric, v, limit) {
                            FlagLevel::LikelyBad
                        } else {
                            FlagLevel::None
                        }
                    }
                    None if !enough_data => FlagLevel::None,
                    None if fixed_scale && v >= ELONGATION_BAD => FlagLevel::LikelyBad,
                    None if fixed_scale && v >= ELONGATION_CHECK => FlagLevel::Check,
                    None if fixed_scale => FlagLevel::None,
                    // SNR is only an indirect alarm: alone it never makes a frame red.
                    None if sigmas > LIKELY_BAD_SIGMA && metric != Metric::Snr => FlagLevel::LikelyBad,
                    None if sigmas > CHECK_SIGMA => FlagLevel::Check,
                    None => FlagLevel::None,
                };

                if level != FlagLevel::None {
                    deviations.push(Deviation {
                        metric,
                        value: Some(v),
                        median,
                        sigmas,
                        level,
                        by_user_limit: limits.get(&key.filter, metric).is_some(),
                    });
                }
            }

            deviations.sort_by(|a, b| b.level.cmp(&a.level).then(b.sigmas.total_cmp(&a.sigmas)));

            let level = if deviations.iter().any(|d| d.level == FlagLevel::LikelyBad) || deviations.len() >= 2 {
                FlagLevel::LikelyBad
            } else if !deviations.is_empty() {
                FlagLevel::Check
            } else {
                FlagLevel::None
            };

            flags.insert(meta.path.clone(), FrameFlag { level, deviations, worst_sigmas });
        }

        Self { flags, baselines }
    }

    pub fn flag(&self, path: &Path) -> &FrameFlag {
        self.flags.get(path).unwrap_or(&NO_FLAG)
    }

    pub fn level(&self, path: &Path) -> FlagLevel {
        self.flag(path).level
    }

    pub fn baseline(&self, meta: &FrameMeta, metric: Metric) -> Option<Baseline> {
        self.baselines.get(&(baseline_key(meta), metric)).copied()
    }

    /// The baseline of the largest exposure group of a filter (used for filter-wide charts).
    pub fn dominant_baseline(&self, filter_key: &str, metric: Metric) -> Option<Baseline> {
        self.baselines
            .iter()
            .filter(|((k, m), _)| k.filter == filter_key && *m == metric)
            .map(|(_, b)| *b)
            .max_by_key(|b| b.count)
    }

    /// The automatic Likely-bad limit of a filter (`None` while there are too few frames).
    pub fn auto_limit(&self, filter_key: &str, metric: Metric) -> Option<f64> {
        if metric == Metric::Eccentricity {
            return Some(ELONGATION_BAD);
        }
        self.dominant_baseline(filter_key, metric)
            .filter(|b| b.count >= MIN_GROUP_SIZE)
            .map(|b| b.threshold(metric, LIKELY_BAD_SIGMA))
    }

    /// Re-keys a frame after an on-disk rename.
    pub fn rename_path(&mut self, old: &Path, new: &Path) {
        if let Some(f) = self.flags.remove(old) {
            self.flags.insert(new.to_path_buf(), f);
        }
    }

    pub fn count_at_least(&self, level: FlagLevel) -> usize {
        self.flags.values().filter(|f| f.level >= level).count()
    }
}
