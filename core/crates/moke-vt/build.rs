// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use std::{env, fs, path::PathBuf};

// Check every object. A linker may otherwise leave a mismatched member
// unnoticed until a later build starts using one of its symbols.
fn check_coff(data: &[u8], expected: u16) -> Result<(), String> {
    let mut rest = data
        .strip_prefix(b"!<arch>\n")
        .ok_or("invalid .lib archive")?;
    let mut objects = 0;
    while !rest.is_empty() {
        let (header, body) = rest
            .split_at_checked(60)
            .ok_or("truncated archive header")?;
        if &header[58..] != b"`\n" {
            return Err("invalid archive header".into());
        }
        let size = str::from_utf8(&header[48..58])
            .ok()
            .and_then(|s| s.trim_end().parse::<usize>().ok())
            .ok_or("invalid archive member size")?;
        let (object, tail) = body
            .split_at_checked(size)
            .ok_or("truncated archive member")?;
        rest = tail.get(size % 2..).ok_or("missing archive padding")?;
        if matches!(header[..16].trim_ascii_end(), b"/" | b"//") {
            continue; // Linker indexes and long member names.
        }
        objects += 1;
        let [lo, hi, count_lo, count_hi, ..] = *object else {
            return Err("truncated COFF header".into());
        };
        let machine = u16::from_le_bytes([lo, hi]);
        if machine != expected {
            return Err(format!(
                "object {objects}: expected COFF machine {expected:#06x}, found {machine:#06x}"
            ));
        }
        let sections = usize::from(u16::from_le_bytes([count_lo, count_hi]));
        if sections == 0 || object.len() < 20 + sections * 40 || object[16..18] != [0, 0] {
            return Err(format!("invalid COFF object {objects}"));
        }
    }
    if objects == 0 {
        return Err("no COFF objects".into());
    }
    Ok(())
}

fn main() {
    let target = env::var("TARGET").unwrap();
    let (platform, machine) = match target.as_str() {
        "aarch64-apple-darwin" | "x86_64-unknown-linux-gnu" | "aarch64-unknown-linux-gnu" => {
            ("host", None)
        }
        "aarch64-linux-android" => ("android", None),
        "x86_64-pc-windows-msvc" => ("windows", Some(0x8664)),
        "aarch64-pc-windows-msvc" => ("windows-arm64", Some(0xaa64)),
        target => panic!("unsupported target: {target}"),
    };
    println!("cargo:rerun-if-env-changed=MOKE_VT_NATIVE");
    let repo = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .ancestors()
        .nth(3)
        .unwrap()
        .to_owned();
    let root = env::var_os("MOKE_VT_NATIVE")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("app/libs/rust-core/native"));
    let header = root.join("include/ghostty/vt.h");
    if !header.is_file() {
        if machine.is_some() {
            panic!("missing {} for {target}", header.display());
        }
        panic!("missing native inputs: run bash scripts/build-rust-core.sh first");
    }
    let dir = root.join(platform);
    let archive = dir.join(if machine.is_some() {
        "ghostty-vt.lib"
    } else {
        "libghostty-vt.a"
    });
    assert!(archive.is_file(), "missing {}", archive.display());
    println!("cargo:rerun-if-changed={}", archive.display());
    if let Some(expected) = machine {
        let bytes = fs::read(&archive).unwrap_or_else(|e| panic!("{}: {e}", archive.display()));
        check_coff(&bytes, expected)
            .unwrap_or_else(|e| panic!("{} for {target}: {e}", archive.display()));
    }
    let headers = root.join("include");
    println!("cargo:rerun-if-changed={}", headers.display());
    println!("cargo:rerun-if-changed=src/bridge.c");
    println!("cargo:rerun-if-changed=src/input_probe.c");
    let mut build = cc::Build::new();
    if cfg!(feature = "replay") {
        build.file("src/input_probe.c").define("VT_REPLAY", None);
    }
    build.include(headers).file("src/bridge.c").std("c11");
    if machine.is_some() {
        build.define("GHOSTTY_STATIC", None);
    } else {
        build
            .flag(format!("-ffile-prefix-map={}=/vt", root.display()))
            .flag(format!("-ffile-prefix-map={}=/moke", repo.display()))
            .flag("-fvisibility=hidden");
    }
    build.compile("vt_bridge");
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=ghostty-vt");
}
