/// Pure-Rust high-performance FITS reader with memory mapping and zero C-dependencies.
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use memmap2::Mmap;

use crate::types::{BayerPattern, FileType, FrameMeta, RawFrameData};

const FITS_BLOCK_SIZE: usize = 2880;
const FITS_CARD_SIZE: usize = 80;

/// Parse floating-point numbers from FITS header cards, handling standard Fortran 'D'/'d' exponents and quotes.
pub fn parse_f64_str(s: &str) -> Option<f64> {
    let clean = s.trim().trim_matches('\'').trim();
    clean.replace('D', "E").replace('d', "e").parse::<f64>().ok()
}

/// Fast header-only parser: reads only the 2880-byte header blocks.
pub fn read_meta(path: &Path) -> Result<FrameMeta> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("xisf") {
            return crate::xisf::read_meta(path);
        }
    }

    let mut file = File::open(path)
        .with_context(|| format!("Cannot open FITS file: {}", path.display()))?;

    // Read only the header blocks with plain reads. mmap would make the kernel read ahead
    // megabytes of pixel data, which is ~10× slower on network shares (SMB/CIFS).
    let mut header = Vec::with_capacity(FITS_BLOCK_SIZE * 4);
    let mut block = [0u8; FITS_BLOCK_SIZE];
    loop {
        let n = read_full(&mut file, &mut block)?;
        if header.is_empty() && n >= 8 && &block[..8] == b"XISF0100" {
            return crate::xisf::read_meta(path);
        }
        if n < FITS_BLOCK_SIZE {
            break;
        }
        header.extend_from_slice(&block);
        if block.chunks_exact(FITS_CARD_SIZE).any(|c| c.starts_with(b"END ")) {
            break;
        }
    }

    let (cards, _header_bytes) = parse_header_cards_slice(&header)?;

    let get_str = |key: &str| -> Option<String> {
        cards.get(key).cloned()
    };

    let get_f64 = |keys: &[&str]| -> Option<f64> {
        for k in keys {
            if let Some(val) = cards.get(*k) {
                if let Some(num) = parse_f64_str(val) {
                    return Some(num);
                }
            }
        }
        None
    };

    let bitpix = get_f64(&["BITPIX"]).unwrap_or(16.0) as i32;
    let naxis1 = get_f64(&["NAXIS1"]).unwrap_or(0.0) as u32;
    let naxis2 = get_f64(&["NAXIS2"]).unwrap_or(0.0) as u32;
    let naxis3 = get_f64(&["NAXIS3"]).unwrap_or(1.0) as u32;

    let exposure = get_f64(&["EXPOSURE", "EXPTIME"]);
    let filter = get_str("FILTER").or_else(|| get_str("FILTER1"));
    let hfr = get_f64(&["HFR", "STAR-HFR", "STAR_HFR", "HALF-FLUX-RADIUS", "HALFFLUXRADIUS"]);
    let fwhm = get_f64(&["FWHM", "STARFWHM", "STAR_FWHM", "FWHM_MEAN", "FWHM-MEAN"]).or_else(|| hfr.map(|h| h * 2.0));
    let mut median = get_f64(&[
        "MEDIAN", "DATAMED", "MEDIANA", "MEDBKGD", "BG_MED", "BKG_MED",
        "BKGMED", "BGMED", "SKY_MED", "SKYMED", "SKY_LEVEL", "SKYLEVEL",
        "DATAMEAN", "MEAN", "BG_MEAN", "BKG_MEAN", "AVG_ADU",
    ]);
    // If median was stored as normalized float (0.0..1.0), scale to 16-bit ADU range
    if let Some(m) = median {
        if m > 0.0 && m <= 1.0 {
            median = Some(m * 65535.0);
        }
    }
    let star_count = get_f64(&[
        "STARCNT", "STAR-CNT", "STAR_CNT", "NUMSTARS", "NUM_STARS",
        "N_STARS", "STARCOUNT", "STAR-COUNT", "NSTARS", "STARS",
        "NSTAR", "STAR_NUM", "STARS_N",
    ]).map(|v| v.round().max(0.0) as u32);
    let eccentricity = get_f64(&["ECCENT", "ECCENTR", "ROUNDNES", "ASPECT"]).map(|v| {
        if v <= 1.0 && v > 0.0 && cards.contains_key("ROUNDNES") {
            (1.0 - v * v).max(0.0).sqrt()
        } else {
            v.clamp(0.0, 1.0)
        }
    });
    let star_trails = eccentricity.map(|e| e > 0.70).unwrap_or(false);
    let object = get_str("OBJECT");
    let instrument = get_str("INSTRUME").or_else(|| get_str("INSTRUMENT"));

    let bayer_pattern = cards
        .get("BAYERPAT")
        .or_else(|| cards.get("COLORTYP"))
        .map(|s| BayerPattern::from_str(s))
        .unwrap_or(BayerPattern::None);

    let date_obs = cards
        .get("DATE-OBS")
        .or_else(|| cards.get("DATE_OBS"))
        .and_then(|s| parse_date_obs(s));

    let is_color = bayer_pattern.is_bayer() || naxis3 >= 3;

    Ok(FrameMeta {
        path: path.to_path_buf(),
        object,
        filter,
        exposure,
        hfr,
        median,
        sky_background: None,
        snr: None,
        star_count,
        fwhm,
        eccentricity,
        star_trails,
        date_obs,
        width: naxis1,
        height: naxis2,
        bayer_pattern,
        instrument,
        file_type: FileType::Fits,
        bitpix,
        is_color,
    })
}

