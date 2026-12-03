use fits_inspector_lib::cosmetic::cosmetic_correction;

/// Deterministic approx-Gaussian noise (sum of 4 uniforms) so the test needs no RNG crate.
fn noisy_background(w: usize, h: usize, bg: f32, sigma: f32) -> Vec<f32> {
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    let mut uniform = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32
    };
    (0..w * h)
        .map(|_| {
            let s: f32 = (0..4).map(|_| uniform()).sum::<f32>() - 2.0; // var = 1/3
            bg + s * sigma * 1.732
        })
        .collect()
}

fn add_star(img: &mut [f32], w: usize, cx: f32, cy: f32, peak: f32, sigma_px: f32) {
    let h = img.len() / w;
    for y in 0..h {
        for x in 0..w {
            let d2 = (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2);
            if d2 < 100.0 {
                img[y * w + x] += peak * (-d2 / (2.0 * sigma_px * sigma_px)).exp();
            }
        }
    }
}

/// Realistic mono frame: high offset/sky pedestal (0.036 ≈ 2400 ADU), noise 0.0035.
/// The old implementation required the hot pixel to be 4× brighter than its neighbours
/// (pedestal included) and missed almost all of these.
#[test]
fn mono_hot_pixels_removed_stars_kept() {
    let (w, h) = (200, 200);
    let bg = 0.036;
    let mut img = noisy_background(w, h, bg, 0.0035);

    let hot = [(20, 20, 0.010), (50, 80, 0.030), (120, 33, 0.2), (170, 150, 0.9)];
    for &(x, y, amp) in &hot {
        img[y * w + x] = bg + amp;
    }
    let stars = [(100.0, 100.0, 0.3, 0.85), (60.0, 160.0, 0.05, 1.0), (150.0, 60.0, 0.6, 1.3)];
    for &(cx, cy, peak, s) in &stars {
        add_star(&mut img, w, cx, cy, peak, s);
    }

    let out = cosmetic_correction(&img, w, h, false);

    for &(x, y, _) in &hot {
        assert!((out[y * w + x] - bg).abs() < 0.015, "hot pixel at ({x},{y}) not removed: {}", out[y * w + x]);
    }
    for &(cx, cy, peak, _) in &stars {
        let i = cy as usize * w + cx as usize;
        assert_eq!(out[i], img[i], "star core at ({cx},{cy}) peak {peak} was altered");
    }
}

#[test]
fn bayer_hot_pixels_removed_stars_kept() {
    let (w, h) = (200, 200);
    let bg = 0.03;
    let mut img = noisy_background(w, h, bg, 0.003);
    let hot = [(40, 40, 0.05), (101, 51, 0.5), (150, 151, 0.95)];
    for &(x, y, amp) in &hot {
        img[y * w + x] = bg + amp;
    }
    add_star(&mut img, w, 100.0, 120.0, 0.4, 1.2);

    let out = cosmetic_correction(&img, w, h, true);
    for &(x, y, _) in &hot {
        assert!((out[y * w + x] - bg).abs() < 0.015, "CFA hot pixel at ({x},{y}) not removed");
    }
    let i = 120 * w + 100;
    assert_eq!(out[i], img[i], "CFA star core was altered");
}

#[test]
fn pure_noise_is_left_alone() {
    let (w, h) = (300, 300);
    let img = noisy_background(w, h, 0.04, 0.004);
    let out = cosmetic_correction(&img, w, h, false);
    let changed = img.iter().zip(&out).filter(|(a, b)| a != b).count();
    assert!(changed < 5, "{changed} noise pixels altered");
}
