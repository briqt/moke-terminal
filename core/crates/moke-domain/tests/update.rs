// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeSet;

use moke_domain::update::*;
use serde_json::{Value, json};

fn api_url() -> String {
    format!("{REPOSITORY}/releases").replace("github.com/", "api.github.com/repos/")
}

const TAG: &str = "v1.2.0-rc.2";

fn page(tag: &str) -> String {
    format!("{REPOSITORY}/releases/tag/{tag}")
}

fn newer(tag: &str) -> UpdateCheck {
    UpdateCheck::Newer {
        release: Release {
            tag: tag.into(),
            page: page(tag),
        },
    }
}

fn entry(tag: &str) -> Value {
    json!({"tag_name": tag, "html_url": page(tag), "prerelease": tag.contains('-'), "draft": false})
}

fn with(mut entry: Value, key: &str, value: Value) -> Value {
    entry[key] = value;
    entry
}

fn api(entries: impl Into<Value>, current: &str, previews: bool) -> UpdateCheck {
    let text = entries.into().to_string();
    check_releases(ReleaseSource::Api, &text, current, previews)
}

#[test]
fn a_list_offers_the_highest_version_of_the_chosen_kind() {
    // An older version published late comes first in the list.
    let list = vec![
        entry("v1.0.1"),
        entry("v1.2.0-rc.1"),
        entry("v1.2.0-rc.10"),
        entry("v1.2.0-rc.9"),
        entry("v1.1.0"),
        entry("v1.0.2"),
        with(entry("v3.0.0"), "draft", true.into()),
    ];
    assert_eq!(api(list.clone(), "1.0.2", false), newer("v1.1.0"));
    assert_eq!(api(list.clone(), "1.0.2", true), newer("v1.2.0-rc.10"));
    assert_eq!(api(list.clone(), "1.1.0", false), UpdateCheck::Current);
    // A preview is not taken back to the stable version before it.
    assert_eq!(api(list, "1.2.0-rc.4", false), UpdateCheck::Current);
    let released = vec![entry("v1.2.0"), entry("v1.2.0-rc.10")];
    assert_eq!(api(released, "1.2.0-rc.10", true), newer("v1.2.0"));
}

#[test]
fn whoever_runs_a_preview_is_told_of_the_next_unless_they_chose() {
    for (current, by_default) in [
        ("1.2.0-rc.1", true),
        ("v1.2.0-beta", true),
        ("1.2.0-rc.1+build-7", true),
        ("1.2.0", false),
        ("1.2.0+build-7", false),
        // Not a version that could be compared with any.
        ("1.2.0-rc.1-review", false),
        ("", false),
    ] {
        assert_eq!(includes_previews(current, None), by_default, "{current}");
        assert!(includes_previews(current, Some(true)), "{current}");
        assert!(!includes_previews(current, Some(false)), "{current}");
    }
}

#[test]
fn a_release_found_before_is_offered_as_long_as_it_would_be_found() {
    assert!(still_offered("v1.2.0", "1.2.0-rc.4", false));
    assert!(still_offered("v1.2.0-rc.5", "1.2.0-rc.4", true));
    // Installed by now, or another one that is newer.
    assert!(!still_offered("v1.2.0-rc.5", "1.2.0-rc.5", true));
    assert!(!still_offered("v1.2.0-rc.5", "1.2.0", true));
    // From the time before a stable version was installed.
    assert!(!still_offered("v1.3.0-rc.1", "1.2.0", false));
    for tag in ["", "1.3.0", "nightly", "v1.3.0/../v2.0.0"] {
        assert!(!still_offered(tag, "1.2.0", true), "{tag}");
    }
}

#[test]
fn a_single_release_is_read_like_a_list() {
    assert_eq!(api(entry("v1.1.0"), "1.0.0", false), newer("v1.1.0"));
    assert_eq!(api(entry("v1.1.0"), "1.1.0", false), UpdateCheck::Current);
}

