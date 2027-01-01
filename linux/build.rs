// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

fn main() {
    println!("cargo::rerun-if-env-changed=MOKE_RELEASE_TAG");
    println!("cargo::rerun-if-changed=../scripts/version.py");
    println!("cargo::rerun-if-changed=../core/crates/moke-domain/src/update/development.txt");
    let version = std::process::Command::new("python3")
        .args(["-I", "../scripts/version.py", "--field", "code"])
        .args(std::env::var_os("MOKE_RELEASE_TAG"))
        .output()
        .expect("Python is required to resolve the application version");
    assert!(version.status.success(), "Invalid application version");
    let code = String::from_utf8(version.stdout).unwrap();
    println!("cargo::rustc-env=MOKE_VERSION_CODE={}", code.trim());
    println!("cargo::rerun-if-changed=icons");
    let target = std::env::var("OUT_DIR").unwrap() + "/icons.gresource";
    let status = std::process::Command::new("glib-compile-resources")
        .args(["--sourcedir=icons", "--target", &target])
        .arg("icons/icons.gresource.xml")
        .status()
        .expect("glib-compile-resources comes with the GLib headers");
    assert!(status.success());
}
