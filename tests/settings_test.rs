use fits_inspector_lib::settings_store::{load_from, save_to};
use fits_inspector_lib::types::{AppSettings, ThemeMode, MAX_RECENT_FOLDERS};
use std::path::PathBuf;

#[test]
fn auto_theme_is_light_during_configured_hours() {
    let s = AppSettings::default(); // Auto, light 07:00–19:00
    assert!(!s.is_light_at_hour(6));
    assert!(s.is_light_at_hour(7));
    assert!(s.is_light_at_hour(14));
    assert!(!s.is_light_at_hour(19));
    assert!(!s.is_light_at_hour(2));

    // Overnight range (e.g. a night-shift user) wraps around midnight.
    let wrap = AppSettings { light_from_hour: 22, light_until_hour: 6, ..AppSettings::default() };
    assert!(wrap.is_light_at_hour(23) && wrap.is_light_at_hour(3) && !wrap.is_light_at_hour(12));

    let dark = AppSettings { theme_mode: ThemeMode::Dark, ..AppSettings::default() };
    assert!(!dark.is_light_at_hour(12));
}

#[test]
fn recent_folders_are_deduplicated_and_capped() {
    let mut s = AppSettings::default();
    for i in 0..8 {
        s.remember_folder(&PathBuf::from(format!("/astro/{}", i)));
    }
    s.remember_folder(&PathBuf::from("/astro/3"));
    assert_eq!(s.recent_folders.len(), MAX_RECENT_FOLDERS);
    assert_eq!(s.recent_folders[0], PathBuf::from("/astro/3"));
    assert_eq!(s.recent_folders.iter().filter(|p| **p == PathBuf::from("/astro/3")).count(), 1);
}

#[test]
fn settings_round_trip_and_tolerate_missing_fields() {
    let dir = std::env::temp_dir().join(format!("fits_inspector_settings_{}", std::process::id()));
    let path = dir.join("settings.json");
    let mut s = AppSettings::default();
    s.theme_mode = ThemeMode::Light;
    s.stf_targets = [0.05, 0.1, 0.3];
    s.remember_folder(&PathBuf::from("/astro/m31"));
    save_to(&path, &s).unwrap();
    let loaded = load_from(&path);
    assert_eq!(loaded.theme_mode, ThemeMode::Light);
    assert_eq!(loaded.stf_targets, [0.05, 0.1, 0.3]);
    assert_eq!(loaded.recent_folders, vec![PathBuf::from("/astro/m31")]);

    // Older / partial files fall back to defaults for missing fields.
    std::fs::write(&path, r#"{"preload_depth": 5}"#).unwrap();
    let partial = load_from(&path);
    assert_eq!(partial.preload_depth, 5);
    assert_eq!(partial.light_from_hour, 7);

    // Unreadable files give defaults.
    std::fs::write(&path, "not json").unwrap();
    assert_eq!(load_from(&path).preload_depth, AppSettings::default().preload_depth);
    let _ = std::fs::remove_dir_all(&dir);
}