#[test]
fn either_the_flag_or_the_version_makes_a_preview() {
    for preview in [
        with(entry("v2.0.0"), "prerelease", true.into()),
        with(entry("v2.0.0-rc.1"), "prerelease", false.into()),
    ] {
        let list = vec![preview.clone(), entry("v1.1.0")];
        assert_eq!(api(list.clone(), "1.0.0", false), newer("v1.1.0"));
        let tag = preview["tag_name"].as_str().unwrap();
        assert_eq!(api(list, "1.0.0", true), newer(tag));
    }
}

#[test]
fn only_pages_of_versions_are_read() {
    let strange = [
        entry("nightly"),
        entry("v2.0"),
        entry("V2.0.0"),
        entry("vv2.0.0"),
        entry("2.0.0"),
        entry("v2.0.0+build"),
        entry("v2.0.0/files"),
        entry(" v2.0.0"),
        with(entry("v2.0.0"), "tag_name", "v2.0.1".into()),
        with(
            entry("v2.0.0"),
            "html_url",
            "https://example.invalid/releases/tag/v2.0.0".into(),
        ),
        with(entry("v2.0.0"), "html_url", Value::Null),
        json!("v2.0.0"),
        Value::Null,
    ];
    for one in &strange {
        assert_eq!(
            api(one.clone(), "1.0.0", true),
            UpdateCheck::Unreadable,
            "{one}"
        );
    }
    let mut list = strange.to_vec();
    list.push(entry("v1.1.0"));
    assert_eq!(api(list, "1.0.0", true), newer("v1.1.0"));
}

#[test]
fn nothing_to_choose_from_is_not_up_to_date() {
    assert_eq!(api(json!([]), "1.0.0", true), UpdateCheck::Unreadable);
    assert_eq!(
        api(vec![entry("v1.1.0-rc.1")], "1.0.0", false),
        UpdateCheck::Unreadable
    );
    let draft = with(entry("v1.1.0"), "draft", true.into());
    assert_eq!(api(draft, "1.0.0", false), UpdateCheck::Unreadable);
    for text in ["", "{", "[]x", "<html/>"] {
        let found = check_releases(ReleaseSource::Api, text, "1.0.0", false);
        assert_eq!(found, UpdateCheck::Unreadable, "{text}");
    }
}

#[test]
fn a_redirect_names_the_latest_stable_release() {
    let check =
        |url: &str, previews| check_releases(ReleaseSource::Redirect, url, "1.0.0", previews);
    assert_eq!(check(&page("v1.1.0"), false), newer("v1.1.0"));
    assert_eq!(check(&page("v1.0.0"), false), UpdateCheck::Current);
    for url in [
        &page("v1.1.0-rc.1"),
        &page("v1.1.0?other"),
        &page("v1.1.0#other"),
        &page("v1.1.0/"),
        "https://github.com.invalid/mokelabs/moke-terminal/releases/tag/v1.1.0",
        "https://github.com/moke-terminal/releases/tag/v1.1.0",
        "https://github.com/briqt//releases/tag/v1.1.0",
        "https://github.com/mokelabs/moke-terminal/tree/releases/tag/v1.1.0",
        "https://github.com/briqt/moke?/releases/tag/v1.1.0",
        "http://github.com/mokelabs/moke-terminal/releases/tag/v1.1.0",
        &format!("{REPOSITORY}/releases"),
        "",
    ] {
        assert_eq!(check(url, false), UpdateCheck::Unreadable, "{url}");
    }
}

fn atom(entries: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/" xml:lang="en-US">
  <link type="text/html" rel="alternate" href="{REPOSITORY}/releases"/>
  <title>Release notes from moke-terminal</title>
{entries}
</feed>
"#
    )
}

fn atom_entry(tag: &str, title: &str) -> String {
    format!(
        r#"  <entry>
    <id>tag:github.com,2008:Repository/1/{tag}</id>
    <link rel="alternate" type="text/html" href="{REPOSITORY}/releases/tag/{tag}"/>
    <title>{title}</title>
    <content type="html">&lt;h2&gt;What&#39;s new&lt;/h2&gt; a &amp;gt; b</content>
    <author><name>briqt</name></author>
    <media:thumbnail height="30" width="30" url="https://example.invalid/?s=60&amp;v=4"/>
  </entry>
"#
    )
}

