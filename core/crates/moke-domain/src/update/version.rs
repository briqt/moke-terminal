// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Compares versions by SemVer 2.0.0, without allocating and whatever the size of the numbers.

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SemVer<'a> {
    major: &'a str,
    minor: &'a str,
    patch: &'a str,
    prerelease: Option<&'a str>,
}

fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_ident_chars(s: &str, allow_hyphen: bool) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || (allow_hyphen && b == b'-'))
}

/// Compare two non-empty ASCII decimal strings numerically without integer width limits.
fn cmp_decimal(a: &str, b: &str) -> Ordering {
    let a_norm = a.trim_start_matches('0');
    let b_norm = b.trim_start_matches('0');
    a_norm
        .len()
        .cmp(&b_norm.len())
        .then_with(|| a_norm.cmp(b_norm))
}

impl<'a> SemVer<'a> {
    /// Reads a version as an app states it: a `v` and build metadata are allowed.
    fn parse(raw: &'a str) -> Option<Self> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        let (version, build) = match body.split_once('+') {
            Some((lhs, rhs)) => (lhs, Some(rhs)),
            None => (body, None),
        };
        if let Some(b) = build
            && (b.is_empty() || !b.split('.').all(|seg| is_ident_chars(seg, true)))
        {
            return None;
        }
        Self::plain(version)
    }

    pub(super) fn is_preview(&self) -> bool {
        self.prerelease.is_some()
    }

    fn plain(version: &'a str) -> Option<Self> {
        let (core, prerelease) = match version.split_once('-') {
            Some((lhs, rhs)) => (lhs, Some(rhs)),
            None => (version, None),
        };
        if let Some(pre) = prerelease
            && (pre.is_empty() || !pre.split('.').all(|seg| is_ident_chars(seg, false)))
        {
            return None;
        }

        let mut nums = core.split('.');
        let major = nums.next()?;
        let minor = nums.next()?;
        let patch = nums.next()?;
        if nums.next().is_some()
            || !is_ascii_digits(major)
            || !is_ascii_digits(minor)
            || !is_ascii_digits(patch)
        {
            return None;
        }

        Some(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }
}

/// The version of a release tag, which is exactly `v` and the version.
pub(super) fn of_tag(tag: &str) -> Option<SemVer<'_>> {
    SemVer::plain(tag.strip_prefix('v')?)
}

impl Ord for SemVer<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp_decimal(self.major, other.major)
            .then_with(|| cmp_decimal(self.minor, other.minor))
            .then_with(|| cmp_decimal(self.patch, other.patch))
            .then_with(|| match (self.prerelease, other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(lp), Some(rp)) => {
                    let mut li = lp.split('.');
                    let mut ri = rp.split('.');
                    loop {
                        match (li.next(), ri.next()) {
                            (None, None) => return Ordering::Equal,
                            (None, Some(_)) => return Ordering::Less,
                            (Some(_), None) => return Ordering::Greater,
                            (Some(l), Some(r)) => {
                                let ord = match (is_ascii_digits(l), is_ascii_digits(r)) {
                                    (true, true) => cmp_decimal(l, r),
                                    (true, false) => Ordering::Less,
                                    (false, true) => Ordering::Greater,
                                    (false, false) => l.cmp(r),
                                };
                                if ord != Ordering::Equal {
                                    return ord;
                                }
                            }
                        }
                    }
                }
            })
    }
}

impl PartialOrd for SemVer<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Whether someone running `current` is told of previews. Their choice counts. Without one, whoever
/// runs a preview gets the next one, and nobody else is bothered with them.
pub fn includes_previews(current: &str, chosen: Option<bool>) -> bool {
    chosen.unwrap_or_else(|| SemVer::parse(current).is_some_and(|version| version.is_preview()))
}

/// Returns `true` when `candidate` is strictly newer than `current` per SemVer 2.0.0.
/// Unparseable version strings never report an update (`false`).
pub fn is_version_newer(candidate: &str, current: &str) -> bool {
    if super::development(current) {
        return false;
    }
    let Some(left) = SemVer::parse(candidate) else {
        return false;
    };
    let Some(right) = SemVer::parse(current) else {
        return false;
    };
    left > right
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_development_build_never_checks_or_offers_an_update() {
        use crate::update::{
            CheckOutcome, CheckStep, DEVELOPMENT_VERSION, check_step, still_offered,
        };
        for current in [
            DEVELOPMENT_VERSION.to_owned(),
            format!("{DEVELOPMENT_VERSION}-review"),
        ] {
            for previews in [true, false] {
                assert_eq!(
                    check_step(&current, previews, &[]),
                    CheckStep::Done {
                        outcome: CheckOutcome::Current
                    }
                );
                assert!(!still_offered("v1.2.3", &current, previews));
            }
        }
        assert!(still_offered("v1.2.3", "1.2.3-rc.98", false));
        assert!(!still_offered("v1.2.3-rc.98", "1.2.3", true));
        assert!(still_offered("v1.2.4-rc.1", "1.2.3", true));
    }

    #[test]
    fn matches_all_update_checker_cases() {
        assert!(is_version_newer("0.1.17", "0.1.16"));
        assert!(!is_version_newer("0.1.16", "0.1.16"));
        assert!(is_version_newer("0.1.17", "0.1.17-rc.1"));
        assert!(!is_version_newer("0.1.17-rc.1", "0.1.17"));
        assert!(is_version_newer("0.1.17-rc.3", "0.1.17-rc.2"));
        assert!(is_version_newer("0.1.17-rc.2", "0.1.17-rc.1"));
        assert!(is_version_newer("0.1.17-beta.11", "0.1.17-beta.2"));
        assert!(is_version_newer("0.1.17-rc.1", "0.1.17-rc"));
        assert!(!is_version_newer("0.1.17-1", "0.1.17-alpha"));
        assert!(!is_version_newer("0.1.16", "0.1.17-rc.1"));
        assert!(!is_version_newer("latest", "0.1.16"));
        assert!(!is_version_newer("0.1.17", "debug"));
        // Huge numbers beyond u64::MAX
        assert!(is_version_newer(
            "1.0.99999999999999999999999999999",
            "1.0.99999999999999999999999999998"
        ));
    }
}
