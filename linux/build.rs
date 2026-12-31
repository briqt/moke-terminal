// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

fn main() {
    // Use the release metadata shared by the application packages.
    let gradle = include_str!("../app/build.gradle.kts");
    for (key, variable) in [
        ("versionName", "MOKE_VERSION"),
        ("versionCode", "MOKE_VERSION_CODE"),
    ] {
        let mut values = gradle.lines().filter_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim().trim_matches('"'))
        });
        let value = values.next().expect("missing application version");
        assert!(values.next().is_none());
        println!("cargo::rustc-env={variable}={value}");
    }
    println!("cargo::rerun-if-changed=icons");
    let target = std::env::var("OUT_DIR").unwrap() + "/icons.gresource";
    let status = std::process::Command::new("glib-compile-resources")
        .args(["--sourcedir=icons", "--target", &target])
        .arg("icons/icons.gresource.xml")
        .status()
        .expect("glib-compile-resources comes with the GLib headers");
    assert!(status.success());
}
