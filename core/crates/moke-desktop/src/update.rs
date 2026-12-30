// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Update checks for windows that are not written in Rust, as questions and answers in JSON. The
//! window makes the requests, and asks again with what has come of them until it gets no other.
mod download;
mod panel;
pub use download::download;
use moke_domain::update::*;
pub use moke_domain::update::{Arch, Download, PackageKind, PackageTarget, Platform};
use serde_json::{Value, json};

/// Seconds from one automatic check to the next.
const INTERVAL: u64 = 6 * 60 * 60;

/// Answers `check`, `details` and `remembered`. None if the question makes no sense.
pub fn answer(question: &Value, target: PackageTarget) -> Option<Value> {
    let text = |key: &str| question[key].as_str();
    match text("ask")? {
        "install" => download::install(question),
        "package" => download::package(question, target),
        "action" => panel::action(question, target),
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

#[cfg(target_os = "macos")]
/// What to ask next about an update, or what came of it, as JSON. MORE reports
/// the size that is needed. Takes no host and runs on any thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_update(
    question: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
    size: *mut usize,
) -> i32 {
    use crate::protocol::{INVALID, MORE, OK, PANIC};
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        ptr, slice,
    };
    const TARGET: PackageTarget = PackageTarget {
        platform: Platform::MacOs,
        arch: if cfg!(target_arch = "aarch64") {
            Arch::Arm64
        } else {
            Arch::X64
        },
        kind: PackageKind::Dmg,
    };
    catch_unwind(AssertUnwindSafe(|| {
        if question.is_null()
            || size.is_null()
            || len > isize::MAX as usize
            || capacity > isize::MAX as usize
            || (out.is_null() && capacity != 0)
        {
            return INVALID;
        }
        let question = unsafe { slice::from_raw_parts(question, len) };
        let Some(answer) = serde_json::from_slice(question)
            .ok()
            .and_then(|question| answer(&question, TARGET))
        else {
            return INVALID;
        };
        let answer = answer.to_string();
        unsafe { *size = answer.len() };
        if answer.len() > capacity {
            return MORE;
        }
        unsafe { ptr::copy_nonoverlapping(answer.as_ptr(), out, answer.len()) };
        OK
    }))
    .unwrap_or(PANIC)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const X64: PackageTarget = PackageTarget {
        platform: Platform::Windows,
        arch: Arch::X64,
        kind: PackageKind::Exe,
    };
    const PAGE: &str = "https://github.com/briqt/moke-terminal/releases/tag/v1.2.0-rc.2";
    const NOTES: &str = include_str!("../../moke-domain/tests/fixtures/update/release-notes.json");

    fn ask(question: Value) -> Value {
        answer(&question, X64).unwrap()
    }

    #[test]
    fn a_check_goes_on_until_it_has_an_outcome() {
        let check = |replies: Value| {
            ask(json!({"ask":"check","current":"1.2.0-rc.1","previews":true,"replies":replies}))
        };
        let first = check(json!([]));
        assert_eq!(
            first["request"],
            json!({"url":"https://api.github.com/repos/briqt/moke-terminal/releases?per_page=20",
                "userAgent":"moke-terminal","accept":"application/vnd.github+json",
                "limit":4 * 1024 * 1024,"follow":true,"redirects":6})
        );
        let refused = json!({"status":403,"text":""});
        let second = check(json!([refused]));
        assert_eq!(
            second["request"]["url"],
            "https://github.com/briqt/moke-terminal/releases.atom"
        );
        assert_eq!(second["request"]["accept"], Value::Null);
        assert_eq!(
            check(json!([refused, {"missing":"timeout"}])),
            json!({"state":"failed","reason":"limited"})
        );
        let list = json!([{"tag_name":"v1.2.0-rc.2","html_url":PAGE}]).to_string();
        assert_eq!(
            check(json!([{"status":200,"text":list}])),
            json!({"state":"newer","tag":"v1.2.0-rc.2","page":PAGE})
        );
        // Each failure has its own sentence.
        for (reply, reason) in [
            (json!({"missing":"tlsUnavailable"}), "tlsUnavailable"),
            (json!({"missing":"timeout"}), "timeout"),
            (json!({"missing":"certificate"}), "certificate"),
            (json!({"missing":"network"}), "network"),
            (json!({"missing":"later"}), "unreadable"),
            (json!({"status":404,"text":""}), "none"),
            (json!({"status":500,"text":""}), "server"),
        ] {
            let failed = json!({"state":"failed","reason":reason});
            assert_eq!(check(json!([reply])), failed);
        }
        for reason in [
            "limited",
            "timeout",
            "certificate",
            "network",
            "unreadable",
            "none",
            "server",
        ] {
            let own = crate::message::text(&format!("update.{reason}"), false);
            assert_ne!(own, crate::message::text(reason, false), "{reason}");
            assert!(own.is_some(), "{reason}");
        }
    }

    #[test]
    fn details_hold_what_could_be_read() {
        let details = |language: &str, replies: Value| {
            ask(json!({"ask":"details","tag":"v1.2.0-rc.2","language":language,"replies":replies}))
        };
        assert!(details("zh", json!([]))["request"].is_object());
        let name = "moke-terminal-v1.2.0-rc.2-windows-x64-setup.exe";
        let release = |names: &[&str]| {
            let assets: Vec<_> = names
                .iter()
                .map(|name| json!({"name":name,"size":30_000_000}))
                .collect();
            json!({"status":200,"text":json!({"assets":assets}).to_string()})
        };
        let whole = release(&[name, "release-notes.json"]);
        let known = details("zh", json!([whole]));
        assert_eq!(
            (&known["package"], &known["bytes"]),
            (&json!(true), &json!(30_000_000))
        );
        assert!(known["request"].is_object());
        let notes = json!({"status":200,"text":NOTES});
        for (language, title) in [("zh", "新增"), ("en", "Added")] {
            let all = details(language, json!([whole, notes]));
            assert_eq!(all["request"], Value::Null);
            assert_eq!(all["bytes"], 30_000_000);
            assert_eq!(all["notes"]["changes"][0]["title"], title);
            assert!(all["notes"]["summary"][0].is_string());
        }
        // Without notes there is nothing more to ask for, and without a list they may still be there.
        assert_eq!(
            details("en", json!([release(&[name])])),
            json!({"package":true,"bytes":30_000_000})
        );
        assert_eq!(
            details("en", json!([release(&["other.exe"])])),
            json!({"package":false,"bytes":0})
        );
        let refused = json!({"status":403,"text":""});
        assert!(details("en", json!([refused]))["request"].is_object());
        let late = details("en", json!([refused, notes]));
        assert!(late["notes"].is_object() && late["package"].is_null());
        assert_eq!(
            details("en", json!([refused, {"missing":"network"}])),
            json!({})
        );
    }

    #[test]
    fn what_was_found_counts_until_it_is_installed() {
        let remembered = |tag: &str, current: &str, at: u64, now: u64| {
            ask(
                json!({"ask":"remembered","tag":tag,"current":current,"previews":null,
                "at":at,"now":now}),
            )
        };
        let found = remembered("v1.2.0-rc.2", "1.2.0-rc.1", 100_000, 100_000 + INTERVAL - 1);
        assert_eq!(
            found,
            json!({"state":"newer","tag":"v1.2.0-rc.2","page":PAGE,"previews":true,"due":false})
        );
        for (tag, current) in [
            ("v1.2.0-rc.2", "1.2.0-rc.2"),
            ("v1.2.0-rc.2", "1.2.0"),
            // A preview, seen before a stable version was installed.
            ("v1.2.0-rc.2", "1.1.0"),
            ("", "1.0.0"),
            ("v9.0.0/../../../other", "1.0.0"),
        ] {
            assert_eq!(remembered(tag, current, 0, 0)["state"], "current", "{tag}");
        }
        assert_eq!(remembered("", "1.0.0", 0, INTERVAL)["due"], true);
        assert_eq!(remembered("", "1.0.0", 100_000, 99_000)["due"], true);
    }

    #[test]
    fn previews_count_by_choice_or_else_by_what_runs() {
        for (current, chosen, previews) in [
            ("1.2.0-rc.1", Value::Null, true),
            ("1.2.0", Value::Null, false),
            ("1.2.0-rc.1", false.into(), false),
            ("1.2.0", true.into(), true),
        ] {
            let known = ask(json!({"ask":"remembered","tag":"","current":current,
                "previews":chosen,"at":0,"now":0}));
            assert_eq!(known["previews"], previews, "{current} {chosen}");
            let first =
                ask(json!({"ask":"check","current":current,"previews":chosen,"replies":[]}));
            let url = first["request"]["url"].as_str().unwrap();
            assert_eq!(url.ends_with("/latest"), !previews, "{current} {chosen}");
        }
    }

    #[test]
    fn a_question_without_sense_has_no_answer() {
        for question in [
            json!({}),
            json!({"ask":"other"}),
            json!({"ask":"check","current":"1.0.0","previews":true}),
            json!({"ask":"check","current":"1.0.0","previews":"yes","replies":[]}),
            json!({"ask":"check","current":"1.0.0","previews":true,"replies":[{}]}),
            json!({"ask":"check","current":"1.0.0","previews":true,"replies":[{"status":99_999,"text":""}]}),
            json!({"ask":"details","tag":"nightly","language":"en","replies":[]}),
        ] {
            assert_eq!(answer(&question, X64), None, "{question}");
        }
    }
}
