use fits_inspector_lib::cli::{parse, parse_size};
use std::ffi::OsString;
use std::path::PathBuf;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn no_arguments_change_nothing() {
    let a = parse(args(&[]));
    assert_eq!(a.folder, None);
    assert_eq!(a.window_size, None);
    assert!(a.errors.is_empty());
}

#[test]
fn folder_and_window_size_in_any_order() {
    let a = parse(args(&["D:\\Astro\\M31", "--window-size", "1920x1080"]));
    assert_eq!(a.folder, Some(PathBuf::from("D:\\Astro\\M31")));
    assert_eq!(a.window_size, Some([1920, 1080]));
    assert!(a.errors.is_empty());

    let b = parse(args(&["--window-size=1280x720", "D:\\Astro\\M31"]));
    assert_eq!(b.window_size, Some([1280, 720]));
    assert_eq!(b.folder, Some(PathBuf::from("D:\\Astro\\M31")));
}

#[test]
fn size_formats_and_limits() {
    assert_eq!(parse_size("1920x1080"), Some([1920, 1080]));
    assert_eq!(parse_size("1920X1080"), Some([1920, 1080]));
    assert_eq!(parse_size("1920×1080"), Some([1920, 1080]));
    assert_eq!(parse_size(" 2560 x 1440 "), Some([2560, 1440]));
    assert_eq!(parse_size("1920"), None);
    assert_eq!(parse_size("axb"), None);
    assert_eq!(parse_size("100x100"), None, "too small to be usable");
    assert_eq!(parse_size("-1920x1080"), None);
}

#[test]
fn problems_are_reported_not_fatal() {
    let a = parse(args(&["--window-size", "huge", "--fullscreen", "A", "B"]));
    assert_eq!(a.window_size, None);
    assert_eq!(a.folder, Some(PathBuf::from("A")));
    assert_eq!(a.errors.len(), 3, "{:?}", a.errors);

    let missing = parse(args(&["--window-size"]));
    assert_eq!(missing.window_size, None);
    assert_eq!(missing.errors.len(), 1);
}
