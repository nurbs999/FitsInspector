/// Validates the pixel-based HFR estimator used as a fallback when a FITS
/// header carries no HFR / STAR-HFR / FWHM card.
use fits_inspector_lib::hfr::estimate_hfr;

/// Render a synthetic star field of Gaussian PSFs with a given sigma onto a
/// flat background, so we can check that the measured HFR tracks the PSF size.
fn synth_star_field(width: usize, height: usize, sigma: f32) -> Vec<f32> {
    let background = 0.02f32;
    let mut img = vec![background; width * height];

    // Place a grid of stars away from the borders.
    let positions = [
        (40usize, 40usize),
        (120, 60),
        (200, 100),
        (80, 160),
        (170, 190),
    ];

    for &(cx, cy) in &positions {
        let radius = (sigma * 4.0).ceil() as i32;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let px = cx as i32 + dx;
                let py = cy as i32 + dy;
                if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
                    continue;
                }
                let r2 = (dx * dx + dy * dy) as f32;
                let amp = 0.9 * (-r2 / (2.0 * sigma * sigma)).exp();
                let idx = py as usize * width + px as usize;
                img[idx] = (img[idx] + amp).min(1.0);
            }
        }
    }

    img
}

#[test]
fn hfr_is_detected_on_synthetic_star_field() {
    let (w, h) = (256usize, 256usize);
    let img = synth_star_field(w, h, 1.5);

    let hfr = estimate_hfr(&img, w as u32, h as u32)
        .expect("HFR should be measurable on a synthetic star field");

    // A Gaussian PSF with sigma=1.5 should land in a plausible pixel range.
    assert!(
        hfr > 0.5 && hfr < 6.0,
        "HFR {} outside plausible range for sigma=1.5",
        hfr
    );
}

#[test]
fn hfr_grows_with_larger_psf() {
    let (w, h) = (256usize, 256usize);

    let tight = estimate_hfr(&synth_star_field(w, h, 1.2), w as u32, h as u32)
        .expect("tight star field should yield an HFR");
    let bloated = estimate_hfr(&synth_star_field(w, h, 3.0), w as u32, h as u32)
        .expect("bloated star field should yield an HFR");

    // Defocused / poor-seeing frames must report a larger HFR than sharp ones,
    // which is the entire point of plotting HFR over a session.
    assert!(
        bloated > tight,
        "expected bloated HFR ({}) > tight HFR ({})",
        bloated,
        tight
    );
}

#[test]
fn hfr_returns_none_on_empty_or_flat_image() {
    // Too small to analyze.
    assert!(estimate_hfr(&vec![0.1f32; 8 * 8], 8, 8).is_none());

    // Perfectly flat frame (no stars at all) must not invent a value.
    let flat = vec![0.05f32; 128 * 128];
    assert!(estimate_hfr(&flat, 128, 128).is_none());
}

#[test]
fn sky_background_ignores_stars_and_nebula() {
    use fits_inspector_lib::hfr::sky_background_from_samples;
    let (w, h) = (400usize, 300usize);
    let sky = 1000.0;
    let mut samples = Vec::new();
    for y in 0..h {
        for x in 0..w {
            // Deterministic pseudo-noise ±5 ADU
            let mut v = sky + ((x * 7 + y * 13) % 11) as f64 - 5.0;
            // Large bright nebula covering the central ~third of the frame
            let (dx, dy) = (x as f64 - 200.0, y as f64 - 150.0);
            if dx * dx + dy * dy < 100.0 * 100.0 {
                v += 2000.0;
            }
            // Stars: every 97th pixel is saturated
            if (x * 31 + y * 17) % 97 == 0 {
                v = 65535.0;
            }
            samples.push((y * w + x, v));
        }
    }
    let bg = sky_background_from_samples(&samples, w, h).expect("sky background");
    assert!((bg - sky).abs() < 10.0, "sky background {} should be ~{}", bg, sky);

    // A brighter sky (twilight / clouds) must raise the value.
    let brighter: Vec<_> = samples.iter().map(|&(i, v)| (i, v + 500.0)).collect();
    let bg2 = sky_background_from_samples(&brighter, w, h).unwrap();
    assert!((bg2 - bg - 500.0).abs() < 10.0, "expected +500 ADU, got {} -> {}", bg, bg2);
}

#[test]
fn stats_cache_roundtrip_survives_bad_rename() {
    use fits_inspector_lib::stats_cache::StatsCache;
    let tmp = std::env::temp_dir().join(format!("fi_cache_test_{}", std::process::id()));
    let (data_dir, cache_dir) = (tmp.join("lights"), tmp.join("cache"));
    std::fs::create_dir_all(&data_dir).unwrap();
    let frame = data_dir.join("L_0001.fits");
    std::fs::write(&frame, b"dummy").unwrap();

    let meta = fits_inspector_lib::types::FrameMeta {
        path: frame.clone(), object: None, filter: None, exposure: None, hfr: None,
        median: Some(1234.0), sky_background: Some(1100.0), snr: None, star_count: None,
        fwhm: None, eccentricity: None, eccentricity_contours: [None; 2], star_trails: false, date_obs: None, width: 0, height: 0,
        bayer_pattern: Default::default(), instrument: None,
        file_type: fits_inspector_lib::types::FileType::Fits, bitpix: 16, is_color: false,
    };
    let cache = StatsCache::with_root(Some(cache_dir.clone()));
    assert!(cache.get(&frame).is_none());
    cache.put(&frame, &meta);
    cache.flush();

    // Fresh instance reads from disk; BAD_ rename keeps the entry.
    let bad = data_dir.join("BAD_L_0001.fits");
    std::fs::rename(&frame, &bad).unwrap();
    let cache2 = StatsCache::with_root(Some(cache_dir.clone()));
    let hit = cache2.get(&bad).expect("cache hit after BAD_ rename");
    assert_eq!(hit.sky_background, Some(1100.0));
    assert_eq!(hit.path, bad, "returned meta must point at the renamed file");

    // Modified file content invalidates the entry.
    std::fs::write(&bad, b"changed content").unwrap();
    let cache3 = StatsCache::with_root(Some(cache_dir));
    assert!(cache3.get(&bad).is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn bayer_mosaic_without_stars_has_no_stars() {
    // Raw RGGB sky: green pixels ~2× brighter than red/blue, plus noise, but no stars.
    // Analysed directly, the CFA pattern itself used to be detected as ~84 000 "stars".
    let (w, h) = (512usize, 512usize);
    let mut seed = 12345u32;
    let plane: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let level = match (x % 2, y % 2) { (0, 0) => 0.004, (1, 1) => 0.003, _ => 0.008 };
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            level + ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.0004
        })
        .collect();
    let sq = fits_inspector_lib::hfr::analyze_plane(&plane, w, h, w, h, true);
    assert!(sq.star_count.unwrap_or(0) < 5, "CFA pattern detected as stars: {:?}", sq.star_count);
}
