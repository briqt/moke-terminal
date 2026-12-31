// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Common fields of a crash report. Platforms supply sanitized values.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const LIMIT: usize = 5;
pub const MAX_BYTES: usize = 48 * 1024;
pub const MAX_TRACE_BYTES: usize = 32 * 1024;

pub struct Report<'a> {
    pub id: &'a str,
    pub platform: &'a str,
    pub app_version: &'a str,
    pub version_code: u64,
    pub build_type: &'a str,
    pub os_version: &'a str,
    pub abi: &'a str,
    pub kind: &'a str,
    pub created_at: &'a str,
    pub summary: &'a str,
    pub breadcrumbs: &'a [&'a str],
    pub stack_trace: &'a str,
}

impl Report<'_> {
    pub fn json(&self, class: &str, normalized_frames: &str) -> Option<Value> {
        if self.stack_trace.len() > MAX_TRACE_BYTES
            || self.breadcrumbs.len() > 16
            || !matches!(
                self.kind,
                "uncaught" | "oom" | "native_crash" | "anr" | "lmk"
            )
        {
            return None;
        }
        let digest = Sha256::digest(format!("{}|{class}{normalized_frames}", self.kind));
        let fingerprint = u64::from_be_bytes(digest[..8].try_into().unwrap());
        let report = json!({
            "schemaVersion": 1, "reportId": self.id, "platform": self.platform,
            "appVersion": self.app_version, "versionCode": self.version_code,
            "buildType": self.build_type, "osVersion": self.os_version, "abi": self.abi,
            "kind": self.kind, "createdAt": self.created_at, "fingerprint": format!("{fingerprint:016x}"),
            "summary": self.summary, "breadcrumbs": self.breadcrumbs, "stackTrace": self.stack_trace,
        });
        (serde_json::to_vec(&report).ok()?.len() <= MAX_BYTES).then_some(report)
    }
}

/// Most recent first. The third consecutive failure within the cooling
/// interval suppresses automatic UI only. The list is always accessible.
pub fn allow_notice(times: &[u64]) -> bool {
    !matches!(times, [a,b,c,..] if a.abs_diff(*b) <= 10_000 && b.abs_diff(*c) <= 10_000)
}

#[cfg(test)]
mod tests;
