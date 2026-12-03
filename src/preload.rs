/// High-performance prioritized Preloader and Multi-Tier Worker Threads.
/// Guarantees instant frame display when blinking/clicking, even during full folder background scans.
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use crossbeam_channel::{unbounded, Sender};
use parking_lot::Mutex;

use crate::cache::ImageCache;
use crate::cosmetic::correct_plane;
use crate::debayer::debayer;
use crate::fits::read_raw_frame;

use crate::stretch::{apply_stf_and_create_image, frame_stats, FilterStfRegistry};
use crate::types::{normalize_filter_name, AppMsg, AppSettings, DebayerAlgorithm, DecodedImage};

#[derive(Clone)]
struct DecodeJob {
    path: PathBuf,
    settings: AppSettings,
}

pub struct Preloader {
    /// Dedicated channel for the currently selected frame (highest priority, drains stale requests instantly)
    urgent_tx: Sender<DecodeJob>,
    /// Channel for adjacent lookahead frames
    lookahead_tx: Sender<DecodeJob>,
    /// Channel for full-folder bulk caching in background
    low_prio_tx: Sender<DecodeJob>,
    active_flag: Arc<AtomicBool>,
    queued_set: Arc<Mutex<HashSet<PathBuf>>>,
}

impl Preloader {
    pub fn new(
        cache: Arc<ImageCache>,
        msg_tx: Sender<AppMsg>,
        stf_registry: Arc<FilterStfRegistry>,
        _override_workers: Option<usize>,
    ) -> Self {
        let (urgent_tx, urgent_rx) = unbounded::<DecodeJob>();
        let (lookahead_tx, lookahead_rx) = unbounded::<DecodeJob>();
        let (low_prio_tx, low_prio_rx) = unbounded::<DecodeJob>();
        let active_flag = Arc::new(AtomicBool::new(true));
        let queued_set = Arc::new(Mutex::new(HashSet::new()));

        let num_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8)
            .max(4);

        // ── 1. Dedicated Interactive Worker (PRIORITY 1) ──────────────────────
        // This thread ONLY decodes the user-selected active frame.
        // It never processes bulk background jobs, guaranteeing instantaneous response.
        {
            let urgent_rx = urgent_rx.clone();
            let cache_clone = Arc::clone(&cache);
            let tx = msg_tx.clone();
            let is_active = Arc::clone(&active_flag);
            let registry = Arc::clone(&stf_registry);

            std::thread::Builder::new()
                .name("urgent-decoder".to_string())
                .spawn(move || {
                    while is_active.load(Ordering::Relaxed) {
                        let Ok(mut job) = urgent_rx.recv() else { break };

                        // If user blinked rapidly, skip to the newest selected frame in the queue!
                        while let Ok(newer) = urgent_rx.try_recv() {
                            job = newer;
                        }

                        if cache_clone.contains(&job.path) {
                            let _ = tx.send(AppMsg::ImageReady(job.path));
                            continue;
                        }

                        if let Ok(decoded) = decode_single_frame(&job, &registry, &cache_clone) {
                            let _ = tx.send(AppMsg::ImageDecoded(decoded));
                        } else {
                            let _ = tx.send(AppMsg::DecodeFailed {
                                path: job.path,
                                error: "Failed to decode FITS/XISF frame".to_string(),
                            });
                        }
                    }
                })
                .expect("Failed to spawn urgent decoder thread");
        }

        // ── 2. Dedicated Lookahead Workers (PRIORITY 2) ──────────────────────
        // Pre-decodes adjacent forward/backward frames into cache ahead of time.
        let lookahead_workers = 2usize.min(num_cores.saturating_sub(2)).max(1);
        for worker_id in 0..lookahead_workers {
            let lookahead_rx = lookahead_rx.clone();
            let cache_clone = Arc::clone(&cache);
            let tx = msg_tx.clone();
            let is_active = Arc::clone(&active_flag);
            let registry = Arc::clone(&stf_registry);

            std::thread::Builder::new()
                .name(format!("lookahead-worker-{}", worker_id))
                .spawn(move || {
                    while is_active.load(Ordering::Relaxed) {
                        let Ok(job) = lookahead_rx.recv() else { break };

                        if cache_clone.contains(&job.path) {
                            continue;
                        }

                        if decode_single_frame(&job, &registry, &cache_clone).is_ok() {
                            let _ = tx.send(AppMsg::ImageReady(job.path));
                        }
                    }
                })
                .expect("Failed to spawn lookahead worker thread");
        }

