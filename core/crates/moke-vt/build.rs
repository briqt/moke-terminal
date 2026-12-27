// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use std::{env, path::PathBuf};

fn main() {
    let target = env::var("TARGET").unwrap();
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let platform = match target.as_str() {
        "aarch64-apple-darwin" | "x86_64-unknown-linux-gnu" => "host",
        "aarch64-linux-android" => "android",
        "x86_64-pc-windows-msvc" => "windows",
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
    assert!(
        root.join("include/ghostty/vt.h").is_file(),
        "missing native inputs: run bash scripts/build-rust-core.sh first"
    );
    let dir = root.join(platform);
    let headers = root.join("include");
    println!("cargo:rerun-if-changed={}", headers.display());
    println!("cargo:rerun-if-changed=src/bridge.c");
    println!("cargo:rerun-if-changed=src/input_probe.c");
    let mut build = cc::Build::new();
    if cfg!(feature = "replay") {
        build.file("src/input_probe.c").define("VT_REPLAY", None);
    }
    build.include(headers).file("src/bridge.c").std("c11");
    if msvc {
        build.define("GHOSTTY_STATIC", None);
    } else {
        build
            .flag(format!("-ffile-prefix-map={}=/vt", root.display()))
            .flag(format!("-ffile-prefix-map={}=/moke", repo.display()))
            .flag("-fvisibility=hidden");
    }
    build.compile("vt_bridge");
    let archive = dir.join(if msvc {
        "ghostty-vt.lib"
    } else {
        "libghostty-vt.a"
    });
    assert!(archive.is_file(), "missing {}", archive.display());
    println!("cargo:rerun-if-changed={}", archive.display());
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=ghostty-vt");
}
