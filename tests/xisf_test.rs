use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use fits_inspector_lib::fits::read_raw_frame;
use fits_inspector_lib::xisf::read_meta;

/// Helper to synthesize a valid XISF 1.0 monolithic file
fn create_test_xisf(
    name: &str,
    width: u32,
    height: u32,
    channels: u8,
    sample_format: &str,
    compression: Option<&str>,
    raw_payload: &[u8],
    extra_xml: &str,
) -> PathBuf {
    let temp_dir = std::env::temp_dir().join("fits_inspector_xisf_tests");
    let _ = std::fs::create_dir_all(&temp_dir);
    let path = temp_dir.join(name);
    let mut file = File::create(&path).unwrap();

    let payload_offset = 16 + 1024; // 16 header + 1024 fixed XML size for simplicity
    let comp_attr = match compression {
        Some(c) => format!(r#" compression="{}""#, c),
        None => String::new(),
    };

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<xisf version="1.0" xmlns="http://www.pixinsight.com/xisf" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Image geometry="{}:{}:{}" sampleFormat="{}" colorSpace="Gray" pixelStorage="Planar" location="attachment:{}:{}"{}>
    <FITSKeyword name="OBJECT" value="'M31 Andromeda'" comment="Target" />
    <FITSKeyword name="FILTER" value="'Ha'" comment="Filter" />
    <FITSKeyword name="EXPOSURE" value="300.0" comment="Exposure time" />
    <FITSKeyword name="BAYERPAT" value="'RGGB'" comment="CFA pattern" />
    {}
  </Image>
</xisf>"#,
        width, height, channels, sample_format, payload_offset, raw_payload.len(), comp_attr, extra_xml
    );

    let mut xml_bytes = xml.into_bytes();
    // Pad XML to exactly 1024 bytes so payload_offset is exact
    assert!(xml_bytes.len() <= 1024, "XML exceeds 1024 bytes");
    xml_bytes.resize(1024, b' ');

    // 16-byte XISF signature:
    // [0..8]: "XISF0100"
    // [8..12]: u32 header length LE
    // [12..16]: u32 reserved (0)
    let mut header = [0u8; 16];
    header[..8].copy_from_slice(b"XISF0100");
    header[8..12].copy_from_slice(&(1024u32).to_le_bytes());

    file.write_all(&header).unwrap();
    file.write_all(&xml_bytes).unwrap();
    file.write_all(raw_payload).unwrap();
    file.flush().unwrap();

    path
}

#[test]
fn test_xisf_uncompressed_uint16() {
    let width = 16;
    let height = 16;
    let num_pixels = (width * height) as usize;

    // Create 16-bit ramp: 0, 65535 / num_pixels, ...
    let mut payload = Vec::with_capacity(num_pixels * 2);
    for i in 0..num_pixels {
        let v = (i * 65535 / (num_pixels - 1)) as u16;
        payload.extend_from_slice(&v.to_le_bytes());
    }

    let path = create_test_xisf("test_uint16.xisf", width, height, 1, "UInt16", None, &payload, "");

    let meta = read_meta(&path).expect("Failed to read XISF meta");
    assert_eq!(meta.width, width);
    assert_eq!(meta.height, height);
    assert_eq!(meta.object.as_deref(), Some("M31 Andromeda"));
    assert_eq!(meta.filter.as_deref(), Some("Ha"));
    assert_eq!(meta.exposure, Some(300.0));

    let raw = read_raw_frame(&path).expect("Failed to read raw XISF frame");
    assert_eq!(raw.data.len(), num_pixels);
    assert!((raw.data[0] - 0.0).abs() < 1e-4);
    assert!((raw.data[num_pixels - 1] - 1.0).abs() < 1e-3);
}

#[test]
fn test_xisf_float32_master() {
    let width = 8;
    let height = 8;
    let num_pixels = (width * height) as usize;

    let mut payload = Vec::with_capacity(num_pixels * 4);
    for i in 0..num_pixels {
        let v = (i as f32) / (num_pixels as f32);
        payload.extend_from_slice(&v.to_le_bytes());
    }

    let path = create_test_xisf("test_float32.xisf", width, height, 1, "Float32", None, &payload, "");

    let raw = read_raw_frame(&path).expect("Failed to read Float32 XISF");
    assert_eq!(raw.data.len(), num_pixels);
    assert!((raw.data[num_pixels / 2] - 0.5).abs() < 1e-4);
}

