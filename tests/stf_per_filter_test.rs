//! Verifies that the STF stretch is computed per filter and is identical for
//! every frame of the same filter.
use std::path::{Path, PathBuf};

use fits_inspector_lib::cache::ImageCache;
use fits_inspector_lib::preload::decode_stretch_and_cache;
use fits_inspector_lib::stretch::{stf_from_stats, FilterStfRegistry};
use fits_inspector_lib::types::{DebayerAlgorithm, StfPreset};

#[test]
fn registry_shares_one_stf_per_filter() {
    let reg = FilterStfRegistry::new(0.125);

    // Very different frame statistics within the same filter → identical STF.
    let (a, _) = reg.resolve("HA", Path::new("ha1.fits"), 0.05, 0.002);
    let (b, _) = reg.resolve("HA", Path::new("ha2.fits"), 0.20, 0.010);
    assert_eq!(a, b);
    assert_eq!(a, stf_from_stats(0.05, 0.002, 0.125));
    assert_eq!(reg.reference_path("HA"), Some(PathBuf::from("ha1.fits")));

    // A different filter gets its own STF.
    let (l, _) = reg.resolve("L", Path::new("l1.fits"), 0.20, 0.010);
    assert_ne!(a, l);
}

#[test]
fn preset_and_reference_changes_invalidate_generation() {
    let reg = FilterStfRegistry::new(0.125);
    let (_, g0) = reg.resolve("R", Path::new("r1.fits"), 0.1, 0.005);

    reg.set_target_bg(StfPreset::Hard.default_target_background());
    let (strong, g1) = reg.resolve("R", Path::new("r2.fits"), 0.3, 0.02);
    assert_ne!(g0, g1);
    assert_eq!(strong, stf_from_stats(0.1, 0.005, 0.20)); // still r1's stats
    assert!(!reg.commit_if_current(g0, || panic!("stale stretch must not be committed")));

    reg.set_reference("R", Path::new("r2.fits"), 0.3, 0.02);
    let (re_ref, g2) = reg.resolve("R", Path::new("r1.fits"), 0.1, 0.005);
    assert_ne!(g1, g2);
    assert_eq!(re_ref, stf_from_stats(0.3, 0.02, 0.20));
}

#[test]
fn presets_have_expected_target_backgrounds() {
    assert_eq!(StfPreset::Soft.default_target_background(), 0.08);
    assert_eq!(StfPreset::Normal.default_target_background(), 0.125);
    assert_eq!(StfPreset::Hard.default_target_background(), 0.20);
}

#[test]
fn preset_targets_are_user_adjustable_and_resettable() {
    let mut s = fits_inspector_lib::types::AppSettings::default();
    s.stf_preset = StfPreset::Hard;
    s.stf_targets[StfPreset::Hard.index()] = 0.3;
    assert_eq!(s.target_background(), 0.3);
    s.reset_stf_targets();
    assert_eq!(s.target_background(), 0.20);
}

#[test]
fn demo_frames_of_same_filter_share_stf() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("demo_fits");
    let b1 = dir.join("0002_2.36_MONO.fits");
    let b2 = dir.join("0002_2.41_MONO.fits");
    let osc = dir.join("0006_1.97_OSC.fits");
    if !(b1.exists() && b2.exists() && osc.exists()) {
        eprintln!("demo_fits not present, skipping");
        return;
    }

    let reg = FilterStfRegistry::new(0.125);
    let cache = ImageCache::new(8);
    let decode = |p: &Path| {
        decode_stretch_and_cache(p, DebayerAlgorithm::Bilinear, &reg, &cache).unwrap()
    };

    let img_b1 = decode(&b1);
    let img_b2 = decode(&b2);
    let img_osc = decode(&osc);

    assert_eq!(img_b1.filter_key, "B");
    assert_eq!(img_b2.filter_key, "B");
    assert_eq!(img_osc.filter_key, "HAOIII");

    // Same filter → identical STF, even though the frames' own statistics differ.
    assert_eq!(img_b1.stf_params, img_b2.stf_params);
    // Different filter → independently computed STF.
    assert_ne!(img_b1.stf_params, img_osc.stf_params);
    assert!(cache.contains(&b1) && cache.contains(&b2) && cache.contains(&osc));
}
