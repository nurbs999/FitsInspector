/// Midtones Transfer Function (MTF) accelerated with 16-bit Look-Up Table (LUT).
use rayon::prelude::*;
use crate::types::{DecodedImage, StfParameters};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use parking_lot::Mutex;

const LUT_SIZE: usize = 65536;

/// Midtones Transfer Function (MTF)
#[inline(always)]
pub fn mtf(m: f32, x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    if (m - 0.5).abs() < 1e-6 {
        return x;
    }
    let num = (m - 1.0) * x;
    let den = (2.0 * m - 1.0) * x - m;
    if den.abs() < 1e-7 {
        0.0
    } else {
        (num / den).clamp(0.0, 1.0)
    }
}

/// Subsampled robust statistics of a pixel buffer: (min, max, median, MAD·1.4826).
pub fn frame_stats(raw: &[f32]) -> (f32, f32, f32, f32) {
    if raw.is_empty() {
        return (0.0, 1.0, 0.5, 0.1);
    }

    // Subsample for lightning-fast median and MAD calculation
    let step = (raw.len() / 30_000).max(1);
    let mut sample: Vec<f32> = raw.iter().step_by(step).copied().collect();
    sample.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let min_val = *sample.first().unwrap_or(&0.0);
    let max_val = *sample.last().unwrap_or(&1.0);
    let median = sample[sample.len() / 2];

    // Compute MAD (Median Absolute Deviation)
    let mut dev: Vec<f32> = sample.iter().map(|&v| (v - median).abs()).collect();
    dev.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mad = dev[dev.len() / 2] * 1.4826;

    (min_val, max_val, median, mad)
}

/// Midtones Transfer Function (MTF) parameters from a frame's median / MAD.
pub fn stf_from_stats(median: f32, mad: f32, target_bg: f32) -> StfParameters {
    let (shadows, highlights, midtones) = if median < 0.5 {
        let s = (median - 2.8 * mad).max(0.0);
        let h = (median + 15.0 * mad).min(1.0).max(s + 0.0001);
        let norm_m = ((median - s) / (h - s)).clamp(0.0001, 0.9999);
        let m = mtf(target_bg, norm_m);
        (s, h, m)
    } else {
        let s = 0.0f32;
        let h = 1.0f32;
        let m = mtf(target_bg, median.clamp(0.0001, 0.9999));
        (s, h, m)
    };

    StfParameters {
        shadows,
        midtones,
        highlights,
        target_bg,
    }
}

/// Compute Midtones Transfer Function (MTF) parameters from raw pixel data.
pub fn calculate_stf(raw: &[f32], target_bg: f32) -> (StfParameters, f32, f32, f32, f32) {
    if raw.is_empty() {
        return (StfParameters::default(), 0.0, 1.0, 0.5, 0.1);
    }
    let (min_val, max_val, median, mad) = frame_stats(raw);
    (stf_from_stats(median, mad, target_bg), min_val, max_val, median, mad)
}

// ─── Per-Filter Shared STF ───────────────────────────────────────────────────

/// Reference statistics that define the shared STF of one filter channel.
#[derive(Debug, Clone)]
pub struct FilterStfRef {
    pub ref_path: PathBuf,
    pub median: f32,
    pub mad: f32,
}

#[derive(Debug)]
struct RegistryInner {
    target_bg: f32,
    /// Bumped whenever any shared STF changes; images stretched under an older
    /// generation are stale and must not be cached.
    generation: u64,
    refs: HashMap<String, FilterStfRef>,
}

/// Thread-safe registry guaranteeing that every frame of a filter channel is
/// stretched with the *same* STF parameters. The first frame of a filter that
/// gets decoded becomes that filter's reference (unless one is set explicitly).
#[derive(Debug)]
pub struct FilterStfRegistry {
    inner: Mutex<RegistryInner>,
}

impl FilterStfRegistry {
    pub fn new(target_bg: f32) -> Self {
        Self {
            inner: Mutex::new(RegistryInner {
                target_bg,
                generation: 0,
                refs: HashMap::new(),
            }),
        }
    }

    /// Returns the filter's shared STF (registering this frame as the reference
    /// if the filter has none yet) and the generation it belongs to.
    pub fn resolve(&self, filter_key: &str, path: &Path, median: f32, mad: f32) -> (StfParameters, u64) {
        let mut inner = self.inner.lock();
        let target_bg = inner.target_bg;
        let generation = inner.generation;
        let r = inner
            .refs
            .entry(filter_key.to_string())
            .or_insert_with(|| FilterStfRef {
                ref_path: path.to_path_buf(),
                median,
                mad,
            });
        (stf_from_stats(r.median, r.mad, target_bg), generation)
    }