#[test]
fn test_xisf_float64_master() {
    let width = 8;
    let height = 8;
    let num_pixels = (width * height) as usize;

    let mut payload = Vec::with_capacity(num_pixels * 8);
    for i in 0..num_pixels {
        let v = (i as f64) / (num_pixels as f64);
        payload.extend_from_slice(&v.to_le_bytes());
    }

    let path = create_test_xisf("test_float64.xisf", width, height, 1, "Float64", None, &payload, "");

    let raw = read_raw_frame(&path).expect("Failed to read Float64 XISF");
    assert_eq!(raw.data.len(), num_pixels);
    assert!((raw.data[num_pixels / 2] - 0.5).abs() < 1e-4);
}

#[test]
fn test_xisf_zlib_compression() {
    let width = 32;
    let height = 32;
    let num_pixels = (width * height) as usize;

    let mut raw_bytes = Vec::with_capacity(num_pixels * 2);
    for _ in 0..num_pixels {
        let v = 32768u16; // ~0.5
        raw_bytes.extend_from_slice(&v.to_le_bytes());
    }

    // Compress raw_bytes with ZLIB
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&raw_bytes).unwrap();
    let compressed_payload = encoder.finish().unwrap();

    let comp_spec = format!("zlib:{}", raw_bytes.len());
    let path = create_test_xisf("test_zlib.xisf", width, height, 1, "UInt16", Some(&comp_spec), &compressed_payload, "");

    let raw = read_raw_frame(&path).expect("Failed to decode zlib compressed XISF");
    assert_eq!(raw.data.len(), num_pixels);
    assert!((raw.data[0] - 0.5).abs() < 1e-4);
}

#[test]
fn test_xisf_zlib_byte_shuffling() {
    let width = 32;
    let height = 32;
    let num_pixels = (width * height) as usize;

    let mut raw_bytes = Vec::with_capacity(num_pixels * 2);
    for i in 0..num_pixels {
        let v = (i as u16) * 60;
        raw_bytes.extend_from_slice(&v.to_le_bytes());
    }

    // Shuffle bytes: item_size = 2
    let n_items = num_pixels;
    let mut shuffled = vec![0u8; raw_bytes.len()];
    for j in 0..2 {
        for i in 0..n_items {
            shuffled[j * n_items + i] = raw_bytes[i * 2 + j];
        }
    }

    // Compress shuffled bytes with ZLIB
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&shuffled).unwrap();
    let compressed_payload = encoder.finish().unwrap();

    let comp_spec = format!("zlib+sh:{}:2", raw_bytes.len());
    let path = create_test_xisf("test_zlib_sh.xisf", width, height, 1, "UInt16", Some(&comp_spec), &compressed_payload, "");

    let raw = read_raw_frame(&path).expect("Failed to decode zlib+sh byte-shuffled XISF");
    assert_eq!(raw.data.len(), num_pixels);
    for (i, &val) in raw.data.iter().enumerate() {
        let expected = ((i as u16) * 60) as f32 / 65535.0;
        assert!((val - expected).abs() < 1e-4, "Mismatch at {}: got {}, expected {}", i, val, expected);
    }
}

#[test]
fn test_xisf_lz4_compression() {
    let width = 16;
    let height = 16;
    let num_pixels = (width * height) as usize;

    let mut raw_bytes = Vec::with_capacity(num_pixels * 4);
    for i in 0..num_pixels {
        let v = (i as f32) * 0.001;
        raw_bytes.extend_from_slice(&v.to_le_bytes());
    }

    let compressed_payload = lz4_flex::compress(&raw_bytes);
    let comp_spec = format!("lz4:{}", raw_bytes.len());

    let path = create_test_xisf("test_lz4.xisf", width, height, 1, "Float32", Some(&comp_spec), &compressed_payload, "");

    let raw = read_raw_frame(&path).expect("Failed to decode LZ4 XISF");
    assert_eq!(raw.data.len(), num_pixels);
    assert!((raw.data[10] - 0.010).abs() < 1e-4);
}
