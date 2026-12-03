/// Thread-safe LRU Image Cache with memory limit and manual clear option.
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use lru::LruCache;
use parking_lot::Mutex;

use crate::types::DecodedImage;

pub struct ImageCache {
    inner: Mutex<LruCache<PathBuf, Arc<DecodedImage>>>,
}

impl ImageCache {
    pub fn new(capacity: usize) -> Self {
        let cap = NonZeroUsize::new(capacity.max(1)).unwrap();
        Self {
            inner: Mutex::new(LruCache::new(cap)),
        }
    }

    pub fn get(&self, path: &Path) -> Option<Arc<DecodedImage>> {
        let mut lock = self.inner.lock();
        lock.get(path).cloned()
    }

    pub fn insert(&self, path: PathBuf, image: DecodedImage) -> Arc<DecodedImage> {
        let arc = Arc::new(image);
        let mut lock = self.inner.lock();
        lock.put(path, Arc::clone(&arc));
        arc
    }

    pub fn contains(&self, path: &Path) -> bool {
        let lock = self.inner.lock();
        lock.contains(path)
    }

    /// Drop a cached entry (e.g. after the file was renamed on disk).
    pub fn remove(&self, path: &Path) {
        let mut lock = self.inner.lock();
        lock.pop(path);
    }

    pub fn clear(&self) {
        let mut lock = self.inner.lock();
        lock.clear();
    }

    pub fn total_memory_bytes(&self) -> usize {
        let lock = self.inner.lock();
        lock.iter().map(|(_, img)| img.memory_size_bytes()).sum()
    }

    pub fn len(&self) -> usize {
        let lock = self.inner.lock();
        lock.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
