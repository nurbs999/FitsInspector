use std::path::PathBuf;
use crate::i18n::t;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

// ─── Bad-File Marker ──────────────────────────────────────────────────────────

/// Prefix applied to the file name of frames marked as "bad" in the file list.
pub const BAD_PREFIX: &str = "BAD_";

/// True if a file name carries the "bad" marker prefix.
pub fn has_bad_prefix(file_name: &str) -> bool {
    file_name.starts_with(BAD_PREFIX)
}

// ─── Frame Metadata ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameMeta {
    pub path: PathBuf,
    pub object: Option<String>,
    pub filter: Option<String>,
    pub exposure: Option<f64>,   // seconds
    pub hfr: Option<f64>,
    pub median: Option<f64>,
    /// Sky background in ADU with stars and nebulae rejected (see `hfr::sky_background_from_samples`).
    #[serde(default)]
    pub sky_background: Option<f64>,
    #[serde(default)]
    pub snr: Option<f64>,
    pub star_count: Option<u32>,
    pub fwhm: Option<f64>,
    /// Elongation shown and judged (0.1 = round … 1 = line). Chosen per series from
    /// `eccentricity_contours` by `flagging::resolve_elongation`.
    pub eccentricity: Option<f64>,
    /// Elongation measured at the 5 % and the 10 % brightness contour.
    #[serde(default)]
    pub eccentricity_contours: [Option<f64>; 2],
    pub star_trails: bool,
    pub date_obs: Option<DateTime<Utc>>,
    pub width: u32,
    pub height: u32,
    pub bayer_pattern: BayerPattern,
    pub instrument: Option<String>,
    pub file_type: FileType,
    pub bitpix: i32,
    pub is_color: bool,
}

// ─── Filter Names ─────────────────────────────────────────────────────────────

/// Normalizes an optional filter string into an uppercase key (e.g. "L", "R", "G", "B", "HA").
pub fn normalize_filter_name(filter: Option<&str>) -> String {
    filter
        .map(|f| f.trim().to_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "NO_FILTER".to_string())
}

/// Astronomical sort order for filter channels: L -> R -> G -> B -> Ha -> OIII -> SII -> others.
pub fn filter_sort_rank(filter_key: &str) -> (u8, String) {
    let up = filter_key.trim().to_uppercase();
    let rank = match up.as_str() {
        "L" | "LUM" | "LUMINANCE" | "CLEAR" => 0,
        "R" | "RED" => 1,
        "G" | "GREEN" => 2,
        "B" | "BLUE" => 3,
        "HA" | "H-ALPHA" | "H_ALPHA" => 4,
        "OIII" | "O3" => 5,
        "SII" | "S2" => 6,
        "NO_FILTER" => 99,
        _ => 10,
    };
    (rank, up)
}

/// Human-friendly display name for a normalized filter key.
pub fn filter_display_name(filter_key: &str) -> String {
    match filter_key {
        "HA" | "H-ALPHA" | "H_ALPHA" => "Hα".to_string(),
        "NO_FILTER" => t("No filter").to_string(),
        // Dual-band filters such as "HaOIII" or "Ha-OIII".
        other if other.starts_with("HA") && other.contains("OIII") => "Hα/OIII".to_string(),
        other => other.to_string(),
    }
}

impl FrameMeta {
    pub fn display_name(&self) -> String {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("<unknown>")
            .to_string()
    }

    pub fn object_key(&self) -> String {
        self.object
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("<No Object>")
            .to_string()
    }
}

// ─── Bayer Pattern ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BayerPattern {
    #[default]
    None, // Monochrome or already debayered
    RGGB,
    BGGR,
    GRBG,
    GBRG,
}

impl BayerPattern {
    pub fn from_str(s: &str) -> Self {
        let clean = s.trim().to_uppercase().replace(['\'', '"', ' '], "");
        match clean.as_str() {
            "RGGB" => Self::RGGB,
            "BGGR" => Self::BGGR,
            "GRBG" => Self::GRBG,
            "GBRG" => Self::GBRG,
            _ => Self::None,
        }
    }

    pub fn is_bayer(&self) -> bool {
        !matches!(self, Self::None)
    }
}

// ─── Debayer Algorithm ───────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DebayerAlgorithm {
    #[default]
    MalvarHeCutler, // Higher quality demosaicing (MHC 5x5)
    Bilinear,       // Ultra fast 2x2 bilinear
}

// ─── File Type ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileType {
    Fits,
    Xisf,
}

impl FileType {
    pub fn from_path(path: &std::path::Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_lowercase().as_str() {
            "fits" | "fit" | "fts" => Some(Self::Fits),
            "xisf" => Some(Self::Xisf),
            _ => None,
        }
    }
}

// ─── Decoded Image ───────────────────────────────────────────────────────────

/// A decoded and stretched RGBA image ready for GPU texture upload.
#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub path: PathBuf,
    pub pixels: Vec<u8>, // RGBA 8-bit per channel
    pub width: u32,
    pub height: u32,
    pub raw_min: f32,
    pub raw_max: f32,
    pub raw_median: f32,
    pub raw_mad: f32,
    pub stf_params: StfParameters,
    /// Normalized filter key (e.g. "HA", "L", "NO_FILTER") whose shared STF was applied.
    pub filter_key: String,
}

impl DecodedImage {
    pub fn as_color_image(&self) -> egui::ColorImage {
        egui::ColorImage::from_rgba_unmultiplied(
            [self.width as usize, self.height as usize],
            &self.pixels,
        )
    }

    pub fn memory_size_bytes(&self) -> usize {
        self.pixels.len() + std::mem::size_of::<Self>()
    }
}

