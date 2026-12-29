// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Update checks for Android, the one app that uses these bindings.

use moke_domain::update::{self as domain, *};

const TARGET: PackageTarget = PackageTarget {
    platform: Platform::Android,
    arch: Arch::Arm64,
    kind: PackageKind::Apk,
};

#[uniffi::remote(Enum)]
pub enum ReleaseSource {
    Api,
    Feed,
    Redirect,
}

#[uniffi::remote(Record)]
pub struct Release {
    pub tag: String,
    pub page: String,
}

#[uniffi::remote(Enum)]
pub enum UpdateCheck {
    Current,
    Newer { release: Release },
    Unreadable,
}

#[uniffi::remote(Record)]
pub struct ReleaseFiles {
    pub package: String,
    pub package_url: String,
    pub notes_url: String,
}

#[uniffi::remote(Record)]
pub struct ReleaseContents {
    pub package_bytes: Option<i64>,
    pub has_notes: bool,
}

#[uniffi::remote(Record)]
pub struct ReleaseNotes {
    pub summary: Vec<String>,
    pub changes: Vec<ReleaseChanges>,
}

#[uniffi::remote(Record)]
pub struct ReleaseChanges {
    pub title: String,
    pub items: Vec<String>,
}

#[uniffi::export]
pub fn is_version_newer(candidate: String, current: String) -> bool {
    domain::is_version_newer(&candidate, &current)
}

#[uniffi::export]
pub fn check_releases(
    source: ReleaseSource,
    text: String,
    current: String,
    previews: bool,
) -> UpdateCheck {
    domain::check_releases(source, &text, &current, previews)
}

#[uniffi::export]
pub fn release_files(tag: String) -> Option<ReleaseFiles> {
    domain::release_files(&tag, TARGET)
}

#[uniffi::export]
pub fn release_contents(json: String, tag: String) -> Option<ReleaseContents> {
    domain::release_contents(&json, &tag, TARGET)
}

#[uniffi::export]
pub fn release_notes(json: String, tag: String, language: String) -> Option<ReleaseNotes> {
    domain::release_notes(&json, &tag, TARGET.platform, &language)
}
