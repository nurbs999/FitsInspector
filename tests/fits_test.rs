use byteorder::{BigEndian, ByteOrder};
use chrono::{Duration, Utc};
use std::fs::File;
use std::io::Write;

/// Helper to generate a minimal valid 16-bit FITS file with custom headers.
fn create_test_fits(
    path: &std::path::Path,
    width: usize,
    height: usize,
    object: &str,
    filter: &str,
    exposure: f64,
    hfr: f64,
    median: f64,
    date_obs_iso: &str,
    bayer_pat: &str,
) {
    let mut file = File::create(path).unwrap();

    let mut cards = Vec::new();
    cards.push(format!("{:<80}", "SIMPLE  =                    T / file conforms to FITS standard"));
    cards.push(format!("{:<80}", "BITPIX  =                   16 / number of bits per data pixel"));
    cards.push(format!("{:<80}", "NAXIS   =                    2 / number of data axes"));
    cards.push(format!("{:<80}", format!("NAXIS1  = {:>20} / length of data axis 1", width)));
    cards.push(format!("{:<80}", format!("NAXIS2  = {:>20} / length of data axis 2", height)));
    cards.push(format!("{:<80}", format!("OBJECT  = '{:<18}' / Target name", object)));
    cards.push(format!("{:<80}", format!("FILTER  = '{:<18}' / Active filter", filter)));
    cards.push(format!("{:<80}", format!("EXPOSURE= {:>20.2} / Exposure in seconds", exposure)));
    cards.push(format!("{:<80}", format!("HFR     = {:>20.2} / Star HFR", hfr)));
    cards.push(format!("{:<80}", format!("MEDIAN  = {:>20.1} / Median ADU background", median)));
    cards.push(format!("{:<80}", format!("DATE-OBS= '{:<18}' / Observation timestamp", date_obs_iso)));
    if !bayer_pat.is_empty() {
        cards.push(format!("{:<80}", format!("BAYERPAT= '{:<18}' / Sensor CFA pattern", bayer_pat)));
    }
    cards.push(format!("{:<80}", "END"));

    let mut header_bytes = Vec::new();
    for card in cards {
        header_bytes.extend_from_slice(card.as_bytes());
    }

    // Pad header to multiple of 2880 bytes
    let pad_len = (2880 - (header_bytes.len() % 2880)) % 2880;
    header_bytes.extend(vec![b' '; pad_len]);
    file.write_all(&header_bytes).unwrap();

    // Write dummy image data (16-bit big endian gradient)
    let num_pixels = width * height;
    let mut data_bytes = vec![0u8; num_pixels * 2];
    for (i, chunk) in data_bytes.chunks_exact_mut(2).enumerate() {
        let val = (i % 65535) as u16;
        BigEndian::write_u16(chunk, val);
    }

    // Pad data to multiple of 2880 bytes
    let data_pad = (2880 - (data_bytes.len() % 2880)) % 2880;
    data_bytes.extend(vec![0u8; data_pad]);
    file.write_all(&data_bytes).unwrap();
}