fn feed(xml: &str) -> UpdateCheck {
    check_releases(ReleaseSource::Feed, xml, "1.0.0", true)
}

#[test]
fn a_feed_offers_the_highest_published_version() {
    let entries = [
        atom_entry("v1.1.0", "Moke Terminal v1.1.0"),
        atom_entry("v1.2.0-rc.2", "Moke Terminal v1.2.0-rc.2"),
        atom_entry("v1.2.0-rc.1", "Moke Terminal v1.2.0-rc.1"),
        // A tag without a release carries nothing but its own name.
        atom_entry("v2.0.0", "v2.0.0"),
        atom_entry("v2.0.1", "\n  v2.0.1  "),
        atom_entry("v2.0.2", ""),
        atom_entry("v2.0.3", "&#118;2.0&#x2e;3"),
        atom_entry("nightly", "Nightly"),
    ];
    assert_eq!(feed(&atom(&entries.concat())), newer("v1.2.0-rc.2"));
    assert_eq!(feed(&atom("")), UpdateCheck::Unreadable);
}

#[test]
fn only_the_alternate_link_of_an_entry_counts() {
    let title = "<title>Moke Terminal</title>";
    let link = |attributes: &str| atom(&format!("<entry>{title}<link {attributes}/></entry>"));
    let (href, other) = (page("v1.1.0"), page("v9.0.0"));
    // In either quotes, in any order, with a > inside and with references.
    for attributes in [
        format!("rel='alternate' href='{href}'"),
        format!("href = \"{href}\"\n rel = \"alternate\" title=\"a > b\""),
        format!(
            "rel=\"alternate\" href=\"{}\"",
            href.replace('/', "&#x2F;").replace('-', "&#45;")
        ),
    ] {
        assert_eq!(feed(&link(&attributes)), newer("v1.1.0"), "{attributes}");
    }
    for attributes in [
        format!("rel=\"self\" href=\"{other}\""),
        format!("href=\"{other}\""),
        "rel=\"alternate\"".into(),
        "rel=\"alternate\" href=\"https://example.invalid/releases/tag/v9.0.0\"".into(),
    ] {
        assert_eq!(
            feed(&link(&attributes)),
            UpdateCheck::Unreadable,
            "{attributes}"
        );
    }
    // Not the entry's own link and title.
    let alternate = format!("<link rel=\"alternate\" href=\"{other}\"/>");
    for inside in [
        format!("<entry><source>{title}{alternate}</source></entry>"),
        format!("<entry>{title}<!-- {alternate} --></entry>"),
        format!("<entry>{title}<content><![CDATA[{alternate}]]></content></entry>"),
        format!("<entry>{title}<media:link rel=\"alternate\" href=\"{other}\"/></entry>"),
        format!("{title}{alternate}"),
    ] {
        assert_eq!(feed(&atom(&inside)), UpdateCheck::Unreadable, "{inside}");
    }
}

#[test]
fn a_feed_that_is_not_whole_is_not_read() {
    let whole = atom(&atom_entry("v1.1.0", "Moke Terminal v1.1.0"));
    assert_eq!(feed(&whole), newer("v1.1.0"));
    // The part that is missing may have held a later version.
    let end = whole.trim_end().len();
    for (cut, _) in whole.char_indices().filter(|(at, _)| *at < end) {
        assert_eq!(feed(&whole[..cut]), UpdateCheck::Unreadable, "{cut}");
    }
    let long = whole.replace("Moke Terminal", &"x".repeat(4 * 1024 * 1024));
    let doctype = whole.replacen("<feed", "<!DOCTYPE feed [<!ENTITY a \"b\">]><feed", 1);
    for bad in [
        long,
        doctype,
        whole.replace("http://www.w3.org/2005/Atom", "http://example.invalid"),
        whole.replace("</name>", "</other>"),
        whole.replace("Moke Terminal", "&unknown;"),
        whole.replace("Moke Terminal", "&#x110000;"),
        whole.replace("rel=\"alternate\"", "rel=alternate"),
        format!("{whole}<feed/>"),
        "<html/>".into(),
        "text".into(),
        String::new(),
    ] {
        let start: String = bad.chars().take(80).collect();
        assert_eq!(feed(&bad), UpdateCheck::Unreadable, "{start}");
    }
}

