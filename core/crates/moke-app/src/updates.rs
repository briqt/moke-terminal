// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_domain::update::*;
use serde_json::{Value, json};

/// Seconds from one automatic check to the next.
pub const INTERVAL: u64 = 6 * 60 * 60;

/// Answers `check`, `details` and `remembered`. None if the question makes no sense.
pub fn answer(question: &Value, target: PackageTarget) -> Option<Value> {
    let text = |key: &str| question[key].as_str();
    match text("ask")? {
        "package" => package(question, target),
        "check" => {
            if question["replies"]
                .as_array()?
                .iter()
                .any(|r| r["missing"] == "tlsUnavailable")
            {
                return Some(json!({"state":"failed","reason":"tlsUnavailable"}));
            }
            let current = text("current")?;
            let previews = includes_previews(current, chosen(question)?);
            let step = check_step(current, previews, &replies(question)?);
            Some(match step {
                CheckStep::Ask { request } => json!({"request": wire(request)}),
                CheckStep::Done { outcome } => checked(outcome),
            })
        }
        "details" => details(text("tag")?, text("language")?, &replies(question)?, target),
        // What an earlier run found, whether it is time to look again, and whether previews count.
        "remembered" => {
            let (at, now) = (question["at"].as_u64()?, question["now"].as_u64()?);
            let (tag, current) = (text("tag")?, text("current")?);
            let previews = includes_previews(current, chosen(question)?);
            let mut found = if still_offered(tag, current, previews) {
                let page = format!("{REPOSITORY}/releases/tag/{tag}");
                let tag = tag.into();
                checked(CheckOutcome::Newer {
                    release: Release { tag, page },
                })
            } else {
                json!({"state": "current"})
            };
            found["previews"] = previews.into();
            // A clock that was set back does not put it off.
            found["due"] = (now < at || now - at >= INTERVAL).into();
            Some(found)
        }
        _ => None,
    }
}

/// What was chosen about previews, null as long as nothing was.
fn chosen(question: &Value) -> Option<Option<bool>> {
    match &question["previews"] {
        Value::Null => Some(None),
        chosen => chosen.as_bool().map(Some),
    }
}

fn checked(outcome: CheckOutcome) -> Value {
    let failed = |reason: &str| json!({"state": "failed", "reason": reason});
    match outcome {
        CheckOutcome::Current => json!({"state": "current"}),
        CheckOutcome::Newer { release } => {
            json!({"state": "newer", "tag": release.tag, "page": release.page})
        }
        CheckOutcome::Failed { reason } => match reason {
            CheckFailure::NoReleases => failed("none"),
            CheckFailure::Server { status: 403 | 429 } => failed("limited"),
            CheckFailure::Server { .. } => failed("server"),
            CheckFailure::Unreadable => failed("unreadable"),
            CheckFailure::Timeout => failed("timeout"),
            CheckFailure::Certificate => failed("certificate"),
            CheckFailure::Network => failed("network"),
        },
    }
}

/// What the panel can say about a release. Each part is left out when it could not be read. The size
/// comes with the request for the notes.
fn details(
    tag: &str,
    language: &str,
    replies: &[UpdateReply],
    target: PackageTarget,
) -> Option<Value> {
    let request = contents_request(tag)?;
    let Some(first) = replies.first() else {
        return Some(json!({"request": wire(request)}));
    };
    let contents = body(first).and_then(|text| release_contents(text, tag, target));
    let mut known = json!({});
    if let Some(contents) = contents {
        if target.platform == Platform::Linux && contents.package_bytes.is_some() {
            known["download"] = release_files(tag, target)?.package_url.into();
        }
        known["package"] = contents.package_bytes.is_some().into();
        known["bytes"] = contents.package_bytes.unwrap_or(0).into();
    }
    match (notes_request(tag, contents), replies.get(1)) {
        (Some(request), None) => known["request"] = wire(request),
        (Some(_), Some(second)) => {
            if let Some(notes) =
                body(second).and_then(|text| release_notes(text, tag, target.platform, language))
            {
                let group = |c: &ReleaseChanges| json!({"title": c.title, "items": c.items});
                known["notes"] = json!({"summary": notes.summary,
                    "changes": notes.changes.iter().map(group).collect::<Vec<_>>()});
            }
        }
        (None, _) => (),
    }
    Some(known)
}

fn body(reply: &UpdateReply) -> Option<&str> {
    match reply {
        UpdateReply::Answer {
            status: 200..=299,
            text,
        } => Some(text),
        _ => None,
    }
}

fn wire(request: UpdateRequest) -> Value {
    json!({"url": request.url, "userAgent": request.user_agent, "accept": request.accept,
        "limit": request.limit, "follow": request.follow, "redirects": if request.follow { 6 } else { 0 }})
}

fn replies(question: &Value) -> Option<Vec<UpdateReply>> {
    let read = |reply: &Value| {
        if let Some(reason) = reply["missing"].as_str() {
            let reason = match reason {
                "timeout" => NoAnswer::Timeout,
                "certificate" => NoAnswer::Certificate,
                "network" => NoAnswer::Network,
                _ => NoAnswer::Other,
            };
            return Some(UpdateReply::Missing { reason });
        }
        Some(UpdateReply::Answer {
            status: reply["status"].as_u64()?.try_into().ok()?,
            text: reply["text"].as_str()?.into(),
        })
    };
    question["replies"].as_array()?.iter().map(read).collect()
}

fn package(q: &Value, target: PackageTarget) -> Option<Value> {
    let tag = q["tag"].as_str()?;
    let requests = manifest_requests(tag)?;
    let answers = replies(q)?;
    if answers.iter().any(|reply| body(reply).is_none()) {
        return Some(json!({}));
    }
    if let Some(request) = requests.get(answers.len()) {
        return Some(json!({"request":wire(request.clone())}));
    }
    let Some(package) = verified(q, target) else {
        return Some(json!({}));
    };
    Some(json!({"file":package.file.package, "transfer":wire(package.request())}))
}

fn verified(q: &Value, target: PackageTarget) -> Option<SignedPackage> {
    let answers = replies(q)?;
    let [manifest, signature] = answers.as_slice() else {
        return None;
    };
    signed_package(
        body(manifest)?.as_bytes(),
        body(signature)?,
        q["tag"].as_str()?,
        q["current"].as_str()?,
        target,
        moke_ssh::keys::verify_ed25519,
    )
}

/// Begin a transfer or a fresh verification of a cached file. Keep the signed evidence in
/// memory and never take a byte count or digest from mutable settings or cache metadata.
pub fn download(q: &Value, target: PackageTarget) -> Option<Download> {
    Some(Download::new(&verified(q, target)?))
}
