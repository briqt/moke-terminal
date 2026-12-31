// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The notes of a release, as scripts/release-metadata.py --json writes them.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use super::Platform;
use crate::session_title::reorders;

pub(super) const LIMIT: usize = 128 * 1024;
const MAX_SUMMARY: usize = 3;
// Several times what the longest release so far has. A window that shows all of it stays quick.
const MAX_GROUPS: usize = 16;
const MAX_ITEMS: usize = 200;
const MAX_CHARS: usize = 1000;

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
/// other. `language` is a language tag. None unless they are complete, of this release and of a
/// size that somebody may read. Every line is one line, in the order in which it was written.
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
    if part.changes.len() > MAX_GROUPS {
        return None;
    }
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
    if changes.iter().map(|group| group.items.len()).sum::<usize>() > MAX_ITEMS {
        return None;
    }
    let summary = filled(part.summary).filter(|lines| lines.len() <= MAX_SUMMARY)?;
    Some(ReleaseNotes { summary, changes })
}

fn filled(lines: Vec<String>) -> Option<Vec<String>> {
    (!lines.is_empty() && lines.iter().all(|line| plain(line))).then_some(lines)
}

/// Whether it can stand as one line of text, and leaves what is around it alone.
fn plain(line: &str) -> bool {
    let moves = |c: char| c.is_control() || reorders(c) || matches!(c, '\u{2028}' | '\u{2029}');
    !line.trim().is_empty() && line.chars().count() <= MAX_CHARS && !line.chars().any(moves)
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