#[test]
fn an_entry_never_takes_over_the_link_or_title_of_another() {
    // The first is a tag without a release, so only the second may be offered.
    let two = atom(&[atom_entry("v2.0.0", "v2.0.0"), atom_entry("v1.1.0", "Moke")].concat());
    for name in ["entry", "title", "content"] {
        let spaced = two.replace(&format!("</{name}>"), &format!("</{name} \n>"));
        assert_eq!(feed(&spaced), newer("v1.1.0"), "{name}");
    }
    // Each of these runs on into what follows it.
    for broken in [
        "<x a=\"1\" <y>",
        "<x <y>",
        "<x a=\"1>",
        "<x a>",
        "<x a='1' b>",
        "<x / a=\"1\">",
        "<x=\"1\">",
        "< x>",
        "<>",
        "<></>",
    ] {
        for before in ["<title>v2.0.0", "</title>", "<content"] {
            let bad = two.replacen(before, &format!("{broken}{before}"), 1);
            assert_eq!(feed(&bad), UpdateCheck::Unreadable, "{broken} {before}");
            // Also where the broken element seems to be closed.
            let bad = bad.replacen("</entry>", "</x></entry>", 1);
            assert_eq!(
                feed(&bad),
                UpdateCheck::Unreadable,
                "{broken} {before} </x>"
            );
        }
    }
    // The quote ends in the next title, and every element that is left is closed.
    let runaway = format!(
        r#"<entry><link rel="alternate" href="{}"/><title>v2.0.0<x a="1></title></entry>
<entry><link rel='alternate' href='{}'/><title>"></x>Moke</title></entry>"#,
        page("v2.0.0"),
        page("v1.1.0")
    );
    assert_eq!(feed(&atom(&runaway)), UpdateCheck::Unreadable);
}

#[test]
fn only_so_much_is_read() {
    let limit = 4 * 1024 * 1024;
    let padded = |text: &str, length: usize| format!("{text}{}", " ".repeat(length - text.len()));
    let release = entry("v1.1.0").to_string();
    let xml = atom(&atom_entry("v1.1.0", "Moke Terminal v1.1.0"));
    for (source, text) in [(ReleaseSource::Api, &release), (ReleaseSource::Feed, &xml)] {
        let check = |length| check_releases(source, &padded(text, length), "1.0.0", true);
        assert_eq!(check(limit), newer("v1.1.0"));
        assert_eq!(check(limit + 1), UpdateCheck::Unreadable);
    }
    let contents = |length| release_contents(&padded(&release, length), "v1.1.0", APK);
    assert!(contents(limit).is_some());
    assert_eq!(contents(limit + 1), None);
}

/// Written by scripts/release-metadata.py --json from a sample changelog with every kind of change.
const NOTES: &str = include_str!("fixtures/update/release-notes.json");

const PLATFORMS: [(&str, Platform); 4] = [
    ("android", Platform::Android),
    ("windows", Platform::Windows),
    ("macos", Platform::MacOs),
    ("linux", Platform::Linux),
];

