pub mod analyze;
pub mod frame_list;
pub mod inspector;
pub mod settings_dialog;
pub mod theme;
pub mod viewer;
pub mod widgets;

use std::path::PathBuf;

use crate::decisions::Decision;

/// Everything a panel can ask the app to do. Panels only read state and emit actions;
/// the app applies them after drawing.
#[derive(Debug, Clone, PartialEq)]
pub enum UiAction {
    Select(PathBuf),
    /// Selection made in the frame list itself: the list must not scroll.
    SelectInList(PathBuf),
    Next,
    Prev,
    NextFlagged,
    /// Decision for the selected frame.
    Decide(Decision),
    DecidePath(PathBuf, Decision),
    RejectAllLikelyBad,
    RequestApply,
    Undo,
    OpenFolderDialog,
    OpenFolder(PathBuf),
    SetFilter(Option<String>),
    SetListView(crate::state::ListView),
    ToggleAnalyze,
    OpenSettings,
    ToggleTheme,
    /// The selected frame becomes the stretch reference of its filter.
    UseStretchForFilter,
    SetStretch(crate::types::StfPreset),
    /// Shared STF settings changed: re-stretch everything.
    StfChanged,
    /// Set (Some) or clear (None) a user limit for a filter and metric.
    SetLimit(String, crate::flagging::Metric, Option<f64>),
    ClearCache,
    Fit,
    OneToOne,
}
