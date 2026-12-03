use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");

    #[cfg(target_os = "windows")]
    {
        if let Err(err) = embed_windows_icon() {
            println!("cargo:warning=Failed to embed Windows icon: {}", err);
        }
    }
}

#[cfg(target_os = "windows")]
fn embed_windows_icon() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let ico_path = manifest_dir.join("assets").join("icon.ico");
    let ico_bytes = fs::read(&ico_path)?;

    if ico_bytes.len() < 6 {
        return Err("icon.ico is too small".into());
    }

    let reserved = u16::from_le_bytes([ico_bytes[0], ico_bytes[1]]);
    let ico_type = u16::from_le_bytes([ico_bytes[2], ico_bytes[3]]);
    let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 {
        return Err("Invalid ICO header".into());
    }

    let mut res = Vec::new();

    // 1. Mandatory 32-byte null resource header at start of .res file
    write_resource_header(&mut res, 0, 0, 0, 0, 0);

    // 2. Build RT_GROUP_ICON payload (GRPICONDIR + GRPICONDIRENTRY[count])
    let mut grp_data = Vec::with_capacity(6 + count * 14);
    grp_data.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    grp_data.extend_from_slice(&1u16.to_le_bytes()); // idType = 1 (ICON)
    grp_data.extend_from_slice(&(count as u16).to_le_bytes()); // idCount

    // 3. Emit each RT_ICON (type = 3) resource entry
    for i in 0..count {
        let entry_offset = 6 + i * 16;
        if entry_offset + 16 > ico_bytes.len() {
            return Err("Truncated ICO directory entry".into());
        }

        let entry = &ico_bytes[entry_offset..entry_offset + 16];
        let bytes_in_res =
            u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let img_offset =
            u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;

        if img_offset + bytes_in_res > ico_bytes.len() {
            return Err("Truncated ICO image payload".into());
        }

        let icon_id = (i + 1) as u16;
        let img_data = &ico_bytes[img_offset..img_offset + bytes_in_res];

        // Write RT_ICON (type = 3) header + image payload + DWORD alignment padding
        write_resource_header(&mut res, bytes_in_res as u32, 3, icon_id, 0x1010, 0x0409);
        res.extend_from_slice(img_data);
        while res.len() % 4 != 0 {
            res.push(0);
        }

        // Append 14-byte GRPICONDIRENTRY (first 12 bytes of ICONDIRENTRY + 2-byte nID)
        grp_data.extend_from_slice(&entry[0..12]);
        grp_data.extend_from_slice(&icon_id.to_le_bytes());
    }

    // 4. Emit RT_GROUP_ICON (type = 14, id = 1) resource entry
    write_resource_header(&mut res, grp_data.len() as u32, 14, 1, 0x1030, 0x0409);
    res.extend_from_slice(&grp_data);
    while res.len() % 4 != 0 {
        res.push(0);
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    let res_path = out_dir.join("fits_inspector_icon.res");
    fs::write(&res_path, &res)?;

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
    Ok(())
}

#[cfg(target_os = "windows")]
fn write_resource_header(
    out: &mut Vec<u8>,
    data_size: u32,
    res_type: u16,
    res_name: u16,
    memory_flags: u16,
    language_id: u16,
) {
    out.extend_from_slice(&data_size.to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize = 32 bytes
    out.extend_from_slice(&0xFFFFu16.to_le_bytes()); // Ordinal Type marker
    out.extend_from_slice(&res_type.to_le_bytes()); // Type ID
    out.extend_from_slice(&0xFFFFu16.to_le_bytes()); // Ordinal Name marker
    out.extend_from_slice(&res_name.to_le_bytes()); // Name ID
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&memory_flags.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&language_id.to_le_bytes()); // LanguageId
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
}

