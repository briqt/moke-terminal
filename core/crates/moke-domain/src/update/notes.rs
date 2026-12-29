// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! The notes of a release, as scripts/release-metadata.py --json writes them.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use super::Platform;

pub(super) const LIMIT: usize = 128 * 1024;
const MAX_SUMMARY: usize = 3;

/// What one release changes on one platform, in one language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseNotes {
    /// One to three lines.
    pub summary: Vec<String>,
    pub changes: Vec<ReleaseChanges>,
}

/// The changes of one kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseChanges {
    /// In the language of the notes.
    pub title: String,
    pub items: Vec<String>,
}

#[derive(Deserialize)]
struct File {
    version: String,
    platforms: HashMap<String, Value>,
}

#[derive(Deserialize)]
struct Part {
    summary: Vec<String>,
    changes: Vec<Group>,
}

#[derive(Deserialize)]
struct Group {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    items: Value,
}

/// The notes of the release `tag` for `platform`: in Chinese for a Chinese interface, in English for any
/// other. `language` is a language tag. None unless they are complete and of this release.
pub fn release_notes(
    json: &str,
    tag: &str,
    platform: Platform,
    language: &str,
) -> Option<ReleaseNotes> {
    if json.len() > LIMIT {
        return None;
    }
    let mut file: File = serde_json::from_str(json).ok()?;
    if tag.strip_prefix('v')? != file.version {
        return None;
    }
    let primary = language.split(['-', '_']).next()?;
    let chinese = primary.eq_ignore_ascii_case("zh");
    let platform = match platform {
        Platform::Android => "android",
        Platform::Windows => "windows",
        Platform::MacOs => "macos",
        Platform::Linux => "linux",
    };
    let part = file.platforms.get_mut(platform)?;
    let part = part.get_mut(if chinese { "zh" } else { "en" })?.take();
    let part: Part = serde_json::from_value(part).ok()?;
    let mut changes = Vec::new();
    for group in part.changes {
        // A kind that came later: the others are still worth showing.
        let Some(title) = title(&group.kind, chinese) else {
            continue;
        };
        changes.push(ReleaseChanges {
            title: title.into(),
            items: filled(serde_json::from_value(group.items).ok()?)?,
        });
    }
    let summary = filled(part.summary).filter(|lines| lines.len() <= MAX_SUMMARY)?;
    Some(ReleaseNotes { summary, changes })
}

fn filled(lines: Vec<String>) -> Option<Vec<String>> {
    let blank = lines.iter().any(|line| line.trim().is_empty());
    (!lines.is_empty() && !blank).then_some(lines)
}

/// The same words as on the release page.
fn title(kind: &str, chinese: bool) -> Option<&'static str> {
    let (en, zh) = match kind {
        "added" => ("Added", "新增"),
        "changed" => ("Changed", "变更"),
        "deprecated" => ("Deprecated", "弃用"),
        "removed" => ("Removed", "移除"),
        "fixed" => ("Fixed", "修复"),
        "security" => ("Security", "安全"),
        "known" => ("Known issues", "已知问题"),
        _ => return None,
    };
    Some(if chinese { zh } else { en })
}
