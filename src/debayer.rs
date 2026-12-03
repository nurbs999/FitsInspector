/// High-performance Debayering algorithms: SIMD/CPU-optimized Malvar-He-Cutler (MHC 5x5) and Bilinear.
use rayon::prelude::*;
use crate::types::{BayerPattern, DebayerAlgorithm};

/// Demosaic a single-channel Bayer pattern raw buffer into RGB buffers.
/// Returns a flat RGB buffer (3 floats per pixel: [R, G, B, R, G, B, ...]).
pub fn debayer(
    raw: &[f32],
    width: u32,
    height: u32,
    pattern: BayerPattern,
    algorithm: DebayerAlgorithm,
) -> Vec<f32> {
    let w = width as usize;
    let h = height as usize;

    if !pattern.is_bayer() || w < 5 || h < 5 {
        let plane_size = w * h;
        if raw.len() == plane_size * 3 {
            // Already 3-channel RGB planar [R plane, G plane, B plane] -> convert to interleaved [R, G, B]
            let r_plane = &raw[..plane_size];
            let g_plane = &raw[plane_size..2 * plane_size];
            let b_plane = &raw[2 * plane_size..3 * plane_size];

            let mut rgb = vec![0.0f32; plane_size * 3];
            rgb.par_chunks_exact_mut(3)
                .enumerate()
                .for_each(|(i, pixel)| {
                    pixel[0] = r_plane[i];
                    pixel[1] = g_plane[i];
                    pixel[2] = b_plane[i];
                });
            return rgb;
        }

        // Monochrome or small frame: replicate to 3 RGB channels
        let mut rgb = vec![0.0f32; raw.len() * 3];
        rgb.par_chunks_exact_mut(3)
            .zip(raw.par_iter())
            .for_each(|(pixel, &val)| {
                pixel[0] = val;
                pixel[1] = val;
                pixel[2] = val;
            });
        return rgb;
    }

    match algorithm {
        DebayerAlgorithm::MalvarHeCutler => debayer_mhc_fast(raw, w, h, pattern),
        DebayerAlgorithm::Bilinear => debayer_bilinear_fast(raw, w, h, pattern),
    }
}

// ─── Fast Malvar-He-Cutler (MHC 5x5) ──────────────────────────────────────────

