/// Pixel-based star-quality estimator (star count, HFR/FWHM, eccentricity, SNR, trails).
///
/// Algorithm:
/// 1. Bayer mosaics are binned 2×2 into a superpixel luminance first.
/// 2. Local background map (sigma-clipped tile medians) + true pixel noise σ (same-colour differences).
/// 3. Stars = local maxima above local background + kσ that are neither hot pixels (too sharp)
///    nor extended structures (PI-like peak response test), with a minimum separation.
/// 4. Per star: flux-weighted centroid, Half-Flux Radius and aperture SNR; frame values are medians
///    over the brightest stars.
/// 5. Elongation: shape of each star's 5 % contour, averaged direction-aware (vector mean) over all stars.
use std::fs::File;
use std::path::Path;
use memmap2::Mmap;

// Detection / measurement parameters
// (Structure layers 5, sensitivity 0.5, Moffat β=4) on 455 IMX410 OSC frames:
// stars r=0.93, FWHM r=0.97, SNR vs. PSF SNR r=0.90. Elongation is deliberately *not* PI's
// eccentricity (per-star median): that rates sharp, undersampled stars as elongated.
/// Star peak must exceed the local background by this many σ (true per-pixel noise).
/// Mono: ≈ 6σ is PI-equivalent (PI's noise estimate ≈ true noise). Derived, not calibrated on mono data.
const SIGMA_THRESHOLD_MONO: f32 = 6.0;
/// Bayer (2×2-binned): PI measures noise on the raw mosaic, where the CFA pattern inflates it ~4×
/// (M45/IMX410: PI 50 ADU vs. 12.6 ADU true), so the PI-equivalent threshold is much higher.
const SIGMA_THRESHOLD_BAYER: f32 = 48.0;
/// Hot pixel / cosmic ray rejection: the brightest direct neighbour must carry at least
/// this fraction of the peak's excess over background.
const MIN_NEIGHBOR_FRACTION: f32 = 0.3;
/// Like PI's "Peak Response": peak excess over a ring at r = 4 px must be at least this fraction of
/// the excess over background. Rejects extended maxima (nebula crests, galaxy cores) that a star is not.
const PEAK_RESPONSE: f32 = 0.5;
/// Brightest stars used for HFR / FWHM / SNR (faint stars make these noisy).
const MAX_STARS: usize = 1000;
/// Upper bound of stars measured for elongation (all detected stars, bounded for runtime).
const MAX_SHAPE_STARS: usize = 20_000;
const MIN_STAR_SEPARATION: i32 = 8;
const RADIAL_WINDOW: i32 = 7;
/// Max analysed size per axis (after Bayer binning) — 4096 covers full frames of typical sensors.
const MAX_ANALYSIS_DIM: usize = 4096;
/// PI Moffat FWHM ≈ FWHM_PER_HFR × our HFR (2.0 for an ideal Gaussian; undersampling + binning lower it).
const FWHM_PER_HFR: f64 = 1.27;
/// Contour at which star shapes are measured, as a fraction of the peak.
const SHAPE_CONTOUR: f32 = 0.05;
/// Higher contour for series whose stars are all too faint for [`SHAPE_CONTOUR`].
const SHAPE_CONTOUR_FAINT: f32 = 0.10;
/// Half size of the window a contour must fit into (analysed pixels); large enough for long trails.
const SHAPE_WINDOW: usize = 32;
/// The contour must lie this many σ above the background.
const SHAPE_MIN_SIGMA: f32 = 4.0;
/// Fewer usable stars give no elongation.
const MIN_SHAPE_STARS: usize = 10;
/// Shapes are measured as if blurred by σ = 2 raw sensor pixels: on tiny stars an elongation of
/// about a pixel is invisible, although their plain eccentricity is high.
const SHAPE_BLUR_PX: f64 = 2.0;
/// Scale minimum: perfectly round within measuring accuracy.
const ROUND_ELONGATION: f64 = 0.1;
/// Frame elongation above which stars count as trailed.
const STAR_TRAIL_ELONGATION: f64 = 0.7;
/// Scales our SNR.
const SNR_SCALE: f64 = 2.367e-3;

/// Comprehensive star quality assessment metrics.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct StarQuality {
    pub hfr: Option<f64>,
    pub fwhm: Option<f64>,
    pub star_count: Option<u32>,
    /// Frame elongation (0.1 = round … 1 = line) at the 5 % contour.
    pub eccentricity: Option<f64>,
    /// The same at the 10 % contour (see `flagging::resolve_elongation`).
    pub eccentricity_faint: Option<f64>,
    pub snr: Option<f64>,
    pub star_trails: bool,
}

struct StarMetrics {
    hfr: f64,
    snr: f64,
}

/// Analyze star quality across a normalized float pixel buffer.
pub fn analyze_star_quality(plane: &[f32], width: u32, height: u32) -> StarQuality {
    analyze_star_quality_scaled(plane, width, height, width, height)
}

