//! Embeds `assets/app.ico` and a version-info block into the executable as
//! Win32 resources. Writes the `.res` file by hand so no extra build
//! dependencies are needed.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    let Ok(ico) = fs::read("assets/app.ico") else {
        return;
    };
    if ico.len() < 6 {
        return;
    }
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if count == 0 || ico.len() < 6 + count * 16 {
        return;
    }

    struct Entry {
        width: u8,
        height: u8,
        colors: u8,
        planes: u16,
        bits: u16,
        data: Vec<u8>,
    }

    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let base = 6 + index * 16;
        let width = ico[base];
        let height = ico[base + 1];
        let colors = ico[base + 2];
        let planes = u16::from_le_bytes([ico[base + 4], ico[base + 5]]);
        let bits = u16::from_le_bytes([ico[base + 6], ico[base + 7]]);
        let size =
            u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]])
                as usize;
        let offset = u32::from_le_bytes([
            ico[base + 12],
            ico[base + 13],
            ico[base + 14],
            ico[base + 15],
        ]) as usize;
        if offset + size > ico.len() {
            return;
        }
        entries.push(Entry {
            width,
            height,
            colors,
            planes: if planes == 0 { 1 } else { planes },
            bits: if bits == 0 { 32 } else { bits },
            data: ico[offset..offset + size].to_vec(),
        });
    }

    let mut res = Vec::new();
    // rc.exe emits an empty placeholder entry before the real resources.
    res.extend_from_slice(&0u32.to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    res.extend_from_slice(&0x0000FFFFu32.to_le_bytes());
    res.extend_from_slice(&0x0000FFFFu32.to_le_bytes());
    res.extend_from_slice(&[0u8; 16]);
    for (index, entry) in entries.iter().enumerate() {
        push_entry(&mut res, 3, (index + 1) as u16, 0x0409, &entry.data);
    }

    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (index, entry) in entries.iter().enumerate() {
        group.push(entry.width);
        group.push(entry.height);
        group.push(entry.colors);
        group.push(0);
        group.extend_from_slice(&entry.planes.to_le_bytes());
        group.extend_from_slice(&entry.bits.to_le_bytes());
        group.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
        group.extend_from_slice(&((index + 1) as u16).to_le_bytes());
    }
    push_entry(&mut res, 14, 1, 0x0409, &group);
    push_entry(&mut res, 16, 1, 0x0409, &version_info());
    push_entry(&mut res, 5, 101, 0x0409, &run_dialog());

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("app_icon.res");
    if fs::write(&out, &res).is_ok() {
        println!("cargo:rustc-link-arg-bins={}", out.display());
    }
}

fn run_dialog() -> Vec<u8> {
    let mut dialog = Vec::new();
    dialog.extend_from_slice(&0x80C8_08C0u32.to_le_bytes()); // modal dialog with a caption and font
    dialog.extend_from_slice(&0u32.to_le_bytes());
    for word in [5u16, 0, 0, 278, 88, 0, 0] {
        dialog.extend_from_slice(&word.to_le_bytes());
    }
    dialog_string(&mut dialog, "Run new task");
    dialog.extend_from_slice(&9u16.to_le_bytes());
    dialog_string(&mut dialog, "Segoe UI");

    for (style, coordinates, id, class, title) in [
        (
            0x5000_0000u32,
            [8u16, 8, 258, 12],
            1000,
            0x82,
            "Enter the program name or path:",
        ),
        (0x5081_0080, [8, 26, 262, 14], 1001, 0x81, ""),
        (
            0x5001_0003,
            [8, 47, 262, 12],
            1002,
            0x80,
            "Create this task with admin rights",
        ),
        (0x5001_0001, [163, 66, 50, 14], 1, 0x80, "OK"),
        (0x5001_0000, [220, 66, 50, 14], 2, 0x80, "Cancel"),
    ] {
        align4(&mut dialog);
        dialog.extend_from_slice(&style.to_le_bytes());
        dialog.extend_from_slice(&0u32.to_le_bytes());
        for word in coordinates.into_iter().chain([id, 0xffff, class]) {
            dialog.extend_from_slice(&word.to_le_bytes());
        }
        dialog_string(&mut dialog, title);
        dialog.extend_from_slice(&0u16.to_le_bytes());
    }
    dialog
}