fn debayer_mhc_fast(raw: &[f32], w: usize, h: usize, pattern: BayerPattern) -> Vec<f32> {
    let mut rgb = vec![0.0f32; w * h * 3];

    // Parallelize across rows with Rayon
    rgb.par_chunks_exact_mut(w * 3)
        .enumerate()
        .for_each(|(y, row_out)| {
            if y >= 2 && y < h - 2 {
                // Interior rows (vast majority of the image): ZERO bounds check, direct row slice pointers
                let r_m2 = &raw[(y - 2) * w..(y - 1) * w];
                let r_m1 = &raw[(y - 1) * w..y * w];
                let r_0  = &raw[y * w..(y + 1) * w];
                let r_p1 = &raw[(y + 1) * w..(y + 2) * w];
                let r_p2 = &raw[(y + 2) * w..(y + 3) * w];

                // Left border (x = 0, 1)
                for x in 0..2 {
                    let (r, g, b) = mhc_border_pixel(raw, w, h, x as isize, y as isize, pattern);
                    let idx = x * 3;
                    row_out[idx] = r;
                    row_out[idx + 1] = g;
                    row_out[idx + 2] = b;
                }

                // Inner core loop (x = 2 .. w - 2): Compiler auto-vectorizes with AVX2/FMA!
                for x in 2..w - 2 {
                    let (is_r, is_b, is_gr, is_gb) = bayer_cell_type(x, y, pattern);
                    let p = r_0[x];

                    let (r, g, b) = if is_r {
                        let g = 0.5 * p
                            + 0.25 * (r_0[x - 1] + r_0[x + 1] + r_m1[x] + r_p1[x])
                            - 0.125 * (r_0[x - 2] + r_0[x + 2] + r_m2[x] + r_p2[x]);
                        let b = -0.15 * p
                            + 0.25 * (r_m1[x - 1] + r_m1[x + 1] + r_p1[x - 1] + r_p1[x + 1])
                            - 0.125 * (r_0[x - 2] + r_0[x + 2] + r_m2[x] + r_p2[x]);
                        (p, g, b)
                    } else if is_b {
                        let g = 0.5 * p
                            + 0.25 * (r_0[x - 1] + r_0[x + 1] + r_m1[x] + r_p1[x])
                            - 0.125 * (r_0[x - 2] + r_0[x + 2] + r_m2[x] + r_p2[x]);
                        let r = -0.15 * p
                            + 0.25 * (r_m1[x - 1] + r_m1[x + 1] + r_p1[x - 1] + r_p1[x + 1])
                            - 0.125 * (r_0[x - 2] + r_0[x + 2] + r_m2[x] + r_p2[x]);
                        (r, g, p)
                    } else if is_gr {
                        let r = 0.625 * p + 0.5 * (r_0[x - 1] + r_0[x + 1])
                            - 0.125 * (r_0[x - 2] + r_0[x + 2] + r_m1[x] + r_p1[x])
                            + 0.0625 * (r_m2[x - 1] + r_m2[x + 1] + r_p2[x - 1] + r_p2[x + 1]);
                        let b = 0.625 * p + 0.5 * (r_m1[x] + r_p1[x])
                            - 0.125 * (r_m2[x] + r_p2[x] + r_0[x - 1] + r_0[x + 1])
                            + 0.0625 * (r_m1[x - 2] + r_m1[x + 2] + r_p1[x - 2] + r_p1[x + 2]);
                        (r, p, b)
                    } else if is_gb {
                        let b = 0.625 * p + 0.5 * (r_0[x - 1] + r_0[x + 1])
                            - 0.125 * (r_0[x - 2] + r_0[x + 2] + r_m1[x] + r_p1[x])
                            + 0.0625 * (r_m2[x - 1] + r_m2[x + 1] + r_p2[x - 1] + r_p2[x + 1]);
                        let r = 0.625 * p + 0.5 * (r_m1[x] + r_p1[x])
                            - 0.125 * (r_m2[x] + r_p2[x] + r_0[x - 1] + r_0[x + 1])
                            + 0.0625 * (r_m1[x - 2] + r_m1[x + 2] + r_p1[x - 2] + r_p1[x + 2]);
                        (r, p, b)
                    } else {
                        (p, p, p)
                    };

                    let idx = x * 3;
                    row_out[idx] = r.clamp(0.0, 1.0);
                    row_out[idx + 1] = g.clamp(0.0, 1.0);
                    row_out[idx + 2] = b.clamp(0.0, 1.0);
                }

                // Right border (x = w - 2, w - 1)
                for x in (w - 2)..w {
                    let (r, g, b) = mhc_border_pixel(raw, w, h, x as isize, y as isize, pattern);
                    let idx = x * 3;
                    row_out[idx] = r;
                    row_out[idx + 1] = g;
                    row_out[idx + 2] = b;
                }
            } else {
                // Top and bottom 2 border rows
                for x in 0..w {
                    let (r, g, b) = mhc_border_pixel(raw, w, h, x as isize, y as isize, pattern);
                    let idx = x * 3;
                    row_out[idx] = r;
                    row_out[idx + 1] = g;
                    row_out[idx + 2] = b;
                }
            }
        });

    rgb
}

#[inline(always)]
fn bayer_cell_type(x: usize, y: usize, pattern: BayerPattern) -> (bool, bool, bool, bool) {
    match pattern {
        BayerPattern::RGGB => (
            (x & 1 == 0) && (y & 1 == 0),
            (x & 1 == 1) && (y & 1 == 1),
            (x & 1 == 1) && (y & 1 == 0),
            (x & 1 == 0) && (y & 1 == 1),
        ),
        BayerPattern::BGGR => (
            (x & 1 == 1) && (y & 1 == 1),
            (x & 1 == 0) && (y & 1 == 0),
            (x & 1 == 0) && (y & 1 == 1),
            (x & 1 == 1) && (y & 1 == 0),
        ),
        BayerPattern::GRBG => (
            (x & 1 == 1) && (y & 1 == 0),
            (x & 1 == 0) && (y & 1 == 1),
            (x & 1 == 0) && (y & 1 == 0),
            (x & 1 == 1) && (y & 1 == 1),
        ),
        BayerPattern::GBRG => (
            (x & 1 == 0) && (y & 1 == 1),
            (x & 1 == 1) && (y & 1 == 0),
            (x & 1 == 1) && (y & 1 == 1),
            (x & 1 == 0) && (y & 1 == 0),
        ),
        BayerPattern::None => (false, false, false, false),
    }
}

