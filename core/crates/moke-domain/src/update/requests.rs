// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What there is to ask about releases, and in which order. The apps make the requests, which say
//! nothing about who asks.

use super::*;

/// A GET request with the headers that go along with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateRequest {
    pub url: String,
    pub user_agent: String,
    pub accept: Option<String>,
    /// The most bytes to read of the body.
    pub limit: u64,
    /// Whether to follow redirects. If not, where one leads to is what the request is for.
    pub follow: bool,
}

/// What came of a [`UpdateRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateReply {
    /// The body, or the whole address that a redirect leads to if it was not to be followed. Empty
    /// when there is none, and for a body that is too long or not UTF-8.
    Answer {
        status: u16,
        text: String,
    },
    Missing {
        reason: NoAnswer,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    Timeout,
    /// The server could not prove who it is.
    Certificate,
    Network,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckStep {
    Ask { request: UpdateRequest },
    Done { outcome: CheckOutcome },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    /// Nothing newer than the running version.
    Current,
    Newer {
        release: Release,
    },
    Failed {
        reason: CheckFailure,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckFailure {
    /// Nothing is published yet.
    NoReleases,
    Server {
        status: u16,
    },
    Unreadable,
    Timeout,
    Certificate,
    Network,
}

/// Goes on with the check for something newer than `current`. `replies` holds what has come of the
/// requests so far, none at first.
pub fn check_step(current: &str, previews: bool, replies: &[UpdateReply]) -> CheckStep {
    if development(current) {
        return CheckStep::Done {
            outcome: CheckOutcome::Current,
        };
    }
    let ask = |request| CheckStep::Ask { request };
    let outcome = match replies.first() {
        // By definition the latest release is never a preview.
        None if previews => return ask(api("?per_page=20")),
        None => return ask(api("/latest")),
        Some(UpdateReply::Missing { reason }) => failed(match reason {
            NoAnswer::Timeout => CheckFailure::Timeout,
            NoAnswer::Certificate => CheckFailure::Certificate,
            NoAnswer::Network => CheckFailure::Network,
            NoAnswer::Other => CheckFailure::Unreadable,
        }),
        Some(UpdateReply::Answer { status, text }) => match *status {
            200..=299 => {
                let check = check_releases(ReleaseSource::Api, text, current, previews);
                found(check, CheckFailure::Unreadable)
            }
            404 => failed(CheckFailure::NoReleases),
            // The interface counts the requests of everyone behind one address. The website stands
            // in for it. When that does not help either, the refusal is what there is to say.
            status @ (403 | 429) => match &replies[1..] {
                [] => return ask(website(previews)),
                // A repository that has moved first leads to the same page under its new address.
                [
                    UpdateReply::Answer {
                        status: 300..=399,
                        text,
                    },
                ] if !previews && in_releases(text) == Some("latest") => {
                    return ask(request(text.clone(), None, LIMIT, false));
                }
                [.., reply] => found(
                    from_website(reply, current, previews),
                    CheckFailure::Server { status },
                ),
            },
            status => failed(CheckFailure::Server { status }),
        },
    };
    CheckStep::Done { outcome }
}

fn from_website(reply: &UpdateReply, current: &str, previews: bool) -> UpdateCheck {
    match reply {
        UpdateReply::Answer {
            status: 200..=299,
            text,
        } if previews => check_releases(ReleaseSource::Feed, text, current, true),
        UpdateReply::Answer {
            status: 300..=399,
            text,
        } if !previews => check_releases(ReleaseSource::Redirect, text, current, false),
        _ => UpdateCheck::Unreadable,
    }
}

fn failed(reason: CheckFailure) -> CheckOutcome {
    CheckOutcome::Failed { reason }
}

fn found(check: UpdateCheck, otherwise: CheckFailure) -> CheckOutcome {
    match check {
        UpdateCheck::Current => CheckOutcome::Current,
        UpdateCheck::Newer { release } => CheckOutcome::Newer { release },
        UpdateCheck::Unreadable => failed(otherwise),
    }
}

/// Asks for what [`release_contents`] reads. None if the tag is not a version.
pub fn contents_request(tag: &str) -> Option<UpdateRequest> {
    version::of_tag(tag)?;
    Some(api(&format!("/tags/{tag}")))
}

/// Asks for what [`release_notes`] reads. None if the tag is not a version, or if the release is
/// known to have no notes. They can be there when its contents could not be read.
pub fn notes_request(tag: &str, contents: Option<ReleaseContents>) -> Option<UpdateRequest> {
    if contents.is_some_and(|contents| !contents.has_notes) {
        return None;
    }
    let url = files::notes_url(tag)?;
    Some(request(url, None, notes::LIMIT, true))
}

fn api(path: &str) -> UpdateRequest {
    let accept = "application/vnd.github+json";
    let project = REPOSITORY.strip_prefix("https://github.com/").unwrap();
    request(
        format!("https://api.github.com/repos/{project}/releases{path}"),
        Some(accept),
        LIMIT,
        true,
    )
}

fn website(previews: bool) -> UpdateRequest {
    if previews {
        request(format!("{REPOSITORY}/releases.atom"), None, LIMIT, true)
    } else {
        request(format!("{REPOSITORY}/releases/latest"), None, LIMIT, false)
    }
}

pub(super) fn request(url: String, accept: Option<&str>, limit: usize, follow: bool) -> UpdateRequest {
    UpdateRequest {
        url,
        user_agent: "moke-terminal".into(),
        accept: accept.map(Into::into),
        limit: limit as u64,
        follow,
    }
}
