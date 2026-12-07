/// High-performance XISF (Extensible Image Serialization Format) reader.
/// Supports uncompressed, zlib, lz4, and byte-shuffled (+sh) data blocks
/// across UInt8, UInt16, UInt32, Float32, and Float64 sample formats.
use std::fs::File;
use std::io::Read;
use std::path::Path;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use flate2::read::ZlibDecoder;
use memmap2::Mmap;
use quick_xml::events::Event;
use quick_xml::Reader;

use crate::types::{BayerPattern, FileType, FrameMeta, RawFrameData};

// ─── Header & Metadata ────────────────────────────────────────────────────────

pub fn read_meta(path: &Path) -> Result<FrameMeta> {
    let mut file = File::open(path)
        .with_context(|| format!("Cannot open XISF file: {}", path.display()))?;

    let mut header_buf = [0u8; 16];
    file.read_exact(&mut header_buf)
        .with_context(|| format!("Truncated XISF header: {}", path.display()))?;

    if &header_buf[..8] != b"XISF0100" {
        bail!("Not a valid XISF file: {}", path.display());
    }

    let header_len = u32::from_le_bytes([header_buf[8], header_buf[9], header_buf[10], header_buf[11]]) as usize;
    if header_len > 100 * 1024 * 1024 {
        bail!("XISF header unreasonably large ({} bytes)", header_len);
    }

    let mut xml_bytes = vec![0u8; header_len];
    file.read_exact(&mut xml_bytes)
        .with_context(|| format!("Failed to read XISF XML header ({} bytes)", header_len))?;

    parse_xisf_meta(&xml_bytes, path)
}