#[inline(always)]
fn mhc_border_pixel(raw: &[f32], w: usize, h: usize, x: isize, y: isize, pattern: BayerPattern) -> (f32, f32, f32) {
    let get = |ix: isize, iy: isize| -> f32 {
        let cx = ix.clamp(0, (w - 1) as isize) as usize;
        let cy = iy.clamp(0, (h - 1) as isize) as usize;
        raw[cy * w + cx]
    };

    let (is_r, is_b, is_gr, is_gb) = bayer_cell_type(x.max(0) as usize, y.max(0) as usize, pattern);
    let p = get(x, y);

    let (r, g, b) = if is_r {
        let g = 0.5 * p
            + 0.25 * (get(x - 1, y) + get(x + 1, y) + get(x, y - 1) + get(x, y + 1))
            - 0.125 * (get(x - 2, y) + get(x + 2, y) + get(x, y - 2) + get(x, y + 2));
        let b = -0.15 * p
            + 0.25 * (get(x - 1, y - 1) + get(x + 1, y - 1) + get(x - 1, y + 1) + get(x + 1, y + 1))
            - 0.125 * (get(x - 2, y) + get(x + 2, y) + get(x, y - 2) + get(x, y + 2));
        (p, g, b)
    } else if is_b {
        let g = 0.5 * p
            + 0.25 * (get(x - 1, y) + get(x + 1, y) + get(x, y - 1) + get(x, y + 1))
            - 0.125 * (get(x - 2, y) + get(x + 2, y) + get(x, y - 2) + get(x, y + 2));
        let r = -0.15 * p
            + 0.25 * (get(x - 1, y - 1) + get(x + 1, y - 1) + get(x - 1, y + 1) + get(x + 1, y + 1))
            - 0.125 * (get(x - 2, y) + get(x + 2, y) + get(x, y - 2) + get(x, y + 2));
        (r, g, p)
    } else if is_gr || is_gb {
        let r = 0.5 * (get(x - 1, y) + get(x + 1, y));
        let b = 0.5 * (get(x, y - 1) + get(x, y + 1));
        (r, p, b)
    } else {
        (p, p, p)
    };

    (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
}

// ─── Fast Bilinear (2x2) ──────────────────────────────────────────────────────

fn debayer_bilinear_fast(raw: &[f32], w: usize, h: usize, pattern: BayerPattern) -> Vec<f32> {
    let mut rgb = vec![0.0f32; w * h * 3];

    rgb.par_chunks_exact_mut(w * 3)
        .enumerate()
        .for_each(|(y, row_out)| {
            if y >= 1 && y < h - 1 {
                let r_m1 = &raw[(y - 1) * w..y * w];
                let r_0  = &raw[y * w..(y + 1) * w];
                let r_p1 = &raw[(y + 1) * w..(y + 2) * w];

                for x in 1..w - 1 {
                    let (is_r, is_b, is_gr, is_gb) = bayer_cell_type(x, y, pattern);
                    let p = r_0[x];

                    let (r, g, b) = if is_r {
                        let g = 0.25 * (r_0[x - 1] + r_0[x + 1] + r_m1[x] + r_p1[x]);
                        let b = 0.25 * (r_m1[x - 1] + r_m1[x + 1] + r_p1[x - 1] + r_p1[x + 1]);
                        (p, g, b)
                    } else if is_b {
                        let g = 0.25 * (r_0[x - 1] + r_0[x + 1] + r_m1[x] + r_p1[x]);
                        let r = 0.25 * (r_m1[x - 1] + r_m1[x + 1] + r_p1[x - 1] + r_p1[x + 1]);
                        (r, g, p)
                    } else if is_gr {
                        let r = 0.5 * (r_0[x - 1] + r_0[x + 1]);
                        let b = 0.5 * (r_m1[x] + r_p1[x]);
                        (r, p, b)
                    } else if is_gb {
                        let b = 0.5 * (r_0[x - 1] + r_0[x + 1]);
                        let r = 0.5 * (r_m1[x] + r_p1[x]);
                        (r, p, b)
                    } else {
                        (p, p, p)
                    };

                    let idx = x * 3;
                    row_out[idx] = r.clamp(0.0, 1.0);
                    row_out[idx + 1] = g.clamp(0.0, 1.0);
                    row_out[idx + 2] = b.clamp(0.0, 1.0);
                }
            }
        });

    rgb
}