#[test]
fn packages_are_named_as_the_release_script_names_them() {
    let notes: Value = serde_json::from_str(NOTES).unwrap();
    let platforms = notes["platforms"].as_object().unwrap();
    assert_eq!(platforms.len(), PLATFORMS.len());
    let listed: BTreeSet<_> = platforms
        .iter()
        .flat_map(|(platform, part)| {
            part["files"].as_array().unwrap().iter().map(|file| {
                let text = |key: &str| file[key].as_str().unwrap().to_owned();
                (platform.clone(), text("arch"), text("kind"), text("name"))
            })
        })
        .collect();
    let mut named = BTreeSet::new();
    for (key, platform) in PLATFORMS {
        for (arch_key, arch) in [("x64", Arch::X64), ("arm64", Arch::Arm64)] {
            for (kind_key, kind) in [
                ("apk", PackageKind::Apk),
                ("exe", PackageKind::Exe),
                ("dmg", PackageKind::Dmg),
                ("deb", PackageKind::Deb),
                ("rpm", PackageKind::Rpm),
            ] {
                let target = PackageTarget {
                    platform,
                    arch,
                    kind,
                };
                if let Some(files) = release_files(TAG, target) {
                    assert_eq!(
                        files.package_url,
                        format!("{REPOSITORY}/releases/download/{TAG}/{}", files.package)
                    );
                    named.insert((key.into(), arch_key.into(), kind_key.into(), files.package));
                }
            }
        }
    }
    assert_eq!(named, listed);
}

const APK: PackageTarget = PackageTarget {
    platform: Platform::Android,
    arch: Arch::Arm64,
    kind: PackageKind::Apk,
};

#[test]
fn addresses_are_only_made_for_versions() {
    let files = release_files("v0.3.0", APK).unwrap();
    assert_eq!(files.package, "moke-terminal-v0.3.0.apk");
    let contents = contents_request("v0.3.0").unwrap();
    assert_eq!(contents.url, format!("{}/tags/v0.3.0", api_url()));
    assert_eq!((contents.limit, contents.follow), (4 * 1024 * 1024, true));
    let notes = notes_request("v0.3.0", None).unwrap();
    assert_eq!(
        notes.url,
        format!("{REPOSITORY}/releases/download/v0.3.0/release-notes.json")
    );
    assert_eq!((notes.limit, notes.follow), (128 * 1024, true));
    for tag in ["", "nightly", "0.3.0", "v0.3.0/../v0.2.0", "v0.3.0?a"] {
        assert_eq!(release_files(tag, APK), None, "{tag}");
        assert_eq!(contents_request(tag), None, "{tag}");
        assert_eq!(notes_request(tag, None), None, "{tag}");
    }
}

#[test]
fn notes_are_not_asked_for_where_there_are_none() {
    let asked = |has_notes| {
        let contents = ReleaseContents {
            package_bytes: None,
            has_notes,
        };
        notes_request(TAG, Some(contents))
    };
    assert_eq!(asked(false), None);
    assert_eq!(asked(true), notes_request(TAG, None));
}

fn answer(status: u16, text: impl Into<String>) -> UpdateReply {
    UpdateReply::Answer {
        status,
        text: text.into(),
    }
}

fn asks(previews: bool, replies: &[UpdateReply]) -> UpdateRequest {
    match check_step("1.0.0", previews, replies) {
        CheckStep::Ask { request } => request,
        done => panic!("{done:?}"),
    }
}

fn outcome(previews: bool, replies: &[UpdateReply]) -> CheckOutcome {
    match check_step("1.0.0", previews, replies) {
        CheckStep::Done { outcome } => outcome,
        ask => panic!("{ask:?}"),
    }
}

fn failed(reason: CheckFailure) -> CheckOutcome {
    CheckOutcome::Failed { reason }
}

fn offered(tag: &str) -> CheckOutcome {
    CheckOutcome::Newer {
        release: Release {
            tag: tag.into(),
            page: page(tag),
        },
    }
}

#[test]
fn a_check_asks_the_interface_first() {
    let accept = Some("application/vnd.github+json".into());
    for (previews, path) in [(false, "/latest"), (true, "?per_page=20")] {
        let request = asks(previews, &[]);
        assert_eq!(request.url, format!("{}{path}", api_url()));
        assert_eq!((request.limit, request.follow), (4 * 1024 * 1024, true));
        assert_eq!(
            (request.user_agent.as_str(), &request.accept),
            ("moke-terminal", &accept)
        );
        let list = json!([entry("v1.1.0"), entry("v1.2.0-rc.1")]).to_string();
        let newest = if previews { "v1.2.0-rc.1" } else { "v1.1.0" };
        assert_eq!(outcome(previews, &[answer(200, list)]), offered(newest));
        // Time can run out just after the answer has come.
        let late = UpdateReply::Missing {
            reason: NoAnswer::Timeout,
        };
        let list = entry("v1.1.0").to_string();
        assert_eq!(
            outcome(previews, &[answer(200, list), late]),
            offered("v1.1.0")
        );
        let same = entry("v1.0.0").to_string();
        assert_eq!(
            outcome(previews, &[answer(200, same)]),
            CheckOutcome::Current
        );
    }
}

