//! Persistent on-disk cache of complete frame metadata (header values + pixel-derived star metrics,
//! median, sky background), so a frame is read and analysed only once. A cache hit costs one `stat()`
//! and never opens the file — important on network shares, where even a header read takes ~50 ms.
//! Only small numbers are stored — never pixel data.
//!
//! Location (one JSON file per image folder):
//! - Linux:   `$XDG_CACHE_HOME/fits-inspector/` or `~/.cache/fits-inspector/`
//! - Windows: `%LOCALAPPDATA%\FitsInspector\cache\`
//! - macOS:   `~/Library/Caches/FitsInspector/`
//!
//! Entries are keyed by file name with the `BAD_` prefix stripped and validated by file size + mtime,
//! so marking / unmarking a frame as bad (a rename) keeps its cached statistics.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::types::{FrameMeta, BAD_PREFIX};

/// Bump whenever an analysis algorithm changes, so stale results are recomputed.
const CACHE_VERSION: u32 = 6;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    size: u64,
    mtime_ns: u64,
    meta: FrameMeta,
}

#[derive(Default, Serialize, Deserialize)]
struct FolderCache {
    version: u32,
    folder: PathBuf,
    entries: HashMap<String, Entry>,
    #[serde(skip)]
    dirty: bool,
}

/// Thread-safe cache shared by the scanner worker threads.
pub struct StatsCache {
    root: Option<PathBuf>,
    folders: Mutex<HashMap<PathBuf, FolderCache>>,
}

impl StatsCache {
    /// Cache in the platform's per-user cache directory (disabled if it cannot be determined).
    pub fn new() -> Self {
        Self::with_root(default_cache_dir())
    }

    pub fn with_root(root: Option<PathBuf>) -> Self {
        Self { root, folders: Mutex::new(HashMap::new()) }
    }

    /// Cached metadata for `path` (with `meta.path` set to `path`), if the file is unchanged.
    pub fn get(&self, path: &Path) -> Option<FrameMeta> {
        let (dir, name) = split(path)?;
        let (size, mtime_ns) = fingerprint(path)?;
        let mut folders = self.folders.lock();
        let folder = self.folder(&mut folders, dir)?;
        folder
            .entries
            .get(&name)
            .filter(|e| e.size == size && e.mtime_ns == mtime_ns)
            .map(|e| FrameMeta { path: path.to_path_buf(), ..e.meta.clone() })
    }

    pub fn put(&self, path: &Path, meta: &FrameMeta) {
        let (Some((dir, name)), Some((size, mtime_ns))) = (split(path), fingerprint(path)) else {
            return;
        };
        let mut folders = self.folders.lock();
        if let Some(folder) = self.folder(&mut folders, dir) {
            folder.entries.insert(name, Entry { size, mtime_ns, meta: meta.clone() });
            folder.dirty = true;
        }
    }

    /// Write all modified folder caches to disk (atomically via temp file + rename).
    pub fn flush(&self) {
        let Some(root) = &self.root else { return };
        let mut folders = self.folders.lock();
        for (dir, folder) in folders.iter_mut().filter(|(_, f)| f.dirty) {
            let file = cache_file(root, dir);
            let tmp = file.with_extension("json.tmp");
            let ok = std::fs::create_dir_all(root).is_ok()
                && serde_json::to_vec(&*folder)
                    .ok()
                    .is_some_and(|bytes| std::fs::write(&tmp, bytes).is_ok())
                && std::fs::rename(&tmp, &file).is_ok();
            if ok {
                folder.dirty = false;
            } else {
                log::warn!("Could not write stats cache {}", file.display());
            }
        }
    }

    /// Lazily load the cache file for `dir`.
    fn folder<'a>(
        &self,
        folders: &'a mut HashMap<PathBuf, FolderCache>,
        dir: PathBuf,
    ) -> Option<&'a mut FolderCache> {
        let root = self.root.as_ref()?;
        Some(folders.entry(dir.clone()).or_insert_with(|| {
            std::fs::read(cache_file(root, &dir))
                .ok()
                .and_then(|b| serde_json::from_slice::<FolderCache>(&b).ok())
                // Version mismatch or hash collision with another folder → start fresh.
                .filter(|c| c.version == CACHE_VERSION && c.folder == dir)
                .unwrap_or(FolderCache { version: CACHE_VERSION, folder: dir, ..Default::default() })
        }))
    }
}

fn default_cache_dir() -> Option<PathBuf> {
    let env_dir = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    if cfg!(windows) {
        env_dir("LOCALAPPDATA").map(|p| p.join("FitsInspector").join("cache"))
    } else if cfg!(target_os = "macos") {
        env_dir("HOME").map(|p| p.join("Library/Caches/FitsInspector"))
    } else {
        env_dir("XDG_CACHE_HOME")
            .or_else(|| env_dir("HOME").map(|p| p.join(".cache")))
            .map(|p| p.join("fits-inspector"))
    }
}

/// `(absolute folder, file name without BAD_ prefix)`
fn split(path: &Path) -> Option<(PathBuf, String)> {
    let abs = std::path::absolute(path).ok()?;
    let name = abs.file_name()?.to_str()?;
    let name = name.strip_prefix(BAD_PREFIX).unwrap_or(name).to_string();
    Some((abs.parent()?.to_path_buf(), name))
}

fn fingerprint(path: &Path) -> Option<(u64, u64)> {
    let md = std::fs::metadata(path).ok()?;
    let mtime = md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((md.len(), mtime.as_nanos() as u64))
}

/// Stable file name per folder (FNV-1a; std's hasher is not stable across Rust releases).
fn cache_file(root: &Path, dir: &Path) -> PathBuf {
    let hash = dir
        .to_string_lossy()
        .bytes()
        .fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    root.join(format!("{hash:016x}.json"))
}
