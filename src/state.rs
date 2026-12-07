use std::collections::{BTreeMap, HashMap};
use crate::{i18n::t, tf};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Datelike, Duration, Local, Utc};

use crate::decisions::{
    disk_decision, execute_renames, undo_renames, ApplyOutcome, Decision, Decisions, Rename,
};
use crate::flagging::{resolve_elongation, FlagLevel, FlagReport, UserLimits};
use crate::stretch::FilterStfRegistry;
use crate::types::{filter_sort_rank, normalize_filter_name, AppSettings, FrameMeta};

/// Which frames the frame list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListView {
    #[default]
    All,
    /// Flagged frames that are still kept.
    Flagged,
    Rejected,
}

/// One observing session (frames separated by less than the session gap threshold).
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub start: Option<DateTime<Utc>>,
    /// e.g. "Night of 20 Nov"
    pub label: String,
    /// e.g. "20 Nov"
    pub short_label: String,
}

#[derive(Debug, Clone)]
pub struct SessionGroup {
    pub session: usize,
    pub label: String,
    /// e.g. "12 × 120 s"
    pub summary: String,
    pub frames: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct FilterGroup {
    pub filter: String,
    pub count: usize,
    pub sessions: Vec<SessionGroup>,
}

/// Index used for frames without a timestamp.
pub const UNKNOWN_SESSION: usize = usize::MAX;

pub struct AppState {
    pub root_folder: Option<PathBuf>,
    /// Every image file found in the folder, in discovery order.
    pub files: Vec<PathBuf>,
    pub meta_map: HashMap<PathBuf, FrameMeta>,
    pub selected_path: Option<PathBuf>,
    /// Shared per-filter STF: all frames of one filter channel use identical stretch parameters.
    pub stf_registry: Arc<FilterStfRegistry>,
    pub settings: AppSettings,
    pub decisions: Decisions,
    pub user_limits: UserLimits,
    pub flags: FlagReport,
    /// `None` = all filters.
    pub filter_selection: Option<String>,
    pub list_view: ListView,
    /// Renames done by the last Apply, for Undo.
    pub last_apply: Option<Vec<Rename>>,
    pub sessions: Vec<SessionInfo>,
    session_of: HashMap<PathBuf, usize>,
    /// Frames of the selected filter(s), grouped filter → session, in time order.
    pub groups: Vec<FilterGroup>,
    /// Files whose header/statistics have not arrived yet.
    pub unanalyzed: Vec<PathBuf>,
    pub scanning: bool,
    pub total_to_scan: usize,
    pub scanned_count: usize,
    pub status_message: String,
    pub scroll_to_selected: bool,
    derived_dirty: bool,
}

impl AppState {
    pub fn new() -> Self {
        Self::with_settings(AppSettings::default())
    }

    pub fn with_settings(settings: AppSettings) -> Self {
        Self {
            root_folder: None,
            files: Vec::new(),
            meta_map: HashMap::new(),
            selected_path: None,
            stf_registry: Arc::new(FilterStfRegistry::new(settings.target_background())),
            settings,
            decisions: Decisions::default(),
            user_limits: UserLimits::default(),
            flags: FlagReport::default(),
            filter_selection: None,
            list_view: ListView::All,
            last_apply: None,
            sessions: Vec::new(),
            session_of: HashMap::new(),
            groups: Vec::new(),
            unanalyzed: Vec::new(),
            scanning: false,
            total_to_scan: 0,
            scanned_count: 0,
            status_message: String::new(),
            scroll_to_selected: false,
            derived_dirty: true,
        }
    }

    /// Clears everything folder-specific and starts over with `files`.
    pub fn reset_for_folder(&mut self, folder: PathBuf, files: Vec<PathBuf>) {
        self.root_folder = Some(folder);
        self.total_to_scan = files.len();
        self.scanned_count = 0;
        self.files = files;
        self.meta_map.clear();
        self.selected_path = None;
        self.decisions.clear();
        self.user_limits.clear_all();
        self.filter_selection = None;
        self.list_view = ListView::All;
        self.last_apply = None;
        self.mark_dirty();
    }

