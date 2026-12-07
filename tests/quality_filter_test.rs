use fits_inspector_lib::hfr::analyze_star_quality;
use std::path::PathBuf;

/// Render synthetic elongated stars (star trails / tracking loss)
fn synth_elongated_star_field(width: usize, height: usize, sigma_major: f32, sigma_minor: f32) -> Vec<f32> {
    synth_star_field(width, height, sigma_major, sigma_minor, false)
}

/// `alternate`: every other star is elongated along Y instead of X (no common direction).
fn synth_star_field(width: usize, height: usize, sigma_major: f32, sigma_minor: f32, alternate: bool) -> Vec<f32> {
    let background = 0.02f32;
    let mut img = vec![background; width * height];

    let positions = [
        (40usize, 40usize),
        (120, 60),
        (200, 100),
        (80, 160),
        (170, 190),
        (225, 40),
        (40, 100),
        (130, 120),
        (40, 215),
        (120, 225),
        (220, 225),
        (160, 30),
    ];

    for (i, &(cx, cy)) in positions.iter().enumerate() {
        let (sigma_major, sigma_minor) =
            if alternate && i % 2 == 1 { (sigma_minor, sigma_major) } else { (sigma_major, sigma_minor) };
        let radius = (sigma_major.max(sigma_minor) * 4.0).ceil() as i32;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let px = cx as i32 + dx;
                let py = cy as i32 + dy;
                if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                    continue;
                }
                // Elongated along X axis (horizontal star trail)
                let term_x = (dx * dx) as f32 / (2.0 * sigma_major * sigma_major);
                let term_y = (dy * dy) as f32 / (2.0 * sigma_minor * sigma_minor);
                let amp = 0.9 * (-(term_x + term_y)).exp();
                let idx = py as usize * width + px as usize;
                img[idx] = (img[idx] + amp).min(1.0);
            }
        }
    }

    img
}

#[test]
fn test_round_vs_trailed_stars_eccentricity() {
    let (w, h) = (256usize, 256usize);

    // 1. Round stars: sigma_x = sigma_y = 1.6
    let round_img = synth_elongated_star_field(w, h, 1.6, 1.6);
    let round_quality = analyze_star_quality(&round_img, w as u32, h as u32);
    let round_ecc = round_quality.eccentricity.expect("Round stars should have eccentricity");
    assert!(round_ecc < 0.11, "Round stars should sit at the scale minimum, got {}", round_ecc);
    assert!(!round_quality.star_trails, "Round stars should not flag star trails");

    // 2. Trailed stars: sigma_x = 4.5, sigma_y = 1.0 (streak)
    let trail_img = synth_elongated_star_field(w, h, 4.5, 1.0);
    let trail_quality = analyze_star_quality(&trail_img, w as u32, h as u32);
    let trail_ecc = trail_quality.eccentricity.expect("Trailed stars should have eccentricity");
    assert!(trail_ecc > 0.65, "Trailed stars should have high eccentricity, got {}", trail_ecc);
    assert!(trail_quality.star_trails, "Trailed stars should be detected as star trails");
}

#[test]
fn elongation_ignores_randomly_oriented_star_shapes() {
    let (w, h) = (256usize, 256usize);
    let aligned = analyze_star_quality(&synth_star_field(w, h, 2.2, 1.4, false), w as u32, h as u32);
    let mixed = analyze_star_quality(&synth_star_field(w, h, 2.2, 1.4, true), w as u32, h as u32);
    let (a, m) = (aligned.eccentricity.unwrap(), mixed.eccentricity.unwrap());
    assert!(a > 0.48, "aligned elliptical stars should read as elongated, got {}", a);
    assert!(m < a * 0.6, "per-star shapes without a common direction should mostly cancel, got {} vs aligned {}", m, a);
}

#[test]
fn long_trails_and_faint_tails_are_measured() {
    let (w, h) = (256usize, 256usize);
    // 5 % contour about 44 px long.
    let long = analyze_star_quality(&synth_star_field(w, h, 9.0, 1.6, false), w as u32, h as u32);
    assert!(long.eccentricity.unwrap() > 0.85, "{:?}", long.eccentricity);

    // Round core plus a 10 % tail 6 px to the side (mount jump): the bright core must not hide it.
    let round = synth_star_field(w, h, 1.8, 1.8, false);
    let tail: Vec<f32> = (0..w * h).map(|i| round[i] + if i % w >= 6 { 0.1 * (round[i - 6] - 0.02) } else { 0.0 }).collect();
    let tail = analyze_star_quality(&tail, w as u32, h as u32);
    assert!(tail.eccentricity.unwrap() > 0.48, "{:?}", tail.eccentricity);
}

#[test]
fn too_few_stars_give_no_elongation() {
    let (w, h) = (256usize, 256usize);
    let img = synth_star_field(w, h, 1.6, 1.6, false);
    let half = analyze_star_quality(&img[..w * 110], w as u32, 110);
    assert!(half.star_count.unwrap() > 0 && half.eccentricity.is_none());
}