fn parse_xisf_meta(xml: &[u8], path: &Path) -> Result<FrameMeta> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut object: Option<String> = None;
    let mut filter: Option<String> = None;
    let mut exposure: Option<f64> = None;
    let mut hfr: Option<f64> = None;
    let mut median: Option<f64> = None;
    let mut date_obs: Option<DateTime<Utc>> = None;
    let mut instrument: Option<String> = None;
    let mut bayer_pattern = BayerPattern::None;
    let mut width: u32 = 0;
    let mut height: u32 = 0;
    let mut channels: u8 = 1;
    let mut bitpix: i32 = 16;

    let mut current_property_id: Option<String> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e)) => {
                let local_name = e.local_name();
                match local_name.as_ref() {
                    b"Image" => {
                        for attr in e.attributes().flatten() {
                            match attr.key.as_ref() {
                                b"geometry" => {
                                    let val = String::from_utf8_lossy(&attr.value);
                                    let parts: Vec<&str> = val.split(':').collect();
                                    if parts.len() >= 2 {
                                        width = parts[0].parse().unwrap_or(0);
                                        height = parts[1].parse().unwrap_or(0);
                                    }
                                    if parts.len() >= 3 {
                                        channels = parts[2].parse().unwrap_or(1);
                                    }
                                }
                                b"sampleFormat" => {
                                    let val = String::from_utf8_lossy(&attr.value);
                                    bitpix = match val.as_ref() {
                                        "UInt8" => 8,
                                        "UInt16" => 16,
                                        "UInt32" => 32,
                                        "Float32" => -32,
                                        "Float64" => -64,
                                        _ => 16,
                                    };
                                }
                                _ => {}
                            }
                        }
                    }
                    b"FITSKeyword" => {
                        let mut name = String::new();
                        let mut value = String::new();
                        for attr in e.attributes().flatten() {
                            match attr.key.as_ref() {
                                b"name" => name = String::from_utf8_lossy(&attr.value).to_string(),
                                b"value" => value = String::from_utf8_lossy(&attr.value).to_string(),
                                _ => {}
                            }
                        }
                        let v = value.trim().trim_matches('\'').trim();
                        match name.to_uppercase().as_str() {
                            "OBJECT" => if object.is_none() { object = Some(v.to_string()); },
                            "FILTER" => if filter.is_none() { filter = Some(v.to_string()); },
                            "EXPOSURE" | "EXPTIME" => if exposure.is_none() { exposure = v.parse().ok(); },
                            "HFR" | "STAR-HFR" => if hfr.is_none() { hfr = v.parse().ok(); },
                            "MEDIAN" | "MEDIANA" => if median.is_none() { median = v.parse().ok(); },
                            "DATE-OBS" | "DATE_OBS" => if date_obs.is_none() { date_obs = parse_date_obs(v); },
                            "INSTRUME" | "INSTRUMENT" => if instrument.is_none() { instrument = Some(v.to_string()); },
                            "BAYERPAT" | "COLORTYP" => {
                                if bayer_pattern == BayerPattern::None {
                                    bayer_pattern = BayerPattern::from_str(v);
                                }
                            }
                            _ => {}
                        }
                    }
                    b"Property" => {
                        let mut prop_id = String::new();
                        let mut prop_val = None;
                        for attr in e.attributes().flatten() {
                            match attr.key.as_ref() {
                                b"id" => prop_id = String::from_utf8_lossy(&attr.value).to_string(),
                                b"value" => prop_val = Some(String::from_utf8_lossy(&attr.value).to_string()),
                                _ => {}
                            }
                        }
                        if let Some(val) = prop_val {
                            apply_property(&prop_id, &val, &mut object, &mut filter, &mut exposure, &mut date_obs, &mut instrument, &mut bayer_pattern);
                        } else {
                            current_property_id = Some(prop_id);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(ref e)) => {
                if let Some(prop_id) = current_property_id.take() {
                    let text = String::from_utf8_lossy(e.as_ref()).to_string();
                    apply_property(&prop_id, &text, &mut object, &mut filter, &mut exposure, &mut date_obs, &mut instrument, &mut bayer_pattern);
                }
            }
            Ok(Event::End(ref e)) => {
                if e.local_name().as_ref() == b"Property" {
                    current_property_id = None;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    let is_color = bayer_pattern.is_bayer() || channels >= 3;

    Ok(FrameMeta {
        path: path.to_path_buf(),
        object,
        filter,
        exposure,
        hfr,
        median,
        sky_background: None,
        snr: None,
        star_count: None,
        fwhm: None,
        eccentricity: None,
        eccentricity_contours: [None; 2],
        star_trails: false,
        date_obs,
        width,
        height,
        bayer_pattern,
        instrument,
        file_type: FileType::Xisf,
        bitpix,
        is_color,
    })
}

fn apply_property(
    id: &str,
    val: &str,
    object: &mut Option<String>,
    filter: &mut Option<String>,
    exposure: &mut Option<f64>,
    date_obs: &mut Option<DateTime<Utc>>,
    instrument: &mut Option<String>,
    bayer_pattern: &mut BayerPattern,
) {
    let clean = val.trim().trim_matches('\'').trim();
    match id {
        "Target:Name" => if object.is_none() { *object = Some(clean.to_string()); },
        "Instrument:Filter:Name" => if filter.is_none() { *filter = Some(clean.to_string()); },
        "Instrument:Camera:ExposureTime" => if exposure.is_none() { *exposure = clean.parse().ok(); },
        "Observation:Time:Start" => if date_obs.is_none() { *date_obs = parse_date_obs(clean); },
        "Instrument:Telescope:Name" | "Instrument:Camera:Name" => if instrument.is_none() { *instrument = Some(clean.to_string()); },
        "Instrument:Sensor:BayerPattern" => {
            if *bayer_pattern == BayerPattern::None {
                *bayer_pattern = BayerPattern::from_str(clean);
            }
        }
        _ => {}
    }
}

// ─── Image Decoding ───────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct ImageBlockInfo {
    width: u32,
    height: u32,
    channels: u8,
    sample_format: String,
    data_offset: usize,
    data_size: usize,
    compression: Option<String>,
}

#[allow(dead_code)]
pub fn read_raw_frame(path: &Path) -> Result<RawFrameData> {
    let file = File::open(path)
        .with_context(|| format!("Cannot open XISF file: {}", path.display()))?;
    let mmap = unsafe { Mmap::map(&file)? };
    read_raw_frame_mmap(path, &mmap)
}

pub fn read_raw_frame_mmap(path: &Path, mmap: &[u8]) -> Result<RawFrameData> {
    if mmap.len() < 16 || &mmap[..8] != b"XISF0100" {
        bail!("Not a valid XISF file: {}", path.display());
    }

    let header_len = u32::from_le_bytes([mmap[8], mmap[9], mmap[10], mmap[11]]) as usize;
    let xml_start = 16usize;
    let xml_end = xml_start + header_len;
    if xml_end > mmap.len() {
        bail!("XISF header truncated");
    }

    let xml_bytes = &mmap[xml_start..xml_end];
    let meta = parse_xisf_meta(xml_bytes, path)?;
    let block = parse_image_block_info(xml_bytes)?;

    let bytes_per_sample = match block.sample_format.as_str() {
        "UInt8" => 1,
        "UInt16" => 2,
        "UInt32" | "Float32" => 4,
        "Float64" => 8,
        other => bail!("Unsupported XISF sample format: {}", other),
    };

    let total_pixels = (block.width as usize) * (block.height as usize) * (block.channels as usize);
    let uncompressed_len = total_pixels * bytes_per_sample;

    let payload_start = block.data_offset;
    let payload_end = if block.data_size > 0 {
        payload_start + block.data_size
    } else {
        payload_start + uncompressed_len
    };

    if payload_end > mmap.len() {
        bail!(
            "XISF pixel payload out of bounds: requires byte offset {}..{}, file is {} bytes",
            payload_start,
            payload_end,
            mmap.len()
        );
    }

    let raw_payload = &mmap[payload_start..payload_end];

    // Decompress & unshuffle bytes if compression was specified
    let pixel_bytes = if let Some(comp) = &block.compression {
        decompress_and_unshuffle(raw_payload, comp, bytes_per_sample, uncompressed_len)?
    } else {
        raw_payload.to_vec()
    };

    if pixel_bytes.len() < uncompressed_len {
        bail!(
            "Decoded XISF stream incomplete: expected {} bytes, got {}",
            uncompressed_len,
            pixel_bytes.len()
        );
    }

    // Convert pixel bytes to normalized [0.0, 1.0] f32
    let mut data = vec![0.0f32; total_pixels];
    match block.sample_format.as_str() {
        "UInt16" => {
            for (out, chunk) in data.iter_mut().zip(pixel_bytes[..uncompressed_len].chunks_exact(2)) {
                let v = u16::from_le_bytes([chunk[0], chunk[1]]);
                *out = (v as f32) / 65535.0;
            }
        }
        "Float32" => {
            let mut is_adu = false;
            for chunk in pixel_bytes[..uncompressed_len].chunks_exact(4).take(2000) {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if v > 1.5 {
                    is_adu = true;
                    break;
                }
            }
            let scale = if is_adu { 1.0f32 / 65535.0f32 } else { 1.0f32 };
            for (out, chunk) in data.iter_mut().zip(pixel_bytes[..uncompressed_len].chunks_exact(4)) {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                *out = (v * scale).clamp(0.0, 1.0);
            }
        }
        "Float64" => {
            let mut is_adu = false;
            for chunk in pixel_bytes[..uncompressed_len].chunks_exact(8).take(2000) {
                let v = f64::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7]]);
                if v > 1.5 {
                    is_adu = true;
                    break;
                }
            }
            let scale = if is_adu { 1.0f64 / 65535.0f64 } else { 1.0f64 };
            for (out, chunk) in data.iter_mut().zip(pixel_bytes[..uncompressed_len].chunks_exact(8)) {
                let v = f64::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7]]);
                *out = ((v * scale) as f32).clamp(0.0, 1.0);
            }
        }
        "UInt32" => {
            for (out, chunk) in data.iter_mut().zip(pixel_bytes[..uncompressed_len].chunks_exact(4)) {
                let v = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                *out = ((v as f64) / 4294967295.0) as f32;
            }
        }
        "UInt8" => {
            for (out, &b) in data.iter_mut().zip(&pixel_bytes[..uncompressed_len]) {
                *out = (b as f32) / 255.0;
            }
        }
        _ => unreachable!(),
    }

    Ok(RawFrameData {
        path: path.to_path_buf(),
        meta,
        data,
        width: block.width,
        height: block.height,
        channels: block.channels,
    })
}