#[test]
fn only_a_refusal_goes_on_to_the_website() {
    for status in [403, 429] {
        let refused = answer(status, "");
        let feed = asks(true, std::slice::from_ref(&refused));
        assert_eq!(feed.url, format!("{REPOSITORY}/releases.atom"));
        assert_eq!((feed.limit, feed.follow), (4 * 1024 * 1024, true));
        let latest = asks(false, std::slice::from_ref(&refused));
        assert_eq!(latest.url, format!("{REPOSITORY}/releases/latest"));
        assert!(!latest.follow);
        assert_eq!((feed.accept, latest.accept), (None, None));

        let xml = atom(&atom_entry("v1.2.0-rc.2", "Moke Terminal v1.2.0-rc.2"));
        let both = |second| [refused.clone(), second];
        assert_eq!(
            outcome(true, &both(answer(200, xml.clone()))),
            offered("v1.2.0-rc.2")
        );
        assert_eq!(
            outcome(false, &both(answer(302, page("v1.1.0")))),
            offered("v1.1.0")
        );
        // The refusal is what there is to say when that does not help either.
        let missing = |reason| UpdateReply::Missing { reason };
        for (previews, second) in [
            (true, answer(503, xml.clone())),
            (true, answer(200, "<html/>")),
            (true, missing(NoAnswer::Timeout)),
            (false, answer(200, page("v1.1.0"))),
            (false, answer(302, "")),
            (false, answer(302, page("nightly"))),
            (false, missing(NoAnswer::Network)),
        ] {
            assert_eq!(
                outcome(previews, &both(second.clone())),
                failed(CheckFailure::Server { status }),
                "{second:?}"
            );
        }
    }
}

#[test]
fn a_repository_that_has_moved_is_still_read() {
    let moved = |text: String| text.replace(REPOSITORY, "https://github.com/example-org/moke.next_1");
    let release = moved(entry("v1.1.0").to_string());
    assert!(release.contains("example-org"));
    // What is offered keeps the address that this app knows, which leads to the new one.
    assert_eq!(outcome(false, &[answer(200, release)]), offered("v1.1.0"));
    let xml = moved(atom(&atom_entry("v1.1.0", "Moke Terminal v1.1.0")));
    let refused = answer(403, "");
    assert_eq!(
        outcome(true, &[refused.clone(), answer(200, xml)]),
        offered("v1.1.0")
    );
    // The page of the latest release leads to its new address first, and only then to a version.
    let latest = moved(format!("{REPOSITORY}/releases/latest"));
    let hop = [refused, answer(301, latest.clone())];
    let again = asks(false, &hop);
    assert_eq!((again.url, again.follow), (latest.clone(), false));
    let then = |status, text| [&hop[..], &[answer(status, text)]].concat();
    assert_eq!(
        outcome(false, &then(302, moved(page("v1.1.0")))),
        offered("v1.1.0")
    );
    for next in [then(301, latest), then(503, String::new())] {
        let refusal = failed(CheckFailure::Server { status: 403 });
        assert_eq!(outcome(false, &next), refusal);
    }
}