/// Hand-rated demo frames must land in the matching zone of the fixed elongation scale.
#[test]
fn demo_frames_match_their_visual_rating() {
    use fits_inspector_lib::flagging::{ELONGATION_BAD, ELONGATION_CHECK};
    for (name, lo, hi) in [
        ("0006_1.97_OSC.fits", 0.0, ELONGATION_CHECK),
        ("0002_2.36_MONO.fits", ELONGATION_CHECK, ELONGATION_BAD),
        ("0002_2.41_MONO.fits", ELONGATION_CHECK, ELONGATION_BAD),
        ("4.88_120.00s_0095.fits", ELONGATION_BAD, 1.0),
        ("4.36_300.00s_0027.fits", ELONGATION_BAD, 1.0),
    ] {
        let path = PathBuf::from("demo_fits").join(name);
        if !path.exists() {
            continue;
        }
        let started = std::time::Instant::now();
        let sq = fits_inspector_lib::hfr::analyze_star_quality_from_path(&path).unwrap();
        println!("{}: {:?} in {:?}", name, sq, started.elapsed());
        let e = sq.eccentricity.unwrap();
        assert!((lo..hi).contains(&e), "{}: {} not in {}..{}", name, e, lo, hi);
    }
}

#[test]
fn test_demo_fits_snr_good_vs_bad_frame() {
    let good_path = PathBuf::from("demo_fits/0002_2.36_MONO.fits");
    let bad_path = PathBuf::from("demo_fits/0002_2.41_MONO.fits");
    if !good_path.exists() || !bad_path.exists() {
        return;
    }

    let sq_good = fits_inspector_lib::hfr::analyze_star_quality_from_path(&good_path)
        .expect("Should analyze good demo FITS");
    let sq_bad = fits_inspector_lib::hfr::analyze_star_quality_from_path(&bad_path)
        .expect("Should analyze bad demo FITS");

    let good_stars = sq_good.star_count.unwrap_or(0);
    let bad_stars = sq_bad.star_count.unwrap_or(0);
    let good_snr = sq_good.snr.unwrap_or(0.0);
    let bad_snr = sq_bad.snr.unwrap_or(0.0);

    println!(
        "0002_2.36.fits (GOOD): stars={}, snr={:.4}, fwhm={:?}, ecc={:?}",
        good_stars, good_snr, sq_good.fwhm, sq_good.eccentricity
    );
    println!(
        "0002_2.41.fits (BAD):  stars={}, snr={:.4}, fwhm={:?}, ecc={:?}",
        bad_stars, bad_snr, sq_bad.fwhm, sq_bad.eccentricity
    );

    assert!(
        good_stars > (bad_stars * 3) / 2,
        "Good frame 0002_2.36.fits ({} stars) must have significantly more stars than 0002_2.41.fits ({} stars)",
        good_stars,
        bad_stars
    );
    assert!(
        good_snr > bad_snr * 2.0,
        "Good frame 0002_2.36.fits (SNR {:.4}) must have significantly higher Star SNR than 0002_2.41.fits (SNR {:.4})",
        good_snr,
        bad_snr
    );
}

#[test]
fn test_snr_nebula_immunity_with_clouds() {
    // Simulate a 256x256 frame with a bright smooth Ha emission nebula gradient
    // and embedded stars, comparing a clear frame vs. a frame with thin cirrus clouds (Schleierwolken).
    let (w, h) = (256usize, 256usize);
    let mut clear_img = vec![0.0f32; w * h];
    let mut cloudy_img = vec![0.0f32; w * h];

    // Deterministic pseudo-random noise + smooth bright nebula structure
    for y in 0..h {
        for x in 0..w {
            // Smooth bright Ha nebula wave (varies from 0.05 to 0.25 across the frame)
            let neb = 0.05
                + 0.18 * ((x as f32 * 0.025).sin().powi(2)) * ((y as f32 * 0.025).cos().powi(2));

            let hash = ((x as u32).wrapping_mul(374761393) ^ (y as u32).wrapping_mul(668265263))
                .wrapping_mul(1274126177);
            let u = (hash & 0xFFFF) as f32 / 65535.0 - 0.5; // [-0.5, 0.5]

            // Clear sky has low read/photon noise; cloudy sky has higher scatter noise
            clear_img[y * w + x] = (neb + u * 0.004).clamp(0.0, 1.0);
            cloudy_img[y * w + x] = (neb + 0.04 + u * 0.0065).clamp(0.0, 1.0);
        }
    }

    let star_positions = [
        (45usize, 45usize),
        (110, 50),
        (190, 65),
        (60, 125),
        (140, 135),
        (205, 145),
        (55, 200),
        (135, 205),
        (195, 210),
    ];

    let sigma = 1.6f32;
    for &(cx, cy) in &star_positions {
        for dy in -6..=6 {
            for dx in -6..=6 {
                let px = (cx as i32 + dx) as usize;
                let py = (cy as i32 + dy) as usize;
                let r2 = (dx * dx + dy * dy) as f32;
                let profile = (-r2 / (2.0 * sigma * sigma)).exp();
                let idx = py * w + px;
                // Clear frame: full star signal (0.45 peak)
                clear_img[idx] = (clear_img[idx] + 0.45 * profile).min(0.98);
                // Cloudy frame (Schleierwolken): star signal attenuated by 45% (0.25 peak)
                cloudy_img[idx] = (cloudy_img[idx] + 0.25 * profile).min(0.98);
            }
        }
    }

    let sq_clear = analyze_star_quality(&clear_img, w as u32, h as u32);
    let sq_cloudy = analyze_star_quality(&cloudy_img, w as u32, h as u32);

    let snr_clear = sq_clear.snr.expect("Clear nebula frame should have SNR");
    let snr_cloudy = sq_cloudy.snr.expect("Cloudy nebula frame should have SNR");

    assert!(
        snr_clear > snr_cloudy * 1.6,
        "Clear Ha nebula frame SNR ({:.4}) must be significantly higher than cloudy Ha nebula frame SNR ({:.4})",
        snr_clear,
        snr_cloudy
    );
}