/// Analyze star quality on a subregion while accurately scaling star count to the full frame dimensions.
pub fn analyze_star_quality_scaled(
    plane: &[f32],
    sub_width: u32,
    sub_height: u32,
    full_width: u32,
    full_height: u32,
) -> StarQuality {
    analyze(plane, sub_width, sub_height, full_width, full_height, false)
}

/// `binned_bayer`: the plane is a 2×2-binned Bayer mosaic.
fn analyze(
    plane: &[f32],
    sub_width: u32,
    sub_height: u32,
    full_width: u32,
    full_height: u32,
    binned_bayer: bool,
) -> StarQuality {
    let (sigma_threshold, px_scale) = if binned_bayer { (SIGMA_THRESHOLD_BAYER, 2.0) } else { (SIGMA_THRESHOLD_MONO, 1.0) };
    let w = sub_width as usize;
    let h = sub_height as usize;
    if w < 16 || h < 16 || plane.len() < w * h {
        return StarQuality::default();
    }

    let (x0, x1, y0, y1, cw, ch) = if w > MAX_ANALYSIS_DIM || h > MAX_ANALYSIS_DIM {
        let cw = w.min(MAX_ANALYSIS_DIM);
        let ch = h.min(MAX_ANALYSIS_DIM);
        let sx = (w - cw) / 2;
        let sy = (h - ch) / 2;
        (sx, sx + cw, sy, sy + ch, cw, ch)
    } else {
        (0, w, 0, h, w, h)
    };

    let (_, mad) = robust_background_subregion(plane, w, x0, x1, y0, y1);
    let sigma_noise = high_freq_noise_subregion(plane, w, x0, x1, y0, y1, mad);
    // Thresholds relative to the *local* background (nebulae, gradients) and true pixel noise.
    // A global median + MAD threshold counts noise peaks inside bright nebulae as stars.
    let bg_map = BackgroundMap::new(plane, w, x0, x1, y0, y1);
    let det_sigma = sigma_noise.max(1e-6);

    let border = RADIAL_WINDOW as usize + 2;
    let scan_y0 = (y0 + border).min(y1);
    let scan_y1 = y1.saturating_sub(border);
    let scan_x0 = (x0 + border).min(x1);
    let scan_x1 = x1.saturating_sub(border);

    // Fast 2D occupancy grid with MIN_STAR_SEPARATION resolution for O(1) candidate separation
    let cell_size = MIN_STAR_SEPARATION as usize;
    let grid_w = (w + cell_size - 1) / cell_size;
    let grid_h = (h + cell_size - 1) / cell_size;
    let mut grid = vec![false; grid_w * grid_h];

    let mut star_peaks: Vec<(usize, usize, f32)> = Vec::with_capacity(MAX_STARS * 4);
    let max_peaks_to_collect = 50_000;

    // Detect peaks in the (binned) image directly: a star's peak scales with flux / FWHM², so the
    // count drops with bad seeing and transparency. (Box-smoothing first made
    // the count blind to FWHM; a "≥4 bright neighbours" test made it *rise* with bad seeing.)
    let threshold = sigma_threshold * det_sigma;

    for y in scan_y0..scan_y1 {
        let row_m1 = &plane[(y - 1) * w..y * w];
        let row_0 = &plane[y * w..(y + 1) * w];
        let row_p1 = &plane[(y + 1) * w..(y + 2) * w];

        for x in scan_x0..scan_x1 {
            let v = row_0[x];
            let bg = bg_map.at(x, y);
            if v - bg > threshold && v < 0.99 { // exclude heavily saturated pixels
                // 8-neighbour local maximum
                if v >= row_0[x - 1]
                    && v >= row_0[x + 1]
                    && v >= row_m1[x]
                    && v >= row_p1[x]
                    && v >= row_m1[x - 1]
                    && v >= row_m1[x + 1]
                    && v >= row_p1[x - 1]
                    && v >= row_p1[x + 1]
                {
                    // Hot pixel / cosmic ray: too sharp to be a star.
                    let nb_max = row_0[x - 1].max(row_0[x + 1]).max(row_m1[x]).max(row_p1[x]);
                    if nb_max - bg < MIN_NEIGHBOR_FRACTION * (v - bg) {
                        continue;
                    }
                    // Extended structure, not a star (median of 8 ring samples at r ≈ 4 px).
                    let mut ring = [
                        plane[y * w + x - 4], plane[y * w + x + 4], plane[(y - 4) * w + x], plane[(y + 4) * w + x],
                        plane[(y - 3) * w + x - 3], plane[(y - 3) * w + x + 3], plane[(y + 3) * w + x - 3], plane[(y + 3) * w + x + 3],
                    ];
                    ring.sort_unstable_by(f32::total_cmp);
                    let ring_level = 0.5 * (ring[3] + ring[4]);
                    if v - ring_level < PEAK_RESPONSE * (v - bg) {
                        continue;
                    }

                    let cell_x = x / cell_size;
                    let cell_y = y / cell_size;

                    // O(1) neighbor check in 3x3 cells
                    let mut too_close = false;
                    let cy_min = cell_y.saturating_sub(1);
                    let cy_max = (cell_y + 1).min(grid_h - 1);
                    let cx_min = cell_x.saturating_sub(1);
                    let cx_max = (cell_x + 1).min(grid_w - 1);

                    for gy in cy_min..=cy_max {
                        let row_offset = gy * grid_w;
                        for gx in cx_min..=cx_max {
                            if grid[row_offset + gx] {
                                too_close = true;
                                break;
                            }
                        }
                        if too_close {
                            break;
                        }
                    }

                    if !too_close {
                        grid[cell_y * grid_w + cell_x] = true;
                        star_peaks.push((x, y, v));
                        if star_peaks.len() >= max_peaks_to_collect {
                            break;
                        }
                    }
                }
            }
        }
        if star_peaks.len() >= max_peaks_to_collect {
            break;
        }
    }

    if star_peaks.is_empty() {
        return StarQuality {
            hfr: None,
            fwhm: None,
            star_count: Some(0),
            eccentricity: None,
            eccentricity_faint: None,
            snr: Some(0.0),
            star_trails: false,
        };
    }

    let raw_peak_count = star_peaks.len();
    // Scale detected count if analyzed on subregion to full sensor frame
    let count_scale = ((full_width as f64 * full_height as f64) / (cw as f64 * ch as f64).max(1.0)).max(1.0);
    let estimated_star_count = (raw_peak_count as f64 * count_scale).round() as u32;

    // Sort by peak brightness descending
    star_peaks.sort_unstable_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

    let blur_var = (SHAPE_BLUR_PX / px_scale).powi(2);
    let elongation_at = |fraction: f32| {
        let shapes = star_peaks
            .iter()
            .take(MAX_SHAPE_STARS)
            .filter_map(|&(x, y, _)| star_shape(plane, w, (x, y), bg_map.at(x, y), sigma_noise, fraction, blur_var))
            .collect();
        frame_elongation(shapes)
    };
    let eccentricity = elongation_at(SHAPE_CONTOUR);
    let eccentricity_faint = elongation_at(SHAPE_CONTOUR_FAINT);

    // Peaks are sorted brightest first, so these are the brightest measurable stars.
    let mut bright: Vec<StarMetrics> = Vec::with_capacity(star_peaks.len().min(MAX_STARS));

    for &(cx_int, cy_int, _) in &star_peaks {
        if bright.len() == MAX_STARS {
            break;
        }
        let local_bg = bg_map.at(cx_int, cy_int);
        if let Some(m) = compute_single_star_metrics(plane, w, cx_int, cy_int, local_bg, sigma_noise) {
            if m.hfr >= 0.5 && m.hfr <= (RADIAL_WINDOW as f64) * 1.5 {
                bright.push(m);
            }
        }
    }

    if bright.is_empty() {
        return StarQuality {
            hfr: None,
            fwhm: None,
            star_count: Some(estimated_star_count),
            eccentricity,
            eccentricity_faint,
            snr: Some(0.0),
            star_trails: false,
        };
    }

    // Median HFR of the brightest stars
    let mut hfrs: Vec<f64> = bright.iter().map(|m| m.hfr).collect();
    hfrs.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median_hfr = hfrs[hfrs.len() / 2];
    let fwhm = median_hfr * FWHM_PER_HFR;

    // Nebula-immune Frame Star SNR:
    // Combines the median local-background-subtracted aperture SNR of detected stars with
    // the square root of the detected star count (Total Stellar Signal / Total Aperture Noise).
    // This ensures that both star dimming AND loss of faint stars (e.g. from cirrus clouds)
    // cause a clear, monotonic drop in SNR without survivor bias.
    let mut snrs: Vec<f64> = bright.iter().map(|m| m.snr).collect();
    snrs.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median_star_snr = snrs[snrs.len() / 2];
    let star_count_factor = if full_width >= 512 && full_height >= 512 {
        (estimated_star_count.max(1) as f64 / 100.0).sqrt()
    } else {
        1.0
    };
    let frame_snr = median_star_snr * star_count_factor * 0.25 * SNR_SCALE;

    let star_trails = eccentricity.is_some_and(|e| e > STAR_TRAIL_ELONGATION);

    StarQuality {
        hfr: Some(median_hfr),
        fwhm: Some(fwhm),
        star_count: Some(estimated_star_count),
        eccentricity,
        eccentricity_faint,
        snr: Some(frame_snr),
        star_trails,
    }
}

