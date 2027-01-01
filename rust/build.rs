//! Build the small Windows resources directly from source. MSVC accepts a
//! .res file as linker input. LLVM-MinGW links the equivalent COFF object.
//! Layouts: learn.microsoft.com/windows/win32/menurc/resourceheader,
//! /vs-versioninfo and /iconresdir.
#[path = "src/icon.rs"]
mod icon;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn words(out: &mut Vec<u8>, fields: &[u16]) {
    out.extend(fields.iter().flat_map(|v| v.to_le_bytes()));
}
fn longs(out: &mut Vec<u8>, fields: &[u32]) {
    out.extend(fields.iter().flat_map(|v| v.to_le_bytes()));
}
fn pad(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

/// RESOURCEHEADER with integer names and neutral, language-independent data.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    pad(out);
    longs(out, &[data.len() as u32, 32]);
    words(out, &[0xffff, kind, 0xffff, id]);
    longs(out, &[0]);
    words(out, &[if kind == 0 { 0 } else { 0x30 }, 0]);
    longs(out, &[0, 0]);
    out.extend(data);
    pad(out);
}

fn icons(out: &mut Vec<u8>) {
    let sizes = [16, 24, 32, 48, 64, 128, 256];
    let mut group = Vec::new();
    words(&mut group, &[0, 1, sizes.len() as u16]);
    for (i, width) in sizes.into_iter().enumerate() {
        let id = (i + 1) as u16;
        let mut image = Vec::new();
        // BITMAPINFOHEADER, bottom-up BGRA and a one-bit transparency mask.
        longs(&mut image, &[40, width, width * 2]);
        words(&mut image, &[1, 32]);
        longs(&mut image, &[0, width * width * 4, 0, 0, 0, 0]);
        let rgba = icon::rgba(width);
        let stride = width.div_ceil(32) as usize * 4;
        let mut mask = vec![0u8; stride * width as usize];
        for (y, row) in rgba.chunks_exact(width as usize * 4).rev().enumerate() {
            for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                image.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
                if pixel[3] == 0 {
                    mask[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        image.extend(mask);
        resource(out, 3, id, &image); // RT_ICON
        group.extend([width as u8, width as u8, 0, 0]); // 256 is encoded as zero.
        words(&mut group, &[1, 32]);
        longs(&mut group, &[image.len() as u32]);
        words(&mut group, &[id]);
    }
    resource(out, 14, 1, &group); // RT_GROUP_ICON
}

fn wide(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Version blocks measure string values in UTF-16 units and binary values in bytes.
fn block(key: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut data = Vec::new();
    let length = value.len() / if text { 2 } else { 1 };
    words(&mut data, &[0, length as u16, text as u16]);
    data.extend(wide(key));
    pad(&mut data);
    data.extend(value);
    for child in children {
        pad(&mut data);
        data.extend(child);
    }
    let length = u16::try_from(data.len()).expect("version block too long");
    data[..2].copy_from_slice(&length.to_le_bytes());
    data
}

fn version(bin: &str, description: &str, library: bool) -> Vec<u8> {
    let number = env!("CARGO_PKG_VERSION");
    let extension = if library { "dll" } else { "exe" };
    let filename = format!("{bin}.{extension}");
    let strings = [
        ("FileDescription", description),
        ("FileVersion", number),
        ("InternalName", bin),
        ("LegalCopyright", "Copyright (c) 2026 RustCapX contributors"),
        ("OriginalFilename", &filename),
        ("ProductName", "RustCapX"),
        ("ProductVersion", number),
    ]
    .map(|(key, value)| block(key, true, &wide(value), &[]));
    let table = block("040904B0", true, &[], &strings);
    let table = block("StringFileInfo", true, &[], &[table]);
    let translation = block("Translation", false, &[0x09, 0x04, 0xb0, 0x04], &[]);
    let var = block("VarFileInfo", true, &[], &[translation]);
    let part = |s: &str| u32::from(s.parse::<u16>().expect("Windows version component"));
    let hi = (part(env!("CARGO_PKG_VERSION_MAJOR")) << 16) | part(env!("CARGO_PKG_VERSION_MINOR"));
    let lo = part(env!("CARGO_PKG_VERSION_PATCH")) << 16;
    // VS_FIXEDFILEINFO, prerelease application (1) or library (2) on Windows NT.
    let kind = if library { 2 } else { 1 };
    let mut fixed = Vec::new();
    longs(
        &mut fixed,
        &[
            0xfeef04bd, 0x10000, hi, lo, hi, lo, 0x3f, 2, 0x40004, kind, 0, 0, 0,
        ],
    );
    block("VS_VERSION_INFO", false, &fixed, &[table, var])
}

fn write_resource(output: &Path, name: &str, bytes: &[u8], coff: bool) -> PathBuf {
    let input = format!("{name}.res");
    let path = output.join(&input);
    fs::write(&path, bytes).expect("write Windows resources");
    if !coff {
        return path;
    }

    // Convert the same resources for the GNU linker driver. The converter
    // otherwise embeds the current time in the COFF header.
    let object = format!("{name}.o");
    let status = Command::new("llvm-cvtres")
        .current_dir(output)
        .args(["/MACHINE:X64", "/TIMESTAMP:0"])
        .arg(format!("/OUT:{object}"))
        .arg(input)
        .status()
        .expect("x86_64-pc-windows-gnullvm needs llvm-cvtres on PATH");
    assert!(status.success(), "llvm-cvtres failed for {name}: {status}");
    output.join(object)
}

fn main() {
    let dll = match env!("CARGO_PKG_NAME") {
        "rustcapx-host" => Some(("rustcapx_host", "RustCapX host pacing and HUD SDK")),
        "rustcapx-vulkan-pacer" => Some((
            "rustcapx_vulkan_pacer",
            "RustCapX explicit Vulkan frame pacer",
        )),
        "rustcapx" => None,
        other => panic!("Unknown package for Windows resources: {other}"),
    };
    let base = if dll.is_some() { "../" } else { "" };
    for input in ["build.rs", "src/icon.rs", "windows/application.manifest"] {
        println!("cargo::rerun-if-changed={base}{input}");
    }
    let gnullvm = env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnullvm");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || (!gnullvm && env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc"))
    {
        return;
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    let mut common = Vec::new();
    resource(&mut common, 0, 0, &[]); // Win32 .res signature
    if let Some((name, description)) = dll {
        // A DLL runs inside the host and must not set its DPI or privilege policy.
        resource(&mut common, 16, 1, &version(name, description, true));
        let path = write_resource(&output, name, &common, gnullvm);
        println!("cargo::rustc-link-arg-cdylib={}", path.display());
        return;
    }
    resource(
        &mut common,
        24,
        1,
        include_bytes!("windows/application.manifest"),
    );
    for (bin, description) in [
        ("rustcapx-cli", "RustCapX command line (preview)"),
        (
            "rustcapx-mcp",
            "RustCapX read-only analysis server (preview)",
        ),
        ("rustcapx", "RustCapX desktop (preview)"),
    ] {
        let mut bytes = common.clone();
        if bin == "rustcapx" {
            if env::var_os("CARGO_FEATURE_DESKTOP").is_none() {
                continue;
            }
            icons(&mut bytes);
        }
        resource(&mut bytes, 16, 1, &version(bin, description, false)); // RT_VERSION
        let path = write_resource(&output, bin, &bytes, gnullvm);
        println!("cargo::rustc-link-arg-bin={bin}={}", path.display());
        if gnullvm {
            // Keep a local link map for startup/runtime provenance checks. These files
            // contain build paths and stay in Cargo's private output directory.
            let map = output.join(format!("{bin}.map"));
            println!("cargo::rustc-link-arg-bin={bin}=-Xlinker");
            println!("cargo::rustc-link-arg-bin={bin}=-Map={}", map.display());
        }
    }
}