    pub fn add_meta(&mut self, meta: FrameMeta) {
        if !self.files.contains(&meta.path) {
            self.files.push(meta.path.clone());
        }
        self.meta_map.insert(meta.path.clone(), meta);
        // Derived data is recomputed at most once per UI frame (see `refresh_derived`).
        self.mark_dirty();
    }

    pub fn mark_dirty(&mut self) {
        self.derived_dirty = true;
    }

    /// Recomputes sessions, flags and groups if anything changed since the last call.
    pub fn refresh_derived(&mut self) {
        if !self.derived_dirty {
            return;
        }
        self.derived_dirty = false;
        self.compute_sessions();
        resolve_elongation(&mut self.meta_map);
        self.flags = FlagReport::compute(self.meta_map.values(), &self.user_limits);
        self.compute_groups();
    }

    fn compute_sessions(&mut self) {
        let mut timed: Vec<(&PathBuf, DateTime<Utc>)> = self
            .meta_map
            .iter()
            .filter_map(|(p, m)| m.date_obs.map(|t| (p, t)))
            .collect();
        timed.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(b.0)));

        let gap = Duration::seconds((self.settings.time_gap_threshold_mins * 60.0) as i64);
        let mut starts: Vec<DateTime<Utc>> = Vec::new();
        self.session_of.clear();
        let mut prev: Option<DateTime<Utc>> = None;
        for (path, t) in timed {
            if prev.map(|p| t - p > gap).unwrap_or(true) {
                starts.push(t);
            }
            prev = Some(t);
            self.session_of.insert(path.clone(), starts.len() - 1);
        }