/// Parse 80-byte FITS card records until the END card.
/// Read until `buf` is full or EOF; returns the number of bytes read.
fn read_full(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    use std::io::Read;
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

pub fn parse_header_cards_slice(bytes: &[u8]) -> Result<(HashMap<String, String>, usize)> {
    let mut map = HashMap::new();
    let mut offset = 0;

    while offset + FITS_BLOCK_SIZE <= bytes.len() {
        let block = &bytes[offset..offset + FITS_BLOCK_SIZE];
        let mut hit_end = false;

        for chunk in block.chunks_exact(FITS_CARD_SIZE) {
            let key = std::str::from_utf8(&chunk[..8]).unwrap_or("").trim();
            if key == "END" {
                hit_end = true;
                break;
            }
            let card_str = String::from_utf8_lossy(chunk);
            if let Some(eq_pos) = card_str.find('=') {
                let card_key = card_str[..eq_pos].trim().to_uppercase();
                let rest = &card_str[eq_pos + 1..];
                // Strip comment following '/'
                let val_part = match rest.find('/') {
                    Some(slash_pos) => &rest[..slash_pos],
                    None => rest,
                };
                let val = val_part.trim().trim_matches('\'').trim().to_string();
                if !card_key.is_empty() {
                    map.insert(card_key, val);
                }
            }
        }

        offset += FITS_BLOCK_SIZE;
        if hit_end {
            break;
        }
    }

    Ok((map, offset))
}

/// Read pixel data memory-mapped into normalized raw buffer.
pub fn read_raw_frame(path: &Path) -> Result<RawFrameData> {
    let file = File::open(path)
        .with_context(|| format!("Cannot open file: {}", path.display()))?;
    let mmap = unsafe { Mmap::map(&file)? };

    if mmap.len() >= 8 && &mmap[..8] == b"XISF0100" {
        return crate::xisf::read_raw_frame_mmap(path, &mmap);
    }
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("xisf") {
            return crate::xisf::read_raw_frame_mmap(path, &mmap);
        }
    }

    let (cards, data_offset) = parse_header_cards_slice(&mmap)?;

    let bitpix = cards
        .get("BITPIX")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(16);

    let naxis = cards
        .get("NAXIS")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(2);

    let width = cards
        .get("NAXIS1")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);

    let height = cards
        .get("NAXIS2")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);

    let planes = if naxis >= 3 {
        cards
            .get("NAXIS3")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(1)
    } else {
        1u8
    };

    let bscale = cards
        .get("BSCALE")
        .and_then(|v| parse_f64_str(v))
        .unwrap_or(1.0);

    let bzero_opt = cards
        .get("BZERO")
        .and_then(|v| parse_f64_str(v));

    let bzero = bzero_opt.unwrap_or(0.0);

    if width == 0 || height == 0 {
        bail!("Invalid image dimensions: {}x{}", width, height);
    }

    let num_pixels = (width as usize) * (height as usize) * (planes as usize);
    let raw_bytes = &mmap[data_offset..];

    let mut data = vec![0.0f32; num_pixels];

    match bitpix {
        8 => {
            if raw_bytes.len() < num_pixels {
                bail!("Incomplete 8-bit image data");
            }
            let bscale_f = bscale as f32;
            let bzero_f = bzero as f32;
            let inv_255 = 1.0f32 / 255.0f32;
            for (out, &b) in data.iter_mut().zip(&raw_bytes[..num_pixels]) {
                let v = (b as f32) * bscale_f + bzero_f;
                *out = (v * inv_255).clamp(0.0, 1.0);
            }
        }
        16 => {
            let req_bytes = num_pixels * 2;
            if raw_bytes.len() < req_bytes {
                bail!("Incomplete 16-bit image data");
            }
            let bscale_f = bscale as f32;
            let inv_65535 = 1.0f32 / 65535.0f32;
            if let Some(bz) = bzero_opt {
                let bzero_f = bz as f32;
                for (out, chunk) in data.iter_mut().zip(raw_bytes[..req_bytes].chunks_exact(2)) {
                    let raw = i16::from_be_bytes([chunk[0], chunk[1]]);
                    let v = raw as f32 * bscale_f + bzero_f;
                    *out = (v * inv_65535).clamp(0.0, 1.0);
                }
            } else {
                // If BZERO is omitted, amateur astro cameras write raw unsigned u16
                for (out, chunk) in data.iter_mut().zip(raw_bytes[..req_bytes].chunks_exact(2)) {
                    let raw = u16::from_be_bytes([chunk[0], chunk[1]]);
                    let v = raw as f32 * bscale_f;
                    *out = (v * inv_65535).clamp(0.0, 1.0);
                }
            }
        }
        32 => {
            let req_bytes = num_pixels * 4;
            if raw_bytes.len() < req_bytes {
                bail!("Incomplete 32-bit image data");
            }
            let bscale_f = bscale as f64;
            let bzero_f = bzero;
            let inv_max = 1.0f64 / 4294967295.0f64;
            for (out, chunk) in data.iter_mut().zip(raw_bytes[..req_bytes].chunks_exact(4)) {
                let raw = i32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let v = (raw as f64) * bscale_f + bzero_f;
                *out = ((v * inv_max).clamp(0.0, 1.0)) as f32;
            }
        }
        -32 => {
            let req_bytes = num_pixels * 4;
            if raw_bytes.len() < req_bytes {
                bail!("Incomplete Float32 image data");
            }
            let mut is_adu = false;
            for chunk in raw_bytes[..req_bytes].chunks_exact(4).take(2000) {
                let raw = f32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if raw > 1.5 {
                    is_adu = true;
                    break;
                }
            }
            let scale = if is_adu { 1.0f32 / 65535.0f32 } else { 1.0f32 };
            for (out, chunk) in data.iter_mut().zip(raw_bytes[..req_bytes].chunks_exact(4)) {
                let raw = f32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                *out = (raw * scale).clamp(0.0, 1.0);
            }
        }
        -64 => {
            let req_bytes = num_pixels * 8;
            if raw_bytes.len() < req_bytes {
                bail!("Incomplete Float64 image data");
            }
            let mut is_adu = false;
            for chunk in raw_bytes[..req_bytes].chunks_exact(8).take(2000) {
                let raw = f64::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7]]);
                if raw > 1.5 {
                    is_adu = true;
                    break;
                }
            }
            let scale = if is_adu { 1.0f64 / 65535.0f64 } else { 1.0f64 };
            for (out, chunk) in data.iter_mut().zip(raw_bytes[..req_bytes].chunks_exact(8)) {
                let raw = f64::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7]]);
                *out = ((raw * scale) as f32).clamp(0.0, 1.0);
            }
        }
        other => bail!("Unsupported BITPIX format: {}", other),
    }

    let meta = read_meta(path)?;

    Ok(RawFrameData {
        path: path.to_path_buf(),
        meta,
        data,
        width,
        height,
        channels: planes,
    })
}

fn parse_date_obs(s: &str) -> Option<DateTime<Utc>> {
    let clean = s.trim().trim_matches('\'').trim();
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(clean, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(DateTime::from_naive_utc_and_offset(dt, Utc));
    }
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(clean, "%Y-%m-%dT%H:%M:%S") {
        return Some(DateTime::from_naive_utc_and_offset(dt, Utc));
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(clean, "%Y-%m-%d") {
        let dt = d.and_hms_opt(0, 0, 0)?;
        return Some(DateTime::from_naive_utc_and_offset(dt, Utc));
    }
    None
}