    /// Runs `commit` (e.g. a cache insert) only if no STF change happened since `generation`.
    pub fn commit_if_current<F: FnOnce()>(&self, generation: u64, commit: F) -> bool {
        let inner = self.inner.lock();
        if inner.generation == generation {
            commit();
            true
        } else {
            false
        }
    }

    pub fn target_bg(&self) -> f32 {
        self.inner.lock().target_bg
    }

    pub fn set_target_bg(&self, target_bg: f32) {
        let mut inner = self.inner.lock();
        if inner.target_bg != target_bg {
            inner.target_bg = target_bg;
            inner.generation += 1;
        }
    }

    /// Makes the given frame the STF reference of its filter channel.
    pub fn set_reference(&self, filter_key: &str, path: &Path, median: f32, mad: f32) {
        let mut inner = self.inner.lock();
        inner.refs.insert(
            filter_key.to_string(),
            FilterStfRef {
                ref_path: path.to_path_buf(),
                median,
                mad,
            },
        );
        inner.generation += 1;
    }

    /// Forgets all filter references (e.g. when a new folder is opened).
    pub fn reset(&self) {
        let mut inner = self.inner.lock();
        inner.refs.clear();
        inner.generation += 1;
    }

    pub fn reference_path(&self, filter_key: &str) -> Option<PathBuf> {
        self.inner.lock().refs.get(filter_key).map(|r| r.ref_path.clone())
    }

    /// Keeps reference paths valid after a file rename (does not change any STF).
    pub fn rename_path(&self, old: &Path, new: &Path) {
        let mut inner = self.inner.lock();
        for r in inner.refs.values_mut() {
            if r.ref_path == old {
                r.ref_path = new.to_path_buf();
            }
        }
    }
}

/// Precompute a 16-bit 65536-entry 8-bit output Look-Up Table (LUT) for instant stretching.
fn build_stf_lut(stf: &StfParameters) -> Vec<u8> {
    let s = stf.shadows;
    let h = stf.highlights;
    let m = stf.midtones;
    let range = (h - s).max(1e-6);

    let mut lut = vec![0u8; LUT_SIZE];
    for i in 0..LUT_SIZE {
        let input_val = i as f32 / (LUT_SIZE - 1) as f32;
        let norm = ((input_val - s) / range).clamp(0.0, 1.0);
        let stretched = mtf(m, norm);
        lut[i] = (stretched * 255.0).clamp(0.0, 255.0) as u8;
    }
    lut
}

/// Apply Screen Transfer Function to RGB float buffer and produce RGBA 8-bit buffer.
pub fn apply_stf_and_create_image(
    path: &Path,
    rgb: &[f32],
    width: u32,
    height: u32,
    master_stf: Option<StfParameters>,
    target_bg: f32,
) -> DecodedImage {
    let (raw_min, raw_max, raw_median, raw_mad) = frame_stats(rgb);
    let stf = master_stf.unwrap_or_else(|| stf_from_stats(raw_median, raw_mad, target_bg));

    let lut = build_stf_lut(&stf);
    let num_pixels = (width * height) as usize;
    let mut rgba = vec![255u8; num_pixels * 4];

    // Parallel table lookup
    rgba.par_chunks_exact_mut(4)
        .enumerate()
        .for_each(|(i, pixel)| {
            let base = i * 3;
            if base + 2 < rgb.len() {
                let r_idx = (rgb[base] * (LUT_SIZE - 1) as f32).clamp(0.0, (LUT_SIZE - 1) as f32) as usize;
                let g_idx = (rgb[base + 1] * (LUT_SIZE - 1) as f32).clamp(0.0, (LUT_SIZE - 1) as f32) as usize;
                let b_idx = (rgb[base + 2] * (LUT_SIZE - 1) as f32).clamp(0.0, (LUT_SIZE - 1) as f32) as usize;

                pixel[0] = lut[r_idx];
                pixel[1] = lut[g_idx];
                pixel[2] = lut[b_idx];
                pixel[3] = 255;
            }
        });

    DecodedImage {
        path: path.to_path_buf(),
        pixels: rgba,
        width,
        height,
        raw_min,
        raw_max,
        raw_median,
        raw_mad,
        stf_params: stf,
        filter_key: String::new(),
    }
}
