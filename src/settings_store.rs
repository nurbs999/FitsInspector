//! Loads and saves `AppSettings` as JSON in the per-user config directory:
//! - Windows: `%APPDATA%\FitsInspector\settings.json`
//! - macOS:   `~/Library/Application Support/FitsInspector/settings.json`
//! - Linux:   `$XDG_CONFIG_HOME/fits-inspector/settings.json` or `~/.config/fits-inspector/settings.json`
use std::path::{Path, PathBuf};

use crate::types::AppSettings;

pub fn default_settings_path() -> Option<PathBuf> {
    let env_dir = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    let dir = if cfg!(windows) {
        env_dir("APPDATA").map(|p| p.join("FitsInspector"))
    } else if cfg!(target_os = "macos") {
        env_dir("HOME").map(|p| p.join("Library/Application Support/FitsInspector"))
    } else {
        env_dir("XDG_CONFIG_HOME")
            .or_else(|| env_dir("HOME").map(|p| p.join(".config")))
            .map(|p| p.join("fits-inspector"))
    }?;
    Some(dir.join("settings.json"))
}

/// Settings from `path`, or defaults if the file is missing or unreadable.
pub fn load_from(path: &Path) -> AppSettings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_to(path: &Path, settings: &AppSettings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

pub fn load() -> AppSettings {
    default_settings_path().map(|p| load_from(&p)).unwrap_or_default()
}

pub fn save(settings: &AppSettings) {
    if let Some(p) = default_settings_path() {
        if let Err(e) = save_to(&p, settings) {
            log::warn!("Could not save settings to {}: {}", p.display(), e);
        }
    }
}
