use fits_inspector_lib::decisions::{disk_decision, target_path, Decision, Decisions};
use fits_inspector_lib::state::AppState;
use fits_inspector_lib::types::{BayerPattern, FileType, FrameMeta};
use std::path::{Path, PathBuf};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fits_inspector_decisions_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn meta(path: &Path) -> FrameMeta {
    FrameMeta {
        path: path.to_path_buf(),
        object: None,
        filter: Some("B".into()),
        exposure: Some(120.0),
        hfr: None,
        median: None,
        sky_background: None,
        snr: None,
        star_count: None,
        fwhm: None,
        eccentricity: None,
        eccentricity_contours: [None; 2],
        star_trails: false,
        date_obs: None,
        width: 1,
        height: 1,
        bayer_pattern: BayerPattern::None,
        instrument: None,
        file_type: FileType::Fits,
        bitpix: 16,
        is_color: false,
    }
}

#[test]
fn bad_prefix_means_rejected_and_nothing_pending() {
    let d = Decisions::default();
    assert_eq!(d.get(Path::new("x/BAD_a.fits")), Decision::Reject);
    assert_eq!(d.get(Path::new("x/a.fits")), Decision::Keep);
    assert_eq!(d.pending_count(), 0);
    assert_eq!(disk_decision(Path::new("BAD_a.fits")), Decision::Reject);
}

#[test]
fn decisions_are_pending_until_they_match_disk() {
    let mut d = Decisions::default();
    let p = Path::new("x/a.fits");
    d.set(p, Decision::Reject);
    assert!(d.is_pending(p));
    let plans = d.pending_renames();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].to, PathBuf::from("x/BAD_a.fits"));

    // Changing your mind back clears the pending change.
    d.set(p, Decision::Keep);
    assert_eq!(d.pending_count(), 0);

    // Keeping a BAD_ file removes the prefix on apply.
    let q = Path::new("x/BAD_b.fits");
    d.set(q, Decision::Keep);
    assert_eq!(d.pending_renames()[0].to, PathBuf::from("x/b.fits"));
    assert_eq!(target_path(q, Decision::Reject), q.to_path_buf());
}

#[test]
fn apply_and_undo_rename_files_and_keep_state_consistent() {
    let dir = temp_dir("apply");
    let a = dir.join("a.fits");
    let b = dir.join("BAD_b.fits");
    std::fs::write(&a, b"a").unwrap();
    std::fs::write(&b, b"b").unwrap();

    let mut state = AppState::new();
    state.reset_for_folder(dir.clone(), vec![a.clone(), b.clone()]);
    state.add_meta(meta(&a));
    state.add_meta(meta(&b));
    state.refresh_derived();
    state.select(a.clone());

    state.set_decision(&a, Decision::Reject);
    state.set_decision(&b, Decision::Keep);
    assert_eq!(state.decisions.pending_count(), 2);

    let outcome = state.apply_decisions();
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    let bad_a = dir.join("BAD_a.fits");
    let plain_b = dir.join("b.fits");
    assert!(bad_a.exists() && plain_b.exists() && !a.exists() && !b.exists());
    assert_eq!(state.decisions.pending_count(), 0);
    assert_eq!(state.selected_path, Some(bad_a.clone()), "selection follows the rename");
    assert!(state.meta_map.contains_key(&bad_a) && state.meta_map.contains_key(&plain_b));
    assert_eq!(state.decisions.get(&bad_a), Decision::Reject);

    // Undo restores the files and leaves the decisions pending again.
    let undo = state.undo_last_apply();
    assert!(undo.failed.is_empty(), "{:?}", undo.failed);
    assert!(a.exists() && b.exists());
    assert_eq!(state.decisions.get(&a), Decision::Reject);
    assert_eq!(state.decisions.get(&b), Decision::Keep);
    assert_eq!(state.decisions.pending_count(), 2);
    assert!(state.last_apply.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_never_overwrites_an_existing_file() {
    let dir = temp_dir("collide");
    let a = dir.join("a.fits");
    std::fs::write(&a, b"a").unwrap();
    std::fs::write(dir.join("BAD_a.fits"), b"other").unwrap();

    let mut state = AppState::new();
    state.reset_for_folder(dir.clone(), vec![a.clone()]);
    state.add_meta(meta(&a));
    state.set_decision(&a, Decision::Reject);
    let outcome = state.apply_decisions();
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(std::fs::read(dir.join("BAD_a.fits")).unwrap(), b"other");
    assert!(state.decisions.is_pending(&a));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn navigation_follows_filter_selection_and_list_view() {
    let mut state = AppState::new();
    let paths: Vec<PathBuf> = ["B_1.fits", "R_1.fits", "B_2.fits"].iter().map(PathBuf::from).collect();
    state.reset_for_folder(PathBuf::from("."), paths.clone());
    for p in &paths {
        let mut m = meta(p);
        m.filter = Some(p.to_str().unwrap()[..1].to_string());
        state.add_meta(m);
    }
    state.refresh_derived();

    state.set_filter_selection(Some("B".into()));
    assert_eq!(state.visible_frames(), vec![PathBuf::from("B_1.fits"), PathBuf::from("B_2.fits")]);
    state.select(PathBuf::from("B_1.fits"));
    assert_eq!(state.next_frame(), Some(PathBuf::from("B_2.fits")));
    assert!(state.scroll_to_selected);

    state.set_decision(Path::new("B_2.fits"), Decision::Reject);
    state.list_view = fits_inspector_lib::state::ListView::Rejected;
    assert_eq!(state.visible_frames(), vec![PathBuf::from("B_2.fits")]);
}