#[test]
fn a_failed_check_says_why() {
    for (reply, reason) in [
        (answer(404, ""), CheckFailure::NoReleases),
        (answer(500, ""), CheckFailure::Server { status: 500 }),
        (answer(304, ""), CheckFailure::Server { status: 304 }),
        // Also what is too long to be read.
        (answer(200, ""), CheckFailure::Unreadable),
    ] {
        assert_eq!(outcome(true, &[reply]), failed(reason));
    }
    for (reason, failure) in [
        (NoAnswer::Timeout, CheckFailure::Timeout),
        (NoAnswer::Certificate, CheckFailure::Certificate),
        (NoAnswer::Network, CheckFailure::Network),
        (NoAnswer::Other, CheckFailure::Unreadable),
    ] {
        assert_eq!(
            outcome(false, &[UpdateReply::Missing { reason }]),
            failed(failure)
        );
    }
}

#[test]
fn a_release_contains_the_files_it_lists_by_name() {
    let contents = |names: &[&str]| {
        let assets: Vec<_> = names
            .iter()
            .map(|name| {
                json!({"name": name, "size": 28_000_000, "browser_download_url": "https://example.invalid/other"})
            })
            .collect();
        release_contents(&json!({"assets": assets}).to_string(), "v0.3.0", APK).unwrap()
    };
    let none = ReleaseContents {
        package_bytes: None,
        has_notes: false,
    };
    let both = contents(&[
        "notes.txt",
        "moke-terminal-v0.3.0.apk",
        "release-notes.json",
    ]);
    assert_eq!(
        (both.package_bytes, both.has_notes),
        (Some(28_000_000), true)
    );
    for other in [
        "moke-terminal-v0.3.0_migrate.apk",
        "moke-terminal-v0.2.6.apk",
        "moke-terminal-v0.3.0-windows-x64-setup.exe",
        "app-release.apk",
    ] {
        assert_eq!(contents(&[other]), none, "{other}");
    }
    let empty = |json: &str| release_contents(json, "v0.3.0", APK);
    assert_eq!(empty(r#"{"tag_name":"v0.3.0"}"#), Some(none));
    for unread in ["", "[]", "{", "null"] {
        assert_eq!(empty(unread), None, "{unread}");
    }
}

fn notes(json: &str, platform: Platform, language: &str) -> Option<ReleaseNotes> {
    release_notes(json, TAG, platform, language)
}

fn titles(notes: &ReleaseNotes) -> Vec<&str> {
    notes.changes.iter().map(|c| c.title.as_str()).collect()
}

#[test]
fn notes_follow_the_platform_and_the_language() {
    let en = notes(NOTES, Platform::Android, "de-DE").unwrap();
    assert_eq!(
        en.summary,
        [
            "Sessions are named after their title or directory.",
            "Adds more **terminal color** schemes."
        ]
    );
    assert_eq!(
        titles(&en),
        [
            "Added",
            "Changed",
            "Deprecated",
            "Removed",
            "Fixed",
            "Security",
            "Known issues"
        ]
    );
    assert_eq!(
        en.changes[0].items,
        [
            "A Contrast setting with \"Standard\" & \"High\".",
            "Color schemes in Settings → Appearance."
        ]
    );
    let zh = notes(NOTES, Platform::Android, "zh").unwrap();
    assert_eq!(zh.summary[0], "会话按标题或所在目录命名。");
    assert_eq!(
        titles(&zh),
        ["新增", "变更", "弃用", "移除", "修复", "安全", "已知问题"]
    );
    for language in ["zh-TW", "zh-Hans-CN", "zh_HK", "ZH"] {
        assert_eq!(
            notes(NOTES, Platform::Android, language).as_ref(),
            Some(&zh)
        );
    }
    for language in ["en", "", "zha"] {
        assert_eq!(
            notes(NOTES, Platform::Android, language).as_ref(),
            Some(&en)
        );
    }
    let windows = notes(NOTES, Platform::Windows, "en").unwrap();
    assert_eq!(windows.summary, ["Adds an arm64 version."]);
    // Nothing changed there in this version.
    assert_eq!(notes(NOTES, Platform::Linux, "en"), None);
}

#[test]
fn an_unknown_kind_of_change_is_left_out() {
    let more = NOTES.replacen("\"type\": \"changed\"", "\"type\": \"improved\"", 1);
    let en = notes(&more, Platform::Android, "en").unwrap();
    assert_eq!(en.changes.len(), 6);
    assert!(!titles(&en).contains(&"Changed"));
}

#[test]
fn incomplete_notes_are_no_notes() {
    let edit = |change: fn(&mut Value)| {
        let mut all: Value = serde_json::from_str(NOTES).unwrap();
        change(&mut all["platforms"]["android"]);
        all.to_string()
    };
    // One language does not take the other with it, nor stand in for it.
    let broken: [fn(&mut Value); 8] = [
        |android| drop(android.as_object_mut().unwrap().remove("en")),
        |android| android["en"]["summary"] = json!([]),
        |android| android["en"]["summary"] = json!(["1", "2", "3", "4"]),
        |android| android["en"]["summary"][0] = json!(" "),
        |android| android["en"]["changes"] = Value::Null,
        |android| android["en"]["changes"][0]["items"] = json!([]),
        |android| android["en"]["changes"][0]["items"][1] = json!("\n"),
        |android| android["en"]["changes"][0]["items"][1] = Value::Null,
    ];
    for (index, change) in broken.into_iter().enumerate() {
        let json = edit(change);
        assert_eq!(notes(&json, Platform::Android, "en"), None, "{index}");
        assert!(notes(&json, Platform::Android, "zh").is_some(), "{index}");
    }
    let limit = 128 * 1024;
    let full = format!("{NOTES}{}", " ".repeat(limit - NOTES.len()));
    assert!(notes(&full, Platform::Android, "en").is_some());
    for json in [
        "",
        "{}",
        "null",
        &format!("{NOTES}x"),
        &NOTES[..NOTES.len() / 2],
        &NOTES.replace("1.2.0-rc.2", "1.2.0-rc.1"),
        &format!("{full} "),
    ] {
        assert_eq!(notes(json, Platform::Android, "en"), None);
    }
    // What is too long to read, or not a line of text, is not shown either.
    let with = |summary: Value, changes: Value| {
        let part = json!({"summary": summary, "changes": changes});
        let json = json!({"version": &TAG[1..], "platforms": {"android": {"en": part}}});
        notes(&json.to_string(), Platform::Android, "en")
    };
    let group = |items: usize| json!({"type": "added", "items": vec!["x"; items]});
    let long = |chars: usize| "…".repeat(chars);
    let groups = |count: usize| Value::from(vec![group(1); count]);
    assert!(with(json!([long(1000)]), json!([group(120), group(80)])).is_some());
    assert!(with(json!(["x"]), groups(16)).is_some());
    for (summary, changes) in [
        (json!([long(1001)]), json!([group(1)])),
        (
            json!(["x"]),
            json!([{"type": "added", "items": [long(1001)]}]),
        ),
        (json!(["x"]), json!([group(120), group(81)])),
        (json!(["x"]), groups(17)),
    ] {
        assert_eq!(with(summary, changes), None);
    }
    for c in "\0\t\n\r\u{1b}\u{7f}\u{85}\u{61c}\u{200e}\u{200f}\u{2028}\u{2029}\u{202a}\u{202e}\u{2066}\u{2069}".chars() {
        let line = format!("a{c}b");
        assert_eq!(with(json!([line]), json!([group(1)])), None, "{c:?}");
        let changes = json!([{"type": "fixed", "items": [line]}]);
        assert_eq!(with(json!(["x"]), changes), None, "{c:?}");
    }
    // Others are part of ordinary text, such as in a joined emoji.
    assert!(
        with(
            json!(["“a” 中文 \u{1f469}\u{200d}\u{1f4bb} →"]),
            json!([group(1)])
        )
        .is_some()
    );
    // The format before this one.
    let old = r#"{"version":"1.2.0-rc.2","platforms":{"android":{"en":{"highlights":["A"],"sections":[]}}}}"#;
    assert_eq!(notes(old, Platform::Android, "en"), None);
    assert_eq!(
        release_notes(NOTES, "1.2.0-rc.2", Platform::Android, "en"),
        None
    );
}
