// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Update checks without I/O: what to ask, which release to offer, where its files are and what its
//! notes say. The apps make the requests and hand over what came back.

/// Untagged builds neither fetch nor advertise releases.
pub const DEVELOPMENT_VERSION: &str = include_str!("update/development.txt").trim_ascii();

pub(crate) fn development(current: &str) -> bool {
    current == DEVELOPMENT_VERSION || current.strip_suffix("-review") == Some(DEVELOPMENT_VERSION)
}

mod feed;
mod files;
mod manifest;
mod notes;
mod requests;
mod version;

use serde_json::Value;

pub use files::*;
pub use manifest::*;
pub use notes::*;
pub use requests::*;
pub use version::{includes_previews, is_version_newer};

/// Where releases are published. Every address given out starts with it.
pub const REPOSITORY: &str = include_str!("update/repository.txt").trim_ascii();

/// The longest text about releases that is read. An app that cannot read the list never hears of another update, so
/// this leaves room for lists to grow.
const LIMIT: usize = 4 * 1024 * 1024;

/// A published version and its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub page: String,
}

/// What a text handed to [`check_releases`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseSource {
    /// JSON of the releases API, one release or a list.
    Api,
    /// The Atom feed of the releases. It leaves out which are previews, but the versions tell.
    Feed,
    /// The address that the page of the latest stable release redirects to.
    Redirect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    /// Nothing newer than the running version.
    Current,
    Newer {
        release: Release,
    },
    /// The text names no release to compare with.
    Unreadable,
}

impl Release {
    /// The release that has `page`, if that is the page of a release and its tag a version.
    fn at(page: &str) -> Option<Self> {
        let tag = in_releases(page)?.strip_prefix("tag/")?;
        version::of_tag(tag)?;
        Some(Self {
            tag: tag.into(),
            page: format!("{REPOSITORY}/releases/tag/{tag}"),
        })
    }

    fn is_preview(&self) -> bool {
        version::of_tag(&self.tag).is_some_and(|version| version.is_preview())
    }
}

/// What comes after `/releases/` in the address of a repository. Its owner and name are left open: a
/// repository that has moved answers under its old address too, but with its new one in the text.
fn in_releases(address: &str) -> Option<&str> {
    let mut parts = address.strip_prefix("https://github.com/")?.splitn(4, '/');
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let mut named =
        || Some(parts.next()?).filter(|name| !name.is_empty() && name.chars().all(valid));
    named()?;
    named()?;
    (parts.next()? == "releases").then(|| parts.next())?
}

/// Finds the release to offer to someone running `current`: the highest version whatever the order,
/// among the stable ones or, with `previews`, among all.
pub fn check_releases(
    source: ReleaseSource,
    text: &str,
    current: &str,
    previews: bool,
) -> UpdateCheck {
    if text.len() > LIMIT {
        return UpdateCheck::Unreadable;
    }
    let found = match source {
        ReleaseSource::Api => api(text, previews),
        ReleaseSource::Feed => feed::releases(text),
        ReleaseSource::Redirect => Release::at(text).into_iter().collect(),
    };
    let highest = found
        .into_iter()
        .filter(|release| previews || !release.is_preview())
        .max_by(|a, b| version::of_tag(&a.tag).cmp(&version::of_tag(&b.tag)));
    match highest {
        None => UpdateCheck::Unreadable,
        Some(release) if is_version_newer(&release.tag, current) => UpdateCheck::Newer { release },
        Some(_) => UpdateCheck::Current,
    }
}

/// Whether the release of `tag`, which an earlier check found, is still one to offer: the app can have
/// been updated since, or no longer be told of previews.
pub fn still_offered(tag: &str, current: &str, previews: bool) -> bool {
    version::of_tag(tag).is_some_and(|found| previews || !found.is_preview())
        && is_version_newer(tag, current)
}

fn api(json: &str, previews: bool) -> Vec<Release> {
    let entries = match serde_json::from_str(json) {
        Ok(Value::Array(entries)) => entries,
        Ok(entry) => vec![entry],
        Err(_) => Vec::new(),
    };
    let set = |entry: &Value, flag: &str| entry[flag].as_bool() == Some(true);
    entries
        .iter()
        .filter(|entry| !set(entry, "draft") && (previews || !set(entry, "prerelease")))
        .filter_map(|entry| {
            let release = Release::at(entry["html_url"].as_str()?)?;
            (entry["tag_name"].as_str()? == release.tag).then_some(release)
        })
        .collect()
}