        let multi_year = starts
            .first()
            .zip(starts.last())
            .map(|(a, b)| a.year() != b.year())
            .unwrap_or(false);
        self.sessions = starts
            .into_iter()
            .map(|start| {
                // An observing night is named after the evening it started (noon-to-noon, local time).
                let night = (start.with_timezone(&Local) - Duration::hours(12)).date_naive();
                let short = if multi_year {
                    night.format(t("%-d %b %Y")).to_string()
                } else {
                    night.format(t("%-d %b")).to_string()
                };
                SessionInfo { start: Some(start), label: tf!("Night of {}", short), short_label: short }
            })
            .collect();
    }

    pub fn session_of(&self, path: &Path) -> usize {
        self.session_of.get(path).copied().unwrap_or(UNKNOWN_SESSION)
    }

    pub fn session_label(&self, session: usize) -> &str {
        self.sessions.get(session).map(|s| s.label.as_str()).unwrap_or(t("Unknown date"))
    }

    pub fn session_short_label(&self, session: usize) -> &str {
        self.sessions.get(session).map(|s| s.short_label.as_str()).unwrap_or("—")
    }

    fn time_order(&self, a: &PathBuf, b: &PathBuf) -> std::cmp::Ordering {
        let ta = self.meta_map.get(a).and_then(|m| m.date_obs);
        let tb = self.meta_map.get(b).and_then(|m| m.date_obs);
        match (ta, tb) {
            (Some(x), Some(y)) => x.cmp(&y).then(a.cmp(b)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.cmp(b),
        }
    }

    fn compute_groups(&mut self) {
        // filter → session → frames
        let mut by_filter: BTreeMap<(u8, String), BTreeMap<usize, Vec<PathBuf>>> = BTreeMap::new();
        for (path, meta) in &self.meta_map {
            let filter = normalize_filter_name(meta.filter.as_deref());
            if self.filter_selection.as_ref().is_some_and(|f| *f != filter) {
                continue;
            }
            by_filter
                .entry(filter_sort_rank(&filter))
                .or_default()
                .entry(self.session_of(path))
                .or_default()
                .push(path.clone());
        }

        let mut groups = Vec::new();
        for ((_, filter), sessions) in by_filter {
            let mut count = 0;
            let mut session_groups = Vec::new();
            for (session, mut frames) in sessions {
                frames.sort_by(|a, b| self.time_order(a, b));
                count += frames.len();
                session_groups.push(SessionGroup {
                    session,
                    label: self.session_label(session).to_string(),
                    summary: self.exposure_summary(&frames),
                    frames,
                });
            }
            groups.push(FilterGroup { filter, count, sessions: session_groups });
        }
        self.groups = groups;

        let mut unanalyzed: Vec<PathBuf> =
            self.files.iter().filter(|p| !self.meta_map.contains_key(*p)).cloned().collect();
        unanalyzed.sort();
        self.unanalyzed = unanalyzed;
    }

    fn exposure_summary(&self, frames: &[PathBuf]) -> String {
        let exposures: Vec<Option<f64>> =
            frames.iter().map(|p| self.meta_map.get(p).and_then(|m| m.exposure)).collect();
        match exposures.first().copied().flatten() {
            Some(e) if exposures.iter().all(|x| *x == Some(e)) => {
                format!("{} × {}", frames.len(), format_exposure(e))
            }
            _ => tf!("{} frames", frames.len()),
        }
    }

    /// Filters present in the folder with frame counts, in astronomical order.
    pub fn detected_filters(&self) -> Vec<(String, usize)> {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for meta in self.meta_map.values() {
            *counts.entry(normalize_filter_name(meta.filter.as_deref())).or_insert(0) += 1;
        }
        let mut list: Vec<(String, usize)> = counts.into_iter().collect();
        list.sort_by_key(|(k, _)| filter_sort_rank(k));
        list
    }

    pub fn set_filter_selection(&mut self, filter: Option<String>) {
        if self.filter_selection != filter {
            self.filter_selection = filter;
            self.mark_dirty();
            self.refresh_derived();
        }
    }

    /// Whether `path` is shown under the current list view.
    pub fn passes_view(&self, path: &Path) -> bool {
        match self.list_view {
            ListView::All => true,
            ListView::Flagged => {
                self.flags.level(path) >= FlagLevel::Check && self.decisions.get(path) == Decision::Keep
            }
            ListView::Rejected => self.decisions.get(path) == Decision::Reject,
        }
    }

    /// All frames of the selected filter(s), in list order (ignores the list view).
    pub fn frames_in_selection(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self
            .groups
            .iter()
            .flat_map(|g| g.sessions.iter().flat_map(|s| s.frames.iter().cloned()))
            .collect();
        if self.filter_selection.is_none() {
            out.extend(self.unanalyzed.iter().cloned());
        }
        out
    }

    /// Frames shown in the list, in list order: the navigation order for Space / ↑ / ↓.
    pub fn visible_frames(&self) -> Vec<PathBuf> {
        self.frames_in_selection().into_iter().filter(|p| self.passes_view(p)).collect()
    }

    /// Frames of the selected filter(s) in time order, for the session strip and the Analyze chart.
    pub fn frames_by_time(&self) -> Vec<PathBuf> {
        let mut frames: Vec<PathBuf> = self
            .groups
            .iter()
            .flat_map(|g| g.sessions.iter().flat_map(|s| s.frames.iter().cloned()))
            .collect();
        frames.sort_by(|a, b| self.time_order(a, b));
        frames
    }

    /// Frames of the selected filter(s) as (filter, session, frames in time order) segments,
    /// in list order (filter → session). Used by the session strip and the Analyze chart.
    pub fn frame_segments(&self) -> Vec<(String, usize, Vec<PathBuf>)> {
        self.groups
            .iter()
            .flat_map(|g| g.sessions.iter().map(move |s| (g.filter.clone(), s.session, s.frames.clone())))
            .filter(|(_, _, frames)| !frames.is_empty())
            .collect()
    }

    pub fn select(&mut self, path: PathBuf) {
        self.selected_path = Some(path);
        self.scroll_to_selected = true;
    }

    fn step(&self, forward: bool) -> Option<PathBuf> {
        let frames = self.visible_frames();
        if frames.is_empty() {
            return None;
        }
        let pos = self.selected_path.as_ref().and_then(|s| frames.iter().position(|p| p == s));
        let idx = match pos {
            Some(i) if forward => (i + 1).min(frames.len() - 1),
            Some(i) => i.saturating_sub(1),
            None => 0,
        };
        frames.get(idx).cloned()
    }

    pub fn next_frame(&self) -> Option<PathBuf> {
        self.step(true)
    }

    pub fn prev_frame(&self) -> Option<PathBuf> {
        self.step(false)
    }

    /// The next flagged frame that is still kept (wrapping around), within the filter selection.
    pub fn next_flagged(&self) -> Option<PathBuf> {
        let frames = self.frames_in_selection();
        let start = self
            .selected_path
            .as_ref()
            .and_then(|s| frames.iter().position(|p| p == s))
            .map(|i| i + 1)
            .unwrap_or(0);
        (0..frames.len())
            .map(|k| &frames[(start + k) % frames.len()])
            .find(|p| {
                self.flags.level(p) >= FlagLevel::Check && self.decisions.get(p) == Decision::Keep
            })
            .cloned()
    }

    pub fn current_meta(&self) -> Option<&FrameMeta> {
        self.selected_path.as_ref().and_then(|p| self.meta_map.get(p))
    }

    pub fn set_decision(&mut self, path: &Path, decision: Decision) {
        self.decisions.set(path, decision);
    }

    /// (kept, rejected, still flagged) within the filter selection.
    pub fn decision_counts(&self) -> (usize, usize, usize) {
        let mut keep = 0;
        let mut reject = 0;
        let mut flagged = 0;
        for p in self.frames_in_selection() {
            match self.decisions.get(&p) {
                Decision::Keep => {
                    keep += 1;
                    if self.flags.level(&p) >= FlagLevel::Check {
                        flagged += 1;
                    }
                }
                Decision::Reject => reject += 1,
            }
        }
        (keep, reject, flagged)
    }

    /// Likely-bad frames in the filter selection that are still kept.
    pub fn likely_bad_kept(&self) -> Vec<PathBuf> {
        self.frames_in_selection()
            .into_iter()
            .filter(|p| {
                self.flags.level(p) == FlagLevel::LikelyBad && self.decisions.get(p) == Decision::Keep
            })
            .collect()
    }

    /// Updates every in-memory reference after a file was renamed on disk.
    pub fn rename_path(&mut self, old: &Path, new: &Path) {
        if let Some(p) = self.files.iter_mut().find(|p| *p == old) {
            *p = new.to_path_buf();
        }
        if let Some(mut meta) = self.meta_map.remove(old) {
            meta.path = new.to_path_buf();
            self.meta_map.insert(new.to_path_buf(), meta);
        }
        if let Some(s) = self.session_of.remove(old) {
            self.session_of.insert(new.to_path_buf(), s);
        }
        if self.selected_path.as_deref() == Some(old) {
            self.selected_path = Some(new.to_path_buf());
        }
        self.flags.rename_path(old, new);
        self.stf_registry.rename_path(old, new);
        for g in &mut self.groups {
            for s in &mut g.sessions {
                if let Some(p) = s.frames.iter_mut().find(|p| *p == old) {
                    *p = new.to_path_buf();
                }
            }
        }
        if let Some(p) = self.unanalyzed.iter_mut().find(|p| *p == old) {
            *p = new.to_path_buf();
        }
    }

    /// Renames every frame whose decision differs from the disk. Returns what happened.
    pub fn apply_decisions(&mut self) -> ApplyOutcome {
        let plans = self.decisions.pending_renames();
        let outcome = execute_renames(&plans);
        for r in &outcome.done {
            self.decisions.rename_path(&r.from, &r.to);
            self.rename_path(&r.from, &r.to);
        }
        self.last_apply = (!outcome.done.is_empty()).then(|| outcome.done.clone());
        outcome
    }

    /// Reverses the last Apply. The decisions stay, so the frames become pending again.
    pub fn undo_last_apply(&mut self) -> ApplyOutcome {
        let Some(done) = self.last_apply.take() else {
            return ApplyOutcome::default();
        };
        let outcome = undo_renames(&done);
        for r in &outcome.done {
            // r.from is the applied name, r.to the original one.
            let applied = disk_decision(&r.from);
            self.rename_path(&r.from, &r.to);
            self.decisions.set(&r.to, applied);
        }
        outcome
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

/// 120.0 → "120 s", 0.5 → "0.5 s"
pub fn format_exposure(seconds: f64) -> String {
    if (seconds - seconds.round()).abs() < 0.05 {
        format!("{:.0} s", seconds)
    } else {
        format!("{:.1} s", seconds)
    }
}
