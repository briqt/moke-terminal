// Copyright (C) 2026 briqt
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
}
