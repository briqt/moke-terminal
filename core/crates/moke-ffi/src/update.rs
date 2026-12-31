// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Update checks for Android, the one app that uses these bindings.

use moke_domain::update::{self as domain, *};

const TARGET: PackageTarget = PackageTarget {
    platform: Platform::Android,
    arch: Arch::Arm64,
    kind: PackageKind::Apk,
};

#[uniffi::remote(Record)]
pub struct Release {
    pub tag: String,
    pub page: String,
}

#[uniffi::remote(Record)]
pub struct UpdateRequest {
    pub url: String,
    pub user_agent: String,
    pub accept: Option<String>,
    pub limit: u64,
    pub follow: bool,
}

#[uniffi::remote(Enum)]
pub enum UpdateReply {
    Answer { status: u16, text: String },
    Missing { reason: NoAnswer },
}

#[uniffi::remote(Enum)]
pub enum NoAnswer {
    Timeout,
    Certificate,
    Network,
    Other,
}

#[uniffi::remote(Enum)]
pub enum CheckStep {
    Ask { request: UpdateRequest },
    Done { outcome: CheckOutcome },
}

#[uniffi::remote(Enum)]
pub enum CheckOutcome {
    Current,
    Newer { release: Release },
    Failed { reason: CheckFailure },
}

#[uniffi::remote(Enum)]
pub enum CheckFailure {
    NoReleases,
    Server { status: u16 },
    Unreadable,
    Timeout,
    Certificate,
    Network,
}

#[uniffi::remote(Record)]
pub struct ReleaseFiles {
    pub package: String,
    pub package_url: String,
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
pub fn includes_previews(current: String, chosen: Option<bool>) -> bool {
    domain::includes_previews(&current, chosen)
}

#[uniffi::export]
pub fn still_offered(tag: String, current: String, previews: bool) -> bool {
    domain::still_offered(&tag, &current, previews)
}

#[uniffi::export]
pub fn check_step(current: String, previews: bool, replies: Vec<UpdateReply>) -> CheckStep {
    domain::check_step(&current, previews, &replies)
}

#[uniffi::export]
pub fn contents_request(tag: String) -> Option<UpdateRequest> {
    domain::contents_request(&tag)
}

#[uniffi::export]
pub fn notes_request(tag: String, contents: Option<ReleaseContents>) -> Option<UpdateRequest> {
    domain::notes_request(&tag, contents)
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
