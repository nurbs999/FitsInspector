//! Command-line options.
//!
//! ```text
//! fits-inspector [FOLDER] [--window-size WIDTHxHEIGHT]
//! ```
//!
//! - `FOLDER`: opened right away (also what Windows passes when a folder is dropped onto the .exe).
//! - `--window-size 1920x1080` (or `--window-size=1920x1080`): main and Analyze windows open with
//!   exactly this content size in screen pixels and cannot be resized. Meant for screencasts.
//!
//! Release builds have no console on Windows, so problems are collected in `errors` and shown in
//! the app instead of being printed.
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CliArgs {
    pub folder: Option<PathBuf>,
    /// Fixed window content size in physical screen pixels: [width, height].
    pub window_size: Option<[u32; 2]>,
    pub errors: Vec<String>,
}

pub const USAGE: &str = "fits-inspector [FOLDER] [--window-size WIDTHxHEIGHT]";

/// Parses the arguments after the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> CliArgs {
    let mut out = CliArgs::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().to_string();
        if let Some(value) = text.strip_prefix("--window-size=") {
            apply_size(&mut out, Some(value.to_string()));
        } else if text == "--window-size" {
            apply_size(&mut out, args.next().map(|v| v.to_string_lossy().to_string()));
        } else if text.starts_with("--") {
            out.errors.push(format!("Unknown option '{}'. Usage: {}", text, USAGE));
        } else if out.folder.is_none() {
            out.folder = Some(PathBuf::from(arg));
        } else {
            out.errors.push(format!("Only one folder can be opened; ignored '{}'.", text));
        }
    }
    out
}

fn apply_size(out: &mut CliArgs, value: Option<String>) {
    match value.as_deref().and_then(parse_size) {
        Some(size) => out.window_size = Some(size),
        None => out.errors.push(format!(
            "--window-size needs WIDTHxHEIGHT, e.g. 1920x1080 (got '{}').",
            value.unwrap_or_default()
        )),
    }
}

/// "1920x1080" (also "1920X1080" or "1920×1080") → [1920, 1080]. Sizes from 320×240 to 16384×16384.
pub fn parse_size(text: &str) -> Option<[u32; 2]> {
    let normalized = text.trim().to_lowercase().replace('×', "x");
    let (w, h) = normalized.split_once('x')?;
    let (w, h): (u32, u32) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    ((320..=16384).contains(&w) && (240..=16384).contains(&h)).then_some([w, h])
}