/// Estimate the HFR (in pixels) of stars in a single-plane pixel buffer normalized to `[0.0, 1.0]`.
/// Preserved for backward compatibility and test suites.
pub fn estimate_hfr(plane: &[f32], width: u32, height: u32) -> Option<f64> {
    analyze_star_quality(plane, width, height).hfr
}

/// Compute subpixel centroid, Half-Flux Radius and nebula-immune local aperture SNR around a detected star peak.
fn compute_single_star_metrics(
    plane: &[f32],
    w: usize,
    cx_int: usize,
    cy_int: usize,
    background: f32,
    sigma_noise: f32,
) -> Option<StarMetrics> {
    let mut sum_flux = 0.0f64;
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;

    let cxi = cx_int as i32;
    let cyi = cyi_val(cy_int);

    // Estimate local sky/nebula background around this specific star from the outer perimeter ring
    // of the [-RADIAL_WINDOW..=RADIAL_WINDOW] box. Using the 35th percentile of perimeter pixels
    // accurately captures local Ha/OIII emission nebula brightness while rejecting adjacent stars.
    let mut ring_pixels = [0.0f32; (8 * RADIAL_WINDOW) as usize];
    let mut ring_len = 0usize;
    for dy in -RADIAL_WINDOW..=RADIAL_WINDOW {
        for dx in -RADIAL_WINDOW..=RADIAL_WINDOW {
            if dx.abs() == RADIAL_WINDOW || dy.abs() == RADIAL_WINDOW {
                let px = (cxi + dx) as usize;
                let py = (cyi + dy) as usize;
                ring_pixels[ring_len] = plane[py * w + px];
                ring_len += 1;
            }
        }
    }
    let ring_slice = &mut ring_pixels[..ring_len];
    ring_slice.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let local_bg = ring_slice[(ring_len * 35) / 100].max(background * 0.5);

    // First pass: compute centroid in a tight window
    for dy in -3..=3 {
        for dx in -3..=3 {
            let px = cxi + dx;
            let py = cyi + dy;
            let idx = py as usize * w + px as usize;
            let f = (plane[idx] - background).max(0.0) as f64;
            sum_flux += f;
            sum_x += f * px as f64;
            sum_y += f * py as f64;
        }
    }

    if sum_flux <= 1e-5 {
        return None;
    }

    let cx = sum_x / sum_flux;
    let cy = sum_y / sum_flux;

    // Second pass: background-subtracted radial flux profile, (r, flux) per pixel of the window
    let mut radial_samples: Vec<(f64, f64)> = Vec::with_capacity((2 * RADIAL_WINDOW + 1).pow(2) as usize);
    let mut total_flux = 0.0f64;
    let mut aperture_net_flux = 0.0f64;
    let mut aperture_npix = 0usize;

    for dy in -RADIAL_WINDOW..=RADIAL_WINDOW {
        for dx in -RADIAL_WINDOW..=RADIAL_WINDOW {
            let px = cxi + dx;
            let py = cyi + dy;
            let idx = py as usize * w + px as usize;
            let pix_val = plane[idx];
            let f = (pix_val - background).max(0.0) as f64;
            let rx = px as f64 - cx;
            let ry = py as f64 - cy;
            let r = (rx.powi(2) + ry.powi(2)).sqrt();
            radial_samples.push((r, f));
            total_flux += f;

            if r <= 4.5 {
                aperture_net_flux += (pix_val - local_bg).max(0.0) as f64;
                aperture_npix += 1;
            }
        }
    }

    if total_flux <= 1e-5 {
        return None;
    }

    let noise_denom = (sigma_noise.max(1e-5) as f64) * (aperture_npix.max(1) as f64).sqrt();
    let snr = (aperture_net_flux / noise_denom).max(0.0);

    radial_samples.sort_unstable_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let half_flux = total_flux * 0.5;
    let mut cumulative = 0.0f64;
    let mut hfr = RADIAL_WINDOW as f64;

    for &(r, f) in &radial_samples {
        cumulative += f;
        if cumulative >= half_flux {
            hfr = r;
            break;
        }
    }

    Some(StarMetrics { hfr, snr })
}

