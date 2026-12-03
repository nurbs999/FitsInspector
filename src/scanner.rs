/// Directory scanner — recursively discovers FITS files and extracts headers in background.
use std::path::{Path, PathBuf};
use crossbeam_channel::Sender;
use rayon::prelude::*;
use walkdir::WalkDir;

use crate::fits::read_meta;
use crate::hfr::{analyze_star_quality_from_path, estimate_background_from_path};
use crate::stats_cache::StatsCache;
use crate::types::{AppMsg, FileType, FrameMeta};

/// Fill metrics missing from the header with values computed from the pixel data.
/// Star analysis is skipped when the header already has all star metrics.
fn analyze_pixels(path: &Path, meta: &mut FrameMeta) {
    let needs_stars = meta.hfr.is_none() || meta.star_count.is_none() || meta.fwhm.is_none()
        || meta.eccentricity.is_none() || meta.snr.is_none();
    if needs_stars {
        if let Some(sq) = analyze_star_quality_from_path(path) {
            if meta.hfr.is_none() { meta.hfr = sq.hfr; }
            if meta.fwhm.is_none() { meta.fwhm = sq.fwhm; }
            if meta.star_count.is_none() { meta.star_count = sq.star_count; }
            if meta.eccentricity.is_none() { meta.eccentricity = sq.eccentricity; }
            if meta.snr.is_none() { meta.snr = sq.snr; }
            if !meta.star_trails { meta.star_trails = sq.star_trails; }
        }
    }
    if let Some((median, sky)) = estimate_background_from_path(path) {
        if meta.median.is_none() { meta.median = Some(median); }
        meta.sky_background = Some(sky);
    }
}

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub children: Vec<TreeNode>,
    pub file_count: usize,
}

impl TreeNode {
    pub fn all_file_paths(&self) -> Vec<PathBuf> {
        if !self.is_dir {
            return vec![self.path.clone()];
        }
        self.children.iter().flat_map(|c| c.all_file_paths()).collect()
    }

    /// Update the path and name of a file node after an on-disk rename.
    /// Returns true if the node was found and updated.
    pub fn rename_file(&mut self, old_path: &Path, new_path: &Path) -> bool {
        if !self.is_dir && self.path == old_path {
            self.path = new_path.to_path_buf();
            self.name = new_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&self.name)
                .to_string();
            return true;
        }
        self.children.iter_mut().any(|c| c.rename_file(old_path, new_path))
    }
}

/// Recursively build folder tree structure.
pub fn build_file_tree(root: &Path) -> TreeNode {
    let mut root_node = TreeNode {
        name: root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Root")
            .to_string(),
        path: root.to_path_buf(),
        is_dir: true,
        children: Vec::new(),
        file_count: 0,
    };

    let mut dir_entries: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .collect();

    dir_entries.sort_by_key(|e| {
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        (!is_dir, e.file_name())
    });

    for entry in dir_entries {
        let path = entry.path();
        if path.is_dir() {
            let child_tree = build_file_tree(&path);
            if child_tree.file_count > 0 {
                root_node.file_count += child_tree.file_count;
                root_node.children.push(child_tree);
            }
        } else if let Some(ft) = FileType::from_path(&path) {
            if ft == FileType::Fits || ft == FileType::Xisf {
                root_node.file_count += 1;
                root_node.children.push(TreeNode {
                    name: path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_string(),
                    path: path.clone(),
                    is_dir: false,
                    children: Vec::new(),
                    file_count: 1,
                });
            }
        }
    }

    root_node
}

/// Start parallel background scan of all FITS & XISF headers found in root.
pub fn scan_headers_async(root: PathBuf, tx: Sender<AppMsg>) {
    std::thread::Builder::new()
        .name("scanner-thread".to_string())
        .spawn(move || {
            let mut fits_files = Vec::new();
            for entry in WalkDir::new(&root).into_iter().flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let Some(ft) = FileType::from_path(path) {
                        if ft == FileType::Fits || ft == FileType::Xisf {
                            fits_files.push(path.to_path_buf());
                        }
                    }
                }
            }

            let total = fits_files.len();
            let _ = tx.send(AppMsg::ScanProgress {
                scanned: 0,
                total,
                current_file: String::new(),
            });

            let scanned_counter = std::sync::atomic::AtomicUsize::new(0);
            let cache = StatsCache::new();

            // Use a dedicated ThreadPool with bounded concurrency so the background
            // star analysis never saturates the CPU or starves interactive image decoding/blinking.
            let avail_cores = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(8);
            let scan_threads = avail_cores.saturating_sub(2).max(2);

            let scanner_pool = rayon::ThreadPoolBuilder::new()
                .num_threads(scan_threads)
                .thread_name(|i| format!("bg-scanner-{}", i))
                .build();

            let run_scan = || {
                fits_files.par_iter().for_each(|path| {
                    let meta = cache.get(path).or_else(|| {
                        let mut meta = read_meta(path).ok()?;
                        analyze_pixels(path, &mut meta);
                        cache.put(path, &meta);
                        Some(meta)
                    });
                    if let Some(meta) = meta {
                        let _ = tx.send(AppMsg::HeaderScanned(meta));
                    }

                    // Throttle progress updates: send at most once per 10 files (or for the final file).
                    let done = scanned_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    let is_last = done == total;
                    // Persist progress regularly so an interrupted scan is not lost.
                    if done % 100 == 0 {
                        cache.flush();
                    }
                    if done % 10 == 0 || is_last {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_string();
                        let _ = tx.send(AppMsg::ScanProgress {
                            scanned: done,
                            total,
                            current_file: name,
                        });
                    }
                });
            };

            if let Ok(pool) = scanner_pool {
                pool.install(run_scan);
            } else {
                run_scan();
            }

            cache.flush();
            let _ = tx.send(AppMsg::ScanFinished { root });
        })
        .expect("Failed to spawn scanner thread");
}