        // ── 3. Bulk Background Workers (PRIORITY 3) ──────────────────────────
        // Concurrently fills the RAM cache with all remaining folder frames.
        let bg_workers = num_cores.saturating_sub(1 + lookahead_workers).max(1);
        for worker_id in 0..bg_workers {
            let low_rx = low_prio_rx.clone();
            let cache_clone = Arc::clone(&cache);
            let tx = msg_tx.clone();
            let is_active = Arc::clone(&active_flag);
            let queued_clone = Arc::clone(&queued_set);
            let registry = Arc::clone(&stf_registry);

            std::thread::Builder::new()
                .name(format!("bg-preloader-{}", worker_id))
                .spawn(move || {
                    while is_active.load(Ordering::Relaxed) {
                        let Ok(job) = low_rx.recv() else { break };

                        {
                            let mut set = queued_clone.lock();
                            set.remove(&job.path);
                        }

                        if cache_clone.contains(&job.path) {
                            continue;
                        }

                        if decode_single_frame(&job, &registry, &cache_clone).is_ok() {
                            let _ = tx.send(AppMsg::ImageReady(job.path));
                        }
                    }
                })
                .expect("Failed to spawn background preloader thread");
        }

        Self {
            urgent_tx,
            lookahead_tx,
            low_prio_tx,
            active_flag,
            queued_set,
        }
    }

    /// Enqueue the currently selected frame with ABSOLUTE HIGHEST priority.
    pub fn enqueue_high_priority(
        &self,
        path: PathBuf,
        settings: &AppSettings,
    ) {
        let _ = self.urgent_tx.send(DecodeJob {
            path,
            settings: settings.clone(),
        });
    }

    /// Preload lookahead window around the currently selected frame
    pub fn preload_window(&self, files: &[PathBuf], current_idx: usize, settings: &AppSettings) {
        let depth = settings.preload_depth;

        // Forward lookahead
        for i in 1..=depth {
            if let Some(path) = files.get(current_idx + i) {
                let _ = self.lookahead_tx.send(DecodeJob {
                    path: path.clone(),
                    settings: settings.clone(),
                });
            }
        }

        // Backward lookahead
        for i in 1..=2 {
            if current_idx >= i {
                if let Some(path) = files.get(current_idx - i) {
                    let _ = self.lookahead_tx.send(DecodeJob {
                        path: path.clone(),
                        settings: settings.clone(),
                    });
                }
            }
        }
    }

    /// Progressive background caching of all files in the active folder
    pub fn enqueue_all_background(&self, files: &[PathBuf], settings: &AppSettings) {
        let mut set = self.queued_set.lock();
        for path in files {
            if !set.contains(path) {
                set.insert(path.clone());
                let _ = self.low_prio_tx.send(DecodeJob {
                    path: path.clone(),
                    settings: settings.clone(),
                });
            }
        }
    }
}

/// Helper function: reads raw pixels, corrects hot pixels, debayers and applies STF
fn decode_single_frame(
    job: &DecodeJob,
    registry: &FilterStfRegistry,
    cache: &ImageCache,
) -> anyhow::Result<Arc<DecodedImage>> {
    decode_stretch_and_cache(
        &job.path,
        job.settings.debayer_algorithm,
        registry,
        cache,
    )
}

/// Reads, cosmetically corrects and debayers a frame, stretches it with its filter's shared
/// STF from `registry`, and inserts it into `cache`. If the shared STF changes
/// while the frame is being stretched, it is re-stretched, so the cache never
/// holds a frame stretched with outdated parameters.
pub fn decode_stretch_and_cache(
    path: &std::path::Path,
    debayer_algorithm: DebayerAlgorithm,
    registry: &FilterStfRegistry,
    cache: &ImageCache,
) -> anyhow::Result<Arc<DecodedImage>> {
    let raw = read_raw_frame(path)?;

    let calibrated = correct_plane(&raw.data, raw.width, raw.height, raw.meta.bayer_pattern);

    let rgb = debayer(
        &calibrated,
        raw.width,
        raw.height,
        raw.meta.bayer_pattern,
        debayer_algorithm,
    );

    let filter_key = normalize_filter_name(raw.meta.filter.as_deref());
    let (_, _, median, mad) = frame_stats(&rgb);

    loop {
        let (stf, generation) = registry.resolve(&filter_key, path, median, mad);
        let mut decoded = apply_stf_and_create_image(
            path,
            &rgb,
            raw.width,
            raw.height,
            Some(stf),
            stf.target_bg,
        );
        decoded.filter_key = filter_key.clone();

        let mut inserted = None;
        if registry.commit_if_current(generation, || {
            inserted = Some(cache.insert(path.to_path_buf(), decoded));
        }) {
            return Ok(inserted.expect("inserted on commit"));
        }
    }
}

impl Drop for Preloader {
    fn drop(&mut self) {
        self.active_flag.store(false, Ordering::Relaxed);
    }
}