/// Shape of one star: elongation e² and direction, as the vector (e²·cos 2θ, e²·sin 2θ).
struct StarShape {
    e2_cos: f64,
    e2_sin: f64,
    /// More than one brightness peak: a close double star, or a trailed / jumped star.
    multi_peak: bool,
}

/// Measures the connected area around a peak that is brighter than `fraction` of the peak.
/// Low contours include the faint tails that tracking errors leave around a round core.
/// `None` if the contour drowns in noise or does not close inside the window.
fn star_shape(
    plane: &[f32],
    w: usize,
    peak: (usize, usize),
    background: f32,
    sigma_noise: f32,
    fraction: f32,
    blur_var: f64,
) -> Option<StarShape> {
    const R: usize = SHAPE_WINDOW;
    const SIDE: usize = 2 * R + 1;
    let h = plane.len() / w;
    let (px, py) = peak;
    let level = fraction * (plane[py * w + px] - background);
    if level < SHAPE_MIN_SIGMA * sigma_noise {
        return None;
    }

    // Flood fill from the peak; (dx, dy) are window coordinates with the peak at (R, R).
    let mut seen = [false; SIDE * SIDE];
    seen[R * SIDE + R] = true;
    let mut stack = vec![(R, R)];
    let mut count = 0usize;
    let mut multi_peak = false;
    let (mut s, mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    while let Some((dx, dy)) = stack.pop() {
        let (x, y) = ((px + dx).wrapping_sub(R), (py + dy).wrapping_sub(R));
        if dx == 0 || dy == 0 || dx == SIDE - 1 || dy == SIDE - 1 || x == 0 || y == 0 || x >= w - 1 || y >= h - 1 {
            return None; // contour leaves the window or the image
        }
        let i = y * w + x;
        let excess = plane[i] - background;
        count += 1;

        // Weight 0 → 1 between one and two times the contour level: nearly flat, so the bright core
        // does not hide the tails, but without the pixel steps of a hard edge.
        let f = ((excess - level) / level).min(1.0) as f64;
        let (fx, fy) = (dx as f64 - R as f64, dy as f64 - R as f64);
        s += f;
        sx += f * fx;
        sy += f * fy;
        sxx += f * fx * fx;
        syy += f * fy * fy;
        sxy += f * fx * fy;

        if !multi_peak && (dx.abs_diff(R) > 1 || dy.abs_diff(R) > 1) && excess > level + 5.0 * sigma_noise {
            multi_peak = [i - w - 1, i - w, i - w + 1, i - 1, i + 1, i + w - 1, i + w, i + w + 1]
                .iter()
                .all(|&n| plane[i] >= plane[n]);
        }

        for (nx, ny) in [(dx - 1, dy), (dx + 1, dy), (dx, dy - 1), (dx, dy + 1)] {
            let n = (py + ny - R) * w + (px + nx - R);
            if !seen[ny * SIDE + nx] && plane[n] - background > level {
                seen[ny * SIDE + nx] = true;
                stack.push((nx, ny));
            }
        }
    }
    if count < 5 || s <= 0.0 {
        return None;
    }

    let (mx, my) = (sx / s, sy / s);
    let vxx = sxx / s - mx * mx + blur_var;
    let vyy = syy / s - my * my + blur_var;
    let vxy = sxy / s - mx * my;
    // e² = 1 − λ₂/λ₁ = Δ/λ₁, and (vxx − vyy, 2·vxy) = Δ·(cos 2θ, sin 2θ).
    let lambda1 = 0.5 * (vxx + vyy + (vxx - vyy).hypot(2.0 * vxy));
    Some(StarShape { e2_cos: (vxx - vyy) / lambda1, e2_sin: 2.0 * vxy / lambda1, multi_peak })
}

/// Frame elongation = length of the mean shape vector, reported like an eccentricity.
/// Random per-star shapes (pixel sampling of sharp stars, noise) cancel out; only a common
/// elongation (tracking, wind) remains — which is what the eye sees when blinking frames.
/// `None` with fewer than [`MIN_SHAPE_STARS`] usable stars.
fn frame_elongation(mut shapes: Vec<StarShape>) -> Option<f64> {
    // A few multi-peaked stars are close doubles; if most are, the whole frame is trailed.
    let singles = shapes.iter().filter(|s| !s.multi_peak).count();
    if singles >= MIN_SHAPE_STARS && singles * 2 > shapes.len() {
        shapes.retain(|s| !s.multi_peak);
    }
    if shapes.len() < MIN_SHAPE_STARS {
        return None;
    }
    let n = shapes.len() as f64;
    let (c, s) = shapes.iter().fold((0.0, 0.0), |(c, s), m| (c + m.e2_cos, s + m.e2_sin));
    Some((c / n).hypot(s / n).sqrt().clamp(ROUND_ELONGATION, 0.99))
}

#[inline(always)]
fn cyi_val(cy_int: usize) -> i32 {
    cy_int as i32
}

/// Estimate high-frequency pixel noise ($\sigma_{\text{noise}}$) using the median absolute difference
/// of same-color-channel neighbor pixels (`|I(x+2, y) - I(x, y)|`).
/// Stepping by 2 in X cancels both smooth emission nebula structures (Ha/OIII gradients)
/// and raw Bayer CFA channel offsets (R-G-R-G / G-B-G-B), isolating true photon + read noise.
fn high_freq_noise_subregion(
    plane: &[f32],
    w: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    fallback_mad: f32,
) -> f32 {
    if x1.saturating_sub(x0) < 4 || y1.saturating_sub(y0) < 2 {
        return fallback_mad.max(1e-5);
    }
    let sub_w = x1 - x0 - 2;
    let sub_h = y1 - y0;
    let total_pairs = (sub_w / 2).max(1) * (sub_h / 2).max(1);
    let step = (total_pairs / 15_000).max(1);

    let mut diffs: Vec<f32> = Vec::with_capacity(16_000);
    let mut count = 0usize;
    let x_end = x1 - 2;

    for y in (y0..y1).step_by(2) {
        let row = &plane[y * w..y * w + x1];
        for x in (x0..x_end).step_by(2) {
            count += 1;
            if count % step == 0 {
                let d = (row[x + 2] - row[x]).abs();
                diffs.push(d);
            }
        }
    }

    if diffs.is_empty() {
        return fallback_mad.max(1e-5);
    }

    diffs.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median_diff = diffs[diffs.len() / 2];

    // For Gaussian noise, E[Median(|X_1 - X_2|)] = sqrt(2) * sigma / 1.4826
    // => sigma = Median(|X_1 - X_2|) * (1.4826 / sqrt(2)) = Median(|X_1 - X_2|) * 1.048356
    let hf_sigma = median_diff * 1.048_356;
    if hf_sigma > 1e-6 {
        hf_sigma
    } else {
        fallback_mad.max(1e-4)
    }
}

/// Coarse background map: sigma-clipped median per tile, so stars are rejected and nebulae / gradients kept.
struct BackgroundMap {
    tiles: Vec<f32>,
    cols: usize,
    x0: usize,
    y0: usize,
}

impl BackgroundMap {
    const TILE: usize = 32;

    fn new(plane: &[f32], w: usize, x0: usize, x1: usize, y0: usize, y1: usize) -> Self {
        let cols = (x1 - x0).div_ceil(Self::TILE);
        let rows = (y1 - y0).div_ceil(Self::TILE);
        let mut vals: Vec<f64> = Vec::with_capacity(Self::TILE * Self::TILE / 4);
        let mut tiles = Vec::with_capacity(cols * rows);
        for ty in 0..rows {
            for tx in 0..cols {
                vals.clear();
                let (xs, ys) = (x0 + tx * Self::TILE, y0 + ty * Self::TILE);
                for y in (ys..(ys + Self::TILE).min(y1)).step_by(2) {
                    for x in (xs..(xs + Self::TILE).min(x1)).step_by(2) {
                        vals.push(plane[y * w + x] as f64);
                    }
                }
                tiles.push(clipped_median(&mut vals).unwrap_or(0.0) as f32);
            }
        }
        Self { tiles, cols, x0, y0 }
    }

    // ponytail: nearest tile, no interpolation — fine for 32 px tiles vs. 5σ detection threshold.
    #[inline]
    fn at(&self, x: usize, y: usize) -> f32 {
        let tx = ((x - self.x0) / Self::TILE).min(self.cols - 1);
        let ty = (y - self.y0) / Self::TILE;
        self.tiles[(ty * self.cols + tx).min(self.tiles.len() - 1)]
    }
}

/// Compute fast background median + MAD on subregion with zero vector reallocations.
fn robust_background_subregion(
    plane: &[f32],
    w: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
) -> (f32, f32) {
    let sub_w = x1 - x0;
    let sub_h = y1 - y0;
    let total_pixels = sub_w * sub_h;
    let step = (total_pixels / 15_000).max(1);

    let mut sample: Vec<f32> = Vec::with_capacity(16_000);
    let mut count = 0;
    for y in (y0..y1).step_by(2) {
        let row = &plane[y * w..y * w + x1];
        for x in (x0..x1).step_by(2) {
            count += 1;
            if count % step == 0 {
                sample.push(row[x]);
            }
        }
    }

    if sample.is_empty() {
        return (0.0, 0.0);
    }

    sample.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = sample[sample.len() / 2];

    let mut dev: Vec<f32> = sample.iter().map(|&v| (v - median).abs()).collect();
    dev.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mad = dev[dev.len() / 2] * 1.4826;

    (median, mad)
}

/// Comprehensive fast memory-mapped star quality estimation directly from file path without decoding entire frame.
///
/// Raw OSC frames (Bayer mosaic) are first binned 2×2 into a superpixel luminance plane (R+G+G+B).
/// Analysing the mosaic directly fails: the CFA pattern itself looks like a field of "stars"
/// (green sky pixels sit far above red/blue ones). HFR / FWHM are reported in raw sensor pixels.
pub fn analyze_star_quality_from_path(path: &Path) -> Option<StarQuality> {
    let file = File::open(path).ok()?;
    let mmap = unsafe { Mmap::map(&file).ok()? };

    // Fast path: 16-bit FITS (the standard for raw camera files), decoding only the analysed region.
    if !mmap.starts_with(b"XISF0100") {
        let (cards, data_offset) = crate::fits::parse_header_cards_slice(&mmap).ok()?;
        let get = |k: &str| cards.get(k).and_then(|v| crate::fits::parse_f64_str(v));
        if get("BITPIX").unwrap_or(16.0) as i32 == 16 {
            let w = get("NAXIS1").unwrap_or(0.0) as usize;
            let h = get("NAXIS2").unwrap_or(0.0) as usize;
            let bayer = cards
                .get("BAYERPAT")
                .or_else(|| cards.get("COLORTYP"))
                .is_some_and(|s| crate::types::BayerPattern::from_str(s).is_bayer());
            let raw_bytes = mmap.get(data_offset..)?;
            if w < 16 || h < 16 || raw_bytes.len() < w * h * 2 {
                return None;
            }

            // Decode only the central region that will be analysed (MAX_ANALYSIS_DIM after binning).
            let bin = if bayer { 2 } else { 1 };
            let cw = w.min(MAX_ANALYSIS_DIM * bin) / bin * bin;
            let ch = h.min(MAX_ANALYSIS_DIM * bin) / bin * bin;
            let (sx, sy) = ((w - cw) / 2, (h - ch) / 2);

            let bzero = get("BZERO");
            let bscale = get("BSCALE").unwrap_or(1.0) as f32;
            let inv_65535 = 1.0f32 / 65535.0f32;
            let mut sub_plane = vec![0.0f32; cw * ch];
            for (row_idx, y) in (sy..sy + ch).enumerate() {
                let row_byte_offset = (y * w + sx) * 2;
                let out_row = &mut sub_plane[row_idx * cw..(row_idx + 1) * cw];
                let in_bytes = &raw_bytes[row_byte_offset..row_byte_offset + cw * 2];
                for (out, c) in out_row.iter_mut().zip(in_bytes.chunks_exact(2)) {
                    let val = match bzero {
                        Some(bz) => i16::from_be_bytes([c[0], c[1]]) as f32 * bscale + bz as f32,
                        None => u16::from_be_bytes([c[0], c[1]]) as f32 * bscale,
                    };
                    *out = (val * inv_65535).clamp(0.0, 1.0);
                }
            }
            return Some(analyze_plane(&sub_plane, cw, ch, w, h, bayer));
        }
    }

    // Fallback: float FITS, 8/32-bit integer and XISF via the full decoder.
    drop(mmap);
    let raw = crate::fits::read_raw_frame(path).ok()?;
    let (w, h) = (raw.width as usize, raw.height as usize);
    if w < 16 || h < 16 || raw.data.len() < w * h {
        return None;
    }
    // Multi-plane (already debayered) data: first plane only.
    let bayer = raw.channels == 1 && raw.meta.bayer_pattern.is_bayer();
    Some(analyze_plane(&raw.data[..w * h], w, h, w, h, bayer))
}

/// Analyse a (sub)plane of a `full_w × full_h` frame, binning Bayer mosaics 2×2 first.
pub fn analyze_plane(plane: &[f32], w: usize, h: usize, full_w: usize, full_h: usize, bayer: bool) -> StarQuality {
    if !bayer {
        return analyze_star_quality_scaled(plane, w as u32, h as u32, full_w as u32, full_h as u32);
    }
    let (bw, bh) = (w / 2, h / 2);
    let mut binned = vec![0.0f32; bw * bh];
    for y in 0..bh {
        let r0 = &plane[2 * y * w..];
        let r1 = &plane[(2 * y + 1) * w..];
        for x in 0..bw {
            binned[y * bw + x] = 0.25 * (r0[2 * x] + r0[2 * x + 1] + r1[2 * x] + r1[2 * x + 1]);
        }
    }
    let mut sq = analyze(
        &binned, bw as u32, bh as u32, (full_w / 2) as u32, (full_h / 2) as u32, true,
    );
    // Back to raw sensor pixels.
    sq.hfr = sq.hfr.map(|v| v * 2.0);
    sq.fwhm = sq.fwhm.map(|v| v * 2.0);
    sq
}

/// Fast memory-mapped HFR estimation directly from file path without decoding entire frame.
pub fn estimate_hfr_from_path(path: &Path) -> Option<f64> {
    analyze_star_quality_from_path(path).and_then(|sq| sq.hfr)
}

/// Fast memory-mapped median ADU estimation directly from file path.
/// Returns the median of all sampled pixels in raw ADU (not normalised), matching
/// what acquisition software writes into the MEDIAN / MEDBKGD header card.
pub fn estimate_median_from_path(path: &Path) -> Option<f64> {
    estimate_background_from_path(path).map(|(median, _)| median)
}

/// One sampling pass over the frame returning `(median, sky_background)` in raw ADU.
/// See [`sky_background_from_samples`] for how the sky background differs from the plain median.
pub fn estimate_background_from_path(path: &Path) -> Option<(f64, f64)> {
    let (mut samples, width, height) = sample_adu_from_path(path)?;
    let sky = sky_background_from_samples(&samples, width, height)?;
    let mid = samples.len() / 2;
    samples.select_nth_unstable_by(mid, |a, b| a.1.total_cmp(&b.1));
    Some((samples[mid].1, sky))
}

/// Sky background brightness that ignores stars and extended objects (nebulae, galaxies).
///
/// `samples` are `(linear pixel index, ADU)` pairs spread over a `width × height` frame.
/// 1. The frame is split into a grid of tiles.
/// 2. Per tile, stars / hot pixels are removed by iterative median ± k·σ (MAD) clipping;
///    the clipped median is that tile's local background.
/// 3. Tiles covering nebulosity are brighter than empty sky, so the 25th percentile of all tile
///    backgrounds is taken as the sky level. It still tracks twilight, moon glow and clouds,
///    because those brighten (nearly) every tile at once.
pub fn sky_background_from_samples(samples: &[(usize, f64)], width: usize, height: usize) -> Option<f64> {
    const GRID: usize = 8;
    if width == 0 || height == 0 || samples.is_empty() {
        return None;
    }
    let mut tiles: Vec<Vec<f64>> = vec![Vec::new(); GRID * GRID];
    for &(idx, v) in samples {
        let (x, y) = (idx % width, idx / width);
        let t = (y * GRID / height).min(GRID - 1) * GRID + (x * GRID / width).min(GRID - 1);
        tiles[t].push(v);
    }

    let mut tile_bg: Vec<f64> = tiles
        .iter_mut()
        .filter(|t| t.len() >= 16)
        .filter_map(|t| clipped_median(t))
        .collect();
    if tile_bg.is_empty() {
        return None;
    }
    tile_bg.sort_unstable_by(f64::total_cmp);
    Some(tile_bg[tile_bg.len() / 4])
}

/// Median after 3 rounds of asymmetric sigma clipping (stars are only ever brighter than sky).
fn clipped_median(vals: &mut Vec<f64>) -> Option<f64> {
    let median_of = |v: &mut Vec<f64>| -> f64 {
        v.sort_unstable_by(f64::total_cmp);
        v[v.len() / 2]
    };
    for _ in 0..3 {
        let med = median_of(vals);
        let mut dev: Vec<f64> = vals.iter().map(|v| (v - med).abs()).collect();
        let sigma = (median_of(&mut dev) * 1.4826).max(1e-9);
        let before = vals.len();
        vals.retain(|&v| v >= med - 4.0 * sigma && v <= med + 2.5 * sigma);
        if vals.is_empty() {
            return None;
        }
        if vals.len() == before {
            break;
        }
    }
    Some(median_of(vals))
}

/// Subsample ~64 000 pixels evenly across the frame as `(linear index, raw ADU)`.
/// Skips the first / last 5 % of rows to avoid vignetted corners.
fn sample_adu_from_path(path: &Path) -> Option<(Vec<(usize, f64)>, usize, usize)> {
    const TARGET_SAMPLES: usize = 64_000;
    let file = File::open(path).ok()?;
    let mmap = unsafe { Mmap::map(&file).ok()? };

    let is_xisf = mmap.starts_with(b"XISF0100");
    let header = if is_xisf { None } else { crate::fits::parse_header_cards_slice(&mmap).ok() };
    let int_layout = header.as_ref().and_then(|(cards, data_offset)| {
        let get = |k: &str| cards.get(k).and_then(|v| crate::fits::parse_f64_str(v));
        let bitpix = get("BITPIX").unwrap_or(16.0) as i32;
        matches!(bitpix, 8 | 16 | 32).then(|| {
            (bitpix, get("NAXIS1").unwrap_or(0.0) as usize, get("NAXIS2").unwrap_or(0.0) as usize,
             get("BZERO"), get("BSCALE").unwrap_or(1.0), *data_offset)
        })
    });

    let sample_range = |width: usize, height: usize| {
        let border_rows = (height / 20).max(1);
        // Odd step so consecutive samples alternate Bayer CFA columns.
        let step = ((width * (height - 2 * border_rows)) / TARGET_SAMPLES).max(1) | 1;
        (border_rows * width..(height - border_rows) * width).step_by(step)
    };

    let mut samples: Vec<(usize, f64)> = Vec::with_capacity(TARGET_SAMPLES + 1024);

    if let Some((bitpix, width, height, bzero_opt, bscale, data_offset)) = int_layout {
        if width < 4 || height < 4 { return None; }
        let raw_bytes = mmap.get(data_offset..)?;
        let bpp = (bitpix / 8) as usize;
        if raw_bytes.len() < width * height * bpp { return None; }
        for idx in sample_range(width, height) {
            let b = &raw_bytes[idx * bpp..];
            let adu = match (bitpix, bzero_opt) {
                (16, Some(bz)) => i16::from_be_bytes([b[0], b[1]]) as f64 * bscale + bz,
                (16, None) => u16::from_be_bytes([b[0], b[1]]) as f64 * bscale,
                (32, bz) => i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f64 * bscale + bz.unwrap_or(0.0),
                (_, bz) => b[0] as f64 * bscale + bz.unwrap_or(0.0),
            };
            samples.push((idx, adu));
        }
        return Some((samples, width, height));
    }

    // Float FITS and XISF: decode normalized and scale back to the 16-bit ADU range.
    drop(mmap);
    let raw = crate::fits::read_raw_frame(path).ok()?;
    let (width, height) = (raw.width as usize, raw.height as usize);
    if width < 4 || height < 4 || raw.data.len() < width * height { return None; }
    for idx in sample_range(width, height) {
        samples.push((idx, raw.data[idx] as f64 * 65535.0));
    }
    Some((samples, width, height))
}