// ─── Screen Transfer Function (STF) ───────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StfParameters {
    pub shadows: f32,      // normalized [0, 1] clipping point
    pub midtones: f32,     // normalized [0, 1] non-linear stretch inflection (m)
    pub highlights: f32,   // normalized [0, 1] highlight clipping point
    pub target_bg: f32,    // target background level, default 0.125 or 0.25
}

impl Default for StfParameters {
    fn default() -> Self {
        Self {
            shadows: 0.0,
            midtones: 0.5,
            highlights: 1.0,
            target_bg: 0.125,
        }
    }
}

/// STF strength presets (target background level of the auto-stretch).
/// The target values are user-adjustable in Settings (`AppSettings::stf_targets`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StfPreset {
    Soft,
    #[default]
    Normal,
    Hard,
}

impl StfPreset {
    pub const ALL: [StfPreset; 3] = [StfPreset::Soft, StfPreset::Normal, StfPreset::Hard];

    /// Factory default target background.
    pub fn default_target_background(self) -> f32 {
        match self {
            StfPreset::Soft => 0.08,
            StfPreset::Normal => 0.125,
            StfPreset::Hard => 0.20,
        }
    }

    pub fn index(self) -> usize {
        match self {
            StfPreset::Soft => 0,
            StfPreset::Normal => 1,
            StfPreset::Hard => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StfPreset::Soft => t("Soft"),
            StfPreset::Normal => "Normal",
            StfPreset::Hard => t("Hard"),
        }
    }
}

// ─── Raw Image Buffer (Pre-Debayer / Pre-Stretch) ─────────────────────────────

#[derive(Debug, Clone)]
pub struct RawFrameData {
    pub path: PathBuf,
    pub meta: FrameMeta,
    pub data: Vec<f32>,    // Normalized [0.0, 1.0] or raw ADU
    pub width: u32,
    pub height: u32,
    pub channels: u8,      // 1 for mono/bayer, 3 for RGB planar
}

// ─── Application Settings ────────────────────────────────────────────────────

/// How the light/dark theme is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    /// Light during the configured daytime hours (OS local clock), dark otherwise.
    #[default]
    Auto,
    Light,
    Dark,
}

/// Persistent user settings (stored as JSON in the user's config directory).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme_mode: ThemeMode,
    /// Local hour (0..=23) at which Auto switches to the light theme.
    pub light_from_hour: u32,
    /// Local hour (0..=23) at which Auto switches back to the dark theme.
    pub light_until_hour: u32,
    pub debayer_algorithm: DebayerAlgorithm,
    pub stf_preset: StfPreset,
    /// Target background for Soft / Normal / Hard.
    pub stf_targets: [f32; 3],
    pub preload_depth: usize,
    /// Pause (minutes) between frames that starts a new session.
    pub time_gap_threshold_mins: f64,
    /// Most recently opened folders, newest first.
    pub recent_folders: Vec<PathBuf>,
    /// Analyze window position and size: [x, y, width, height].
    pub analyze_window: Option<[f32; 4]>,
    /// Main window position and size: [x, y, width, height] (not stored while maximized).
    pub main_window: Option<[f32; 4]>,
}

pub const MAX_RECENT_FOLDERS: usize = 5;

/// A remembered window geometry is only reused if it is plausible (e.g. not on a monitor
/// that has since been disconnected).
pub fn plausible_geometry(g: [f32; 4]) -> bool {
    let [x, y, w, h] = g;
    x > -200.0 && y > -200.0 && x < 10_000.0 && y < 10_000.0 && w >= 400.0 && h >= 300.0 && w < 20_000.0 && h < 20_000.0
}

impl AppSettings {
    pub fn target_background(&self) -> f32 {
        self.target_for(self.stf_preset)
    }

    pub fn target_for(&self, preset: StfPreset) -> f32 {
        self.stf_targets[preset.index()]
    }

    pub fn reset_stf_targets(&mut self) {
        self.stf_targets = StfPreset::ALL.map(|p| p.default_target_background());
    }

    /// Whether the light theme should be active at the given local hour.
    pub fn is_light_at_hour(&self, hour: u32) -> bool {
        match self.theme_mode {
            ThemeMode::Light => true,
            ThemeMode::Dark => false,
            ThemeMode::Auto => {
                let (from, until) = (self.light_from_hour, self.light_until_hour);
                if from <= until {
                    hour >= from && hour < until
                } else {
                    hour >= from || hour < until
                }
            }
        }
    }

    /// Moves `folder` to the front of the recent-folders list.
    pub fn remember_folder(&mut self, folder: &std::path::Path) {
        self.recent_folders.retain(|p| p != folder);
        self.recent_folders.insert(0, folder.to_path_buf());
        self.recent_folders.truncate(MAX_RECENT_FOLDERS);
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::Auto,
            light_from_hour: 7,
            light_until_hour: 19,
            debayer_algorithm: DebayerAlgorithm::MalvarHeCutler,
            stf_preset: StfPreset::Normal,
            stf_targets: StfPreset::ALL.map(|p| p.default_target_background()),
            preload_depth: 3,
            time_gap_threshold_mins: 180.0,
            recent_folders: Vec::new(),
            analyze_window: None,
            main_window: None,
        }
    }
}

// ─── Inter-Thread Messages ───────────────────────────────────────────────────

#[derive(Debug)]
pub enum AppMsg {
    HeaderScanned(FrameMeta),
    ScanProgress { scanned: usize, total: usize, current_file: String },
    ScanFinished { root: PathBuf },
    /// Full decoded image sent for the *selected* frame so the UI can display it immediately.
    ImageDecoded(std::sync::Arc<DecodedImage>),
    /// Lightweight signal that a background frame has been decoded and placed in the cache.
    /// The UI should check whether this path is currently selected and pull from cache if so.
    ImageReady(PathBuf),
    DecodeFailed { path: PathBuf, error: String },
}