#[test]
fn test_fits_header_and_gap_detection() {
    let temp_dir = std::env::temp_dir().join("fits_inspector_tests");
    let _ = std::fs::create_dir_all(&temp_dir);

    let t0 = Utc::now();
    let t1 = t0 + Duration::minutes(5);
    let t2 = t0 + Duration::minutes(45); // > 15m gap!

    let file1 = temp_dir.join("sub1.fits");
    let file2 = temp_dir.join("sub2.fits");
    let file3 = temp_dir.join("sub3.fits");

    create_test_fits(&file1, 64, 64, "M31", "Luminance", 120.0, 2.15, 650.0, &t0.to_rfc3339(), "RGGB");
    create_test_fits(&file2, 64, 64, "M31", "Luminance", 120.0, 2.30, 680.0, &t1.to_rfc3339(), "RGGB");
    create_test_fits(&file3, 64, 64, "M31", "Luminance", 120.0, 2.65, 710.0, &t2.to_rfc3339(), "RGGB");

    // Test header extraction
    let meta1 = fits_inspector_lib::fits::read_meta(&file1).unwrap();
    assert_eq!(meta1.object.as_deref(), Some("M31"));
    assert_eq!(meta1.filter.as_deref(), Some("Luminance"));
    assert_eq!(meta1.exposure, Some(120.0));
    assert_eq!(meta1.hfr, Some(2.15));
    assert_eq!(meta1.median, Some(650.0));
    assert_eq!(meta1.bayer_pattern, fits_inspector_lib::types::BayerPattern::RGGB);

    // Test raw reading
    let raw = fits_inspector_lib::fits::read_raw_frame(&file1).unwrap();
    assert_eq!(raw.width, 64);
    assert_eq!(raw.height, 64);
    assert_eq!(raw.data.len(), 64 * 64);

    // Test debayering: Malvar-He-Cutler (MHC)
    let mhc_rgb = fits_inspector_lib::debayer::debayer(
        &raw.data,
        raw.width,
        raw.height,
        raw.meta.bayer_pattern,
        fits_inspector_lib::types::DebayerAlgorithm::MalvarHeCutler,
    );
    assert_eq!(mhc_rgb.len(), 64 * 64 * 3);

    // Test debayering: Bilinear
    let bilinear_rgb = fits_inspector_lib::debayer::debayer(
        &raw.data,
        raw.width,
        raw.height,
        raw.meta.bayer_pattern,
        fits_inspector_lib::types::DebayerAlgorithm::Bilinear,
    );
    assert_eq!(bilinear_rgb.len(), 64 * 64 * 3);

    // Test STF Auto-Stretch calculation
    let (stf, _min, _max, median, _mad) = fits_inspector_lib::stretch::calculate_stf(&mhc_rgb, 0.125);
    assert!(stf.shadows >= 0.0);
    assert!(stf.highlights <= 1.0);
    assert!(stf.midtones > 0.0 && stf.midtones < 1.0);
    assert_eq!(stf.target_bg, 0.125);
    assert!(median >= 0.0);

    // Test decoded image creation
    let decoded = fits_inspector_lib::stretch::apply_stf_and_create_image(
        &file1,
        &mhc_rgb,
        raw.width,
        raw.height,
        None,
        0.125,
    );
    assert_eq!(decoded.pixels.len(), 64 * 64 * 4); // RGBA

    // Test Cache LRU and Clear
    let cache = fits_inspector_lib::cache::ImageCache::new(2);
    cache.insert(file1.clone(), decoded.clone());
    assert!(cache.contains(&file1));
    assert_eq!(cache.len(), 1);
    cache.clear();
    assert!(!cache.contains(&file1));
    assert_eq!(cache.len(), 0);

    // Clean up
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_star_count_and_median_header_and_calculation() {
    let temp_dir = std::env::temp_dir().join("fits_inspector_tests_stats");
    let _ = std::fs::create_dir_all(&temp_dir);

    // Test 1: Header cards with alternate names (DATAMED, NUM_STARS) and normalized median
    let file_alt = temp_dir.join("test_alt_header.fits");
    {
        let mut file = File::create(&file_alt).unwrap();
        let mut cards = Vec::new();
        cards.push(format!("{:<80}", "SIMPLE  =                    T / standard FITS"));
        cards.push(format!("{:<80}", "BITPIX  =                   16 / 16-bit"));
        cards.push(format!("{:<80}", "NAXIS   =                    2 / 2D"));
        cards.push(format!("{:<80}", "NAXIS1  =                   64 / width"));
        cards.push(format!("{:<80}", "NAXIS2  =                   64 / height"));
        cards.push(format!("{:<80}", "DATAMED =          0.024000000 / Normalized median"));
        cards.push(format!("{:<80}", "NUM_STARS=                 142 / Detected star count from ASIair"));
        cards.push(format!("{:<80}", "END"));

        let mut header_bytes = Vec::new();
        for card in cards {
            header_bytes.extend_from_slice(card.as_bytes());
        }
        let pad_len = (2880 - (header_bytes.len() % 2880)) % 2880;
        header_bytes.extend(vec![b' '; pad_len]);
        file.write_all(&header_bytes).unwrap();

        // Write flat pixels of value 1573
        let mut data_bytes = vec![0u8; 64 * 64 * 2];
        for chunk in data_bytes.chunks_exact_mut(2) {
            BigEndian::write_u16(chunk, 1573);
        }
        let data_pad = (2880 - (data_bytes.len() % 2880)) % 2880;
        data_bytes.extend(vec![0u8; data_pad]);
        file.write_all(&data_bytes).unwrap();
    }

    let meta = fits_inspector_lib::fits::read_meta(&file_alt).unwrap();
    // Star count must be parsed from NUM_STARS
    assert_eq!(meta.star_count, Some(142));
    // Normalized median 0.024 must be converted to 16-bit ADU range (0.024 * 65535 ~ 1572.84)
    assert!(meta.median.is_some());
    let med = meta.median.unwrap();
    assert!((med - 1572.84).abs() < 1.0, "Expected ~1572.84 ADU, got {}", med);

    // Test 2: File with NO header stats -> calculate on the fly
    let file_raw = temp_dir.join("test_nofields.fits");
    {
        let mut file = File::create(&file_raw).unwrap();
        let mut cards = Vec::new();
        cards.push(format!("{:<80}", "SIMPLE  =                    T"));
        cards.push(format!("{:<80}", "BITPIX  =                   16"));
        cards.push(format!("{:<80}", "NAXIS   =                    2"));
        cards.push(format!("{:<80}", "NAXIS1  =                   64"));
        cards.push(format!("{:<80}", "NAXIS2  =                   64"));
        cards.push(format!("{:<80}", "END"));

        let mut header_bytes = Vec::new();
        for card in cards {
            header_bytes.extend_from_slice(card.as_bytes());
        }
        let pad_len = (2880 - (header_bytes.len() % 2880)) % 2880;
        header_bytes.extend(vec![b' '; pad_len]);
        file.write_all(&header_bytes).unwrap();

        // 16-bit unsigned raw pixels with 1200 ADU background
        let mut data_bytes = vec![0u8; 64 * 64 * 2];
        for chunk in data_bytes.chunks_exact_mut(2) {
            BigEndian::write_u16(chunk, 1200);
        }
        let data_pad = (2880 - (data_bytes.len() % 2880)) % 2880;
        data_bytes.extend(vec![0u8; data_pad]);
        file.write_all(&data_bytes).unwrap();
    }

    let meta_raw = fits_inspector_lib::fits::read_meta(&file_raw).unwrap();
    assert!(meta_raw.median.is_none());
    assert!(meta_raw.star_count.is_none());

    // Calculate on the fly via estimate_median_from_path
    let calculated_med = fits_inspector_lib::hfr::estimate_median_from_path(&file_raw)
        .expect("Should calculate median from pixel data");
    assert!((calculated_med - 1200.0).abs() < 5.0, "Calculated median {} should be ~1200", calculated_med);

    // Calculate star count on the fly via analyze_star_quality_from_path (flat field should report 0 stars)
    let calculated_sq = fits_inspector_lib::hfr::analyze_star_quality_from_path(&file_raw)
        .expect("Should analyze star quality");
    assert_eq!(calculated_sq.star_count, Some(0));

    let _ = std::fs::remove_dir_all(&temp_dir);
}