fn parse_image_block_info(xml: &[u8]) -> Result<ImageBlockInfo> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e)) => {
                if e.local_name().as_ref() == b"Image" {
                    let mut width = 0u32;
                    let mut height = 0u32;
                    let mut channels = 1u8;
                    let mut sample_format = "UInt16".to_string();
                    let mut data_offset = 0usize;
                    let mut data_size = 0usize;
                    let mut compression = None;

                    for attr in e.attributes().flatten() {
                        let val = String::from_utf8_lossy(&attr.value);
                        match attr.key.as_ref() {
                            b"geometry" => {
                                let parts: Vec<&str> = val.split(':').collect();
                                if parts.len() >= 2 {
                                    width = parts[0].parse().unwrap_or(0);
                                    height = parts[1].parse().unwrap_or(0);
                                }
                                if parts.len() >= 3 {
                                    channels = parts[2].parse().unwrap_or(1);
                                }
                            }
                            b"sampleFormat" => {
                                sample_format = val.to_string();
                            }
                            b"location" => {
                                // "attachment:position:size" or "attachment:position"
                                let parts: Vec<&str> = val.split(':').collect();
                                if parts.len() >= 2 && parts[0] == "attachment" {
                                    data_offset = parts[1].parse().unwrap_or(0);
                                }
                                if parts.len() >= 3 {
                                    data_size = parts[2].parse().unwrap_or(0);
                                }
                            }
                            b"compression" => {
                                compression = Some(val.to_string());
                            }
                            _ => {}
                        }
                    }

                    if width == 0 || height == 0 {
                        bail!("Invalid XISF image dimensions: {}x{}", width, height);
                    }

                    return Ok(ImageBlockInfo {
                        width,
                        height,
                        channels,
                        sample_format,
                        data_offset,
                        data_size,
                        compression,
                    });
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    bail!("No <Image> element found in XISF header")
}

fn decompress_and_unshuffle(
    raw_payload: &[u8],
    compression_attr: &str,
    item_size_hint: usize,
    expected_len: usize,
) -> Result<Vec<u8>> {
    // compression format: "algo:uncompressed_len[:item_size]"
    // e.g. "zlib:123456", "zlib+sh:123456:2", "lz4:123456", "lz4+sh:123456:4"
    let parts: Vec<&str> = compression_attr.split(':').collect();
    let algo_part = parts.get(0).copied().unwrap_or("");
    let uncomp_size: usize = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(expected_len);
    let item_size: usize = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(item_size_hint);

    let is_shuffled = algo_part.ends_with("+sh");
    let base_algo = algo_part.strip_suffix("+sh").unwrap_or(algo_part);

    let decompressed = match base_algo {
        "zlib" => {
            let mut decoder = ZlibDecoder::new(raw_payload);
            let mut out = Vec::with_capacity(uncomp_size);
            decoder.read_to_end(&mut out)
                .with_context(|| "Failed to decompress XISF zlib data stream")?;
            out
        }
        "lz4" | "lz4-hc" => {
            lz4_flex::decompress(raw_payload, uncomp_size)
                .map_err(|e| anyhow::anyhow!("Failed to decompress XISF LZ4 data stream: {}", e))?
        }
        "none" => raw_payload.to_vec(),
        other => bail!("Unsupported XISF compression codec: {}", other),
    };

    if is_shuffled && item_size > 1 && decompressed.len() >= item_size {
        Ok(unshuffle_bytes(&decompressed, item_size))
    } else {
        Ok(decompressed)
    }
}

/// Unshuffle byte-shuffled XISF (+sh) data stream.
fn unshuffle_bytes(shuffled: &[u8], item_size: usize) -> Vec<u8> {
    let n_items = shuffled.len() / item_size;
    let mut output = vec![0u8; shuffled.len()];

    for j in 0..item_size {
        let src_base = j * n_items;
        for i in 0..n_items {
            output[i * item_size + j] = shuffled[src_base + i];
        }
    }

    output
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
