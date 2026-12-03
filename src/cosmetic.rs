/// Pre-debayer auto-detect of hot and dead pixels.
/// Always applied to every frame before debayering.
use rayon::prelude::*;

use crate::types::BayerPattern;

/// Cosmetic correction of a full light plane. Returns the input unchanged if it is truncated.
pub fn correct_plane(light: &[f32], width: u32, height: u32, bayer: BayerPattern) -> Vec<f32> {
    let (w, h) = (width as usize, height as usize);
    if light.len() < w * h {
        return light.to_vec();
    }
    cosmetic_correction(&light[..w * h], w, h, bayer.is_bayer())
}

/// Hot pixels are replaced when they exceed the median of their 8 same-channel neighbours
/// by this many noise sigmas (5σ ⇒ < 1 false positive from pure Gaussian noise per frame).
const CC_HOT_SIGMA: f32 = 5.0;
/// Dead / cold pixels: below all 8 neighbours and this many sigmas below their median.
const CC_COLD_SIGMA: f32 = 5.0;
/// Star protection: a real star spills light into its direct neighbours (≈ 50 % of the peak
/// excess for an undersampled star). A hot pixel's neighbours stay at background, so the
/// brightest direct neighbour may carry at most this fraction of the centre's excess.
const CC_STAR_SPILL_RATIO: f32 = 0.3;
/// Noise allowance for the spill test (neighbours are noisy too).
const CC_SPILL_NOISE_SIGMA: f32 = 3.0;

/// Robust per-frame noise σ from same-channel horizontal pixel differences.
/// Median|a−b| of two independent Gaussian samples = 0.6745·√2·σ ⇒ σ = median · 1.0484.
fn estimate_noise_sigma(src: &[f32], w: usize, h: usize, stride: usize) -> f32 {
    if w <= stride {
        return 1e-4;
    }
    let row_step = (h / 400).max(1);
    let col_step = ((w - stride) / 400).max(1);
    let mut diffs: Vec<f32> = Vec::with_capacity(160_000);
    for y in (0..h).step_by(row_step) {
        let row = &src[y * w..(y + 1) * w];
        for x in (0..w - stride).step_by(col_step) {
            diffs.push((row[x + stride] - row[x]).abs());
        }
    }
    if diffs.is_empty() {
        return 1e-4;
    }
    let mid = diffs.len() / 2;
    let (_, med, _) = diffs.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    (*med * 1.048_4).max(1e-5)
}

/// Pre-debayer cosmetic correction: replaces isolated hot pixels and dead pixels with the
/// median of their 8 same-channel neighbours. All thresholds are relative to the measured
/// noise of the frame, so it works independent of camera bit depth, gain, offset or sky level.
pub fn cosmetic_correction(src: &[f32], w: usize, h: usize, is_bayer: bool) -> Vec<f32> {
    // On a CFA the same-colour neighbours are 2 px away.
    let stride = if is_bayer { 2 } else { 1 };
    let mut out = src.to_vec();
    if src.len() < w * h || h <= stride * 2 + 2 || w <= stride * 2 + 2 {
        return out;
    }

    let global_sigma = estimate_noise_sigma(src, w, h, stride);
    // Margin for the CFA star test, which also looks 2 px beyond the direct neighbours.
    let margin = if is_bayer { 3 } else { 1 };

    out.par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, out_row)| {
            if y < margin || y + margin >= h {
                return;
            }
            let row_idx = y * w;
            let row_m = (y - stride) * w;
            let row_p = (y + stride) * w;

            for x in margin..(w - margin) {
                let p = src[row_idx + x];

                // 8 same-channel neighbours
                let n1 = src[row_m + (x - stride)];
                let n2 = src[row_m + x];
                let n3 = src[row_m + (x + stride)];
                let n4 = src[row_idx + (x - stride)];
                let n5 = src[row_idx + (x + stride)];
                let n6 = src[row_p + (x - stride)];
                let n7 = src[row_p + x];
                let n8 = src[row_p + (x + stride)];

                // Fast reject: only a strict local extremum can be a defect, and it must
                // stand out from the noise floor. Skips the sort for almost every pixel.
                let max_n = n1.max(n2).max(n3.max(n4)).max(n5.max(n6).max(n7.max(n8)));
                let min_n = n1.min(n2).min(n3.min(n4)).min(n5.min(n6).min(n7.min(n8)));
                let floor = CC_HOT_SIGMA.min(CC_COLD_SIGMA) * global_sigma;
                let could_be_hot = p > max_n && (p - min_n) > floor;
                let could_be_cold = p < min_n && (max_n - p) > floor;
                if !could_be_hot && !could_be_cold {
                    continue;
                }

                let mut nb = [n1, n2, n3, n4, n5, n6, n7, n8];
                nb.sort_unstable_by(|a, b| a.total_cmp(b));
                let med = (nb[3] + nb[4]) * 0.5;
                let mut dev = nb.map(|v| (v - med).abs());
                dev.sort_unstable_by(|a, b| a.total_cmp(b));
                // Local MAD guards against noisy regions (bright nebula, star halos).
                let sigma = ((dev[3] + dev[4]) * 0.5 * 1.4826).max(global_sigma);

                let excess = p - med;
                let is_hot = could_be_hot && excess > CC_HOT_SIGMA * sigma && {
                    // Brightest direct neighbour's excess over its own local background.
                    let spill = if is_bayer {
                        // Direct neighbours are other CFA colours: compare each with its own
                        // same-colour pixels two further out along the same axis.
                        let up = src[(y - 1) * w + x]
                            - 0.5 * (src[(y - 1) * w + x - 2] + src[(y - 1) * w + x + 2]);
                        let down = src[(y + 1) * w + x]
                            - 0.5 * (src[(y + 1) * w + x - 2] + src[(y + 1) * w + x + 2]);
                        let left = src[row_idx + x - 1]
                            - 0.5 * (src[(y - 2) * w + x - 1] + src[(y + 2) * w + x - 1]);
                        let right = src[row_idx + x + 1]
                            - 0.5 * (src[(y - 2) * w + x + 1] + src[(y + 2) * w + x + 1]);
                        up.max(down).max(left).max(right)
                    } else {
                        n2.max(n4).max(n5).max(n7) - med
                    };
                    spill < (CC_STAR_SPILL_RATIO * excess).max(CC_SPILL_NOISE_SIGMA * sigma)
                };

                let is_cold = could_be_cold && (med - p) > CC_COLD_SIGMA * sigma;

                if is_hot || is_cold {
                    out_row[x] = med;
                }
            }
        });

    out
}