fn dialog_string(dialog: &mut Vec<u8>, value: &str) {
    dialog.extend(value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
}

fn version_info() -> Vec<u8> {
    let version = env!("CARGO_PKG_VERSION");
    let major = env!("CARGO_PKG_VERSION_MAJOR").parse::<u16>().unwrap();
    let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u16>().unwrap();
    let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u16>().unwrap();
    let ms = (u32::from(major) << 16) | u32::from(minor);
    let ls = u32::from(patch) << 16;
    let strings = vec![
        string_value(
            "FileDescription",
            "RAM Control - native Windows memory monitor",
        ),
        string_value("FileVersion", version),
        string_value("InternalName", "ram-control"),
        string_value("OriginalFilename", "RAM Control.exe"),
        string_value("ProductName", "RAM Control"),
        string_value("ProductVersion", version),
    ];
    let table = version_node("040904b0", &[], 0, 1, &strings);
    let string_info = version_node("StringFileInfo", &[], 0, 1, &[table]);
    let translation = version_node("Translation", &[0x09, 0x04, 0xB0, 0x04], 4, 0, &[]);
    let var_info = version_node("VarFileInfo", &[], 0, 1, &[translation]);

    let fixed: [u32; 13] = [
        0xFEEF_04BD, // signature
        0x0001_0000, // struct version
        ms,
        ls, // file version
        ms,
        ls,          // product version
        0x0000_003F, // flags mask
        0x0000_0000, // flags
        0x0004_0004, // OS: NT / Windows 32
        0x0000_0001, // type: application
        0x0000_0000, // subtype
        0x0000_0000, // date MS
        0x0000_0000, // date LS
    ];
    let fixed_bytes: Vec<u8> = fixed.iter().flat_map(|v| v.to_le_bytes()).collect();
    version_node(
        "VS_VERSION_INFO",
        &fixed_bytes,
        fixed_bytes.len() as u16,
        0,
        &[string_info, var_info],
    )
}

fn string_value(name: &str, value: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = value.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    bytes.extend_from_slice(&[0, 0]);
    let chars = (bytes.len() / 2) as u16;
    // String values: type 1, wValueLength counted in UTF-16 code units.
    version_node(name, &bytes, chars, 1, &[])
}

fn version_node(
    key: &str,
    value: &[u8],
    value_len: u16,
    kind: u16,
    children: &[Vec<u8>],
) -> Vec<u8> {
    let mut out = vec![0, 0];
    out.extend_from_slice(&value_len.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend(key.encode_utf16().flat_map(|u| u.to_le_bytes()));
    out.extend_from_slice(&[0, 0]);
    align4(&mut out);
    out.extend_from_slice(value);
    align4(&mut out);
    for child in children {
        out.extend_from_slice(child);
    }
    align4(&mut out);
    let len = out.len() as u16;
    out[0..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn align4(bytes: &mut Vec<u8>) {
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
}

fn push_entry(res: &mut Vec<u8>, type_id: u16, name_id: u16, lang: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    let type_field = 0xFFFFu32 | ((type_id as u32) << 16);
    let name_field = 0xFFFFu32 | ((name_id as u32) << 16);
    res.extend_from_slice(&type_field.to_le_bytes());
    res.extend_from_slice(&name_field.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes());
    res.extend_from_slice(&0x1010u16.to_le_bytes());
    res.extend_from_slice(&lang.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes());
    res.extend_from_slice(&0u32.to_le_bytes());
    res.extend_from_slice(data);
    while res.len() % 4 != 0 {
        res.push(0);
    }
}
