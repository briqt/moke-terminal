// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The files of a release. Their names are those that scripts/release-metadata.py gives them, and
//! their addresses are never taken from downloaded data.

use serde_json::Value;

use super::{LIMIT, REPOSITORY, version};

const NOTES: &str = "release-notes.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Android,
    Windows,
    MacOs,
    Linux,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X64,
    Arm64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKind {
    Apk,
    Exe,
    Dmg,
    Deb,
    Rpm,
}

/// Which package an app installs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageTarget {
    pub platform: Platform,
    pub arch: Arch,
    pub kind: PackageKind,
}

/// Where the files of a release are, if it has them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseFiles {
    /// File name of the package.
    pub package: String,
    pub package_url: String,
}

/// What the releases API lists for a release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseContents {
    /// Size of the package, if the release has it.
    pub package_bytes: Option<i64>,
    pub has_notes: bool,
}

/// The files of the release `tag` for `target`. None if the tag is not a version, or no such package is made.
pub fn release_files(tag: &str, target: PackageTarget) -> Option<ReleaseFiles> {
    version::of_tag(tag)?;
    let arch = match target.arch {
        Arch::X64 => "x64",
        Arch::Arm64 => "arm64",
    };
    let suffix = match (target.platform, target.arch, target.kind) {
        (Platform::Android, Arch::Arm64, PackageKind::Apk) => ".apk".into(),
        (Platform::Windows, _, PackageKind::Exe) => format!("-windows-{arch}-setup.exe"),
        (Platform::MacOs, Arch::Arm64, PackageKind::Dmg) => format!("-macos-{arch}.dmg"),
        (Platform::Linux, _, PackageKind::Deb) => format!("-linux-{arch}.deb"),
        (Platform::Linux, _, PackageKind::Rpm) => format!("-linux-{arch}.rpm"),
        _ => return None,
    };
    let package = format!("moke-terminal-{tag}{suffix}");
    Some(ReleaseFiles {
        package_url: address(tag, &package),
        package,
    })
}

/// Where the notes of the release `tag` are, if it has any. None if the tag is not a version.
pub(super) fn notes_url(tag: &str) -> Option<String> {
    version::of_tag(tag)?;
    Some(address(tag, NOTES))
}

pub(super) fn address(tag: &str, file: &str) -> String {
    format!("{REPOSITORY}/releases/download/{tag}/{file}")
}

/// Reads the API's JSON of the release `tag`. None if it is not a release, or too long.
pub fn release_contents(json: &str, tag: &str, target: PackageTarget) -> Option<ReleaseContents> {
    let package = release_files(tag, target)?.package;
    if json.len() > LIMIT {
        return None;
    }
    let Ok(Value::Object(release)) = serde_json::from_str(json) else {
        return None;
    };
    let assets = release.get("assets").and_then(Value::as_array);
    let asset = |name: &str| assets?.iter().find(|asset| asset["name"] == name);
    Some(ReleaseContents {
        package_bytes: asset(&package).map(|asset| asset["size"].as_i64().unwrap_or(0)),
        has_notes: asset(NOTES).is_some(),
    })
}
