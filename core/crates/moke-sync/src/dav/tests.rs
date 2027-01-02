// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

const EMPTY: &[u8] = b"<multistatus xmlns='DAV:'/>";
const FILE: &str = "a.mokesync";

fn config() -> Config<'static> {
    Config {
        url: "https://dav.example.com/base",
        directory: "/moke/",
        username: "user",
        password: "pass",
    }
}

fn http(status: u16, body: &[u8]) -> Reply {
    Reply::Http {
        status,
        body: body.to_vec(),
        etag: None,
        location: None,
    }
}
fn moved(to: &str) -> Reply {
    Reply::Http {
        status: 302,
        body: vec![],
        etag: None,
        location: Some(to.into()),
    }
}
fn ask(step: Result<Step, Failure>) -> (Request, Box<Exchange>) {
    let Step::Ask { request, next } = step.unwrap() else {
        panic!("missing request")
    };
    assert!(!request.follow);
    assert_eq!(request.limit, 32 * 1024 * 1024);
    (request, next)
}
fn header<'a>(r: &'a Request, name: &str) -> Option<&'a str> {
    r.headers
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.as_str())
}

#[test]
fn create_levels_and_verify_the_collection() {
    let cfg = Config {
        url: "  HTTPS://Dav.Example.COM:443/a%20b/ ",
        directory: "one// /二%#?/",
        ..config()
    };
    let (r, next) = ask(start(cfg, Operation::Ensure));
    assert_eq!(r.url, "https://dav.example.com/a%20b/one/");
    assert_eq!(r.method, "MKCOL");
    assert!(r.body.is_empty());
    assert_eq!(header(&r, "Authorization"), Some("Basic dXNlcjpwYXNz"));
    let (r, next) = ask(next.reply(http(405, b"")));
    assert_eq!(r.method, "MKCOL");
    assert_eq!(
        r.url,
        "https://dav.example.com/a%20b/one/%E4%BA%8C%25%23%3F/"
    );
    let (check, next) = ask(next.reply(http(201, b"")));
    assert_eq!(check.method, "PROPFIND");
    assert_eq!(check.url, r.url);
    assert_eq!(header(&check, "Depth"), Some("1"));
    assert_eq!(
        header(&check, "Content-Type"),
        Some("application/xml; charset=utf-8")
    );
    assert_eq!(check.body, PROPFIND);
    assert!(matches!(next.reply(http(207, EMPTY)), Ok(Step::Done)));
    let (r, next) = ask(start(
        Config {
            directory: "/",
            ..config()
        },
        Operation::Ensure,
    ));
    assert_eq!(r.method, "PROPFIND");
    assert_eq!(r.url, "https://dav.example.com/base/");
    assert_eq!(next.reply(http(207, b"not XML")).err(), Some(PROTOCOL));
    let (old, _) = ask(start(config(), Operation::List));
    assert_eq!(old.url, "https://dav.example.com/base/moke/");
    let (new, _) = ask(start(
        Config {
            directory: "/moke-terminal/",
            ..config()
        },
        Operation::List,
    ));
    assert_eq!(new.url, "https://dav.example.com/base/moke-terminal/");
}

#[test]
fn writes_do_not_redirect_or_retry() {
    let create = || Operation::Create {
        name: "my ?%2F#.mokesync",
        bytes: b"abc",
    };
    let (r, next) = ask(start(config(), create()));
    assert_eq!(r.method, "PUT");
    assert_eq!(
        r.url,
        "https://dav.example.com/base/moke/my%20%3F%252F%23.mokesync"
    );
    assert_eq!(r.body, b"abc");
    assert_eq!(header(&r, "Content-Type"), Some("application/octet-stream"));
    assert_eq!(header(&r, "If-None-Match"), Some("*"));
    assert!(matches!(next.reply(http(412, b"")), Ok(Step::Exists)));
    for code in [200, 201, 204] {
        assert!(matches!(
            ask(start(config(), create())).1.reply(http(code, b"")),
            Ok(Step::Created)
        ));
    }
    for op in [
        Operation::Ensure,
        create(),
        Operation::Delete {
            name: FILE,
            etag: None,
        },
    ] {
        let (_, next) = ask(start(config(), op));
        assert_eq!(
            next.reply(moved("https://elsewhere.example/")).err(),
            Some(Failure::http(302))
        );
    }
    let (_, next) = ask(start(config(), Operation::Ensure));
    let (r, _) = ask(next.reply(Reply::Http {
        status: 301,
        etag: None,
        location: Some("https://other.example/".into()),
        body: vec![],
    }));
    assert_eq!(r.url, "https://dav.example.com/base/moke/");
    assert_eq!(r.method, "PROPFIND");
    assert_eq!(
        ask(start(config(), create())).1.reply(Reply::Network).err(),
        Some(Failure::new("NETWORK"))
    );
}

#[test]
fn reject_ambiguous_or_insecure_targets_before_a_write() {
    for url in [
        "http://host/",
        "https:///host",
        "https://host:0/",
        "https://host:65536",
        "https://user@host",
        "https://host\\@other",
        "https://bad host",
        "https://host/%xz",
        "https://host/\ntext",
        "https://[host]/",
    ] {
        assert_eq!(
            start(Config { url, ..config() }, Operation::Ensure).err(),
            Some(INVALID),
            "{url}"
        );
    }
    for name in ["", "..", "a/b", "a\\b", "\0x", "a\nb"] {
        assert_eq!(
            start(config(), Operation::Delete { name, etag: None }).err(),
            Some(INVALID)
        );
    }
    assert_eq!(
        start(
            Config {
                directory: "new/../other",
                ..config()
            },
            Operation::Ensure
        )
        .err(),
        Some(INVALID)
    );
    let (r, _) = ask(start(
        Config {
            url: "https://[::1]:9443/?q=a%20b",
            ..config()
        },
        Operation::List,
    ));
    assert_eq!(r.url, "https://[::1]:9443/moke/?q=a%20b");
}

#[test]
fn credentials_follow_the_original_https_origin_only() {
    for op in [Operation::Get { name: FILE }, Operation::List] {
        let (first, next) = ask(start(config(), op));
        let (r, next) = ask(next.reply(moved("../shared/")));
        assert_eq!(r.url, "https://dav.example.com/base/shared/");
        assert_eq!(r.method, first.method);
        assert_eq!(header(&r, "Authorization"), Some("Basic dXNlcjpwYXNz"));
        let (r, next) = ask(next.reply(moved("https://DAV.EXAMPLE.COM:443/other")));
        assert!(header(&r, "Authorization").is_some());
        let (r, next) = ask(next.reply(moved("//dav.example.com:444/other")));
        assert!(header(&r, "Authorization").is_none());
        let (r, next) = ask(next.reply(moved("https://dav.example.com/back")));
        assert!(header(&r, "Authorization").is_none());
        assert_eq!(
            next.reply(moved("http://dav.example.com/")).err(),
            Some(Failure::http(302))
        );
    }
    let (_, next) = ask(start(config(), Operation::Get { name: FILE }));
    let (r, _) = ask(next.reply(moved("https://storage.example.net/file?sig=1")));
    assert!(header(&r, "Authorization").is_none());
    assert_eq!(r.url, "https://storage.example.net/file?sig=1");
    let mut repeat = start(config(), Operation::Get { name: FILE });
    for _ in 0..21 {
        repeat = ask(repeat).1.reply(moved("again"));
    }
    assert_eq!(repeat.err(), Some(Failure::http(302)));
}

#[test]
fn only_strong_tags_can_identify_a_version() {
    for value in [
        "\"\"",
        "\"one\"",
        "W/\"weak\"",
        "\"bad\nvalue\"",
        "\"a b\"",
        "\"ä\"",
        "*",
        "\"one\", \"two\"",
    ] {
        let ok = matches!(value, "\"\"" | "\"one\"");
        let (_, next) = ask(start(config(), Operation::Get { name: FILE }));
        let step = next
            .reply(Reply::Http {
                status: 200,
                body: vec![255],
                etag: Some(value.into()),
                location: None,
            })
            .unwrap();
        let Step::Body { bytes, etag } = step else {
            panic!()
        };
        assert_eq!(bytes, vec![255]);
        assert_eq!(etag.as_deref(), ok.then_some(value));
        let delete = start(
            config(),
            Operation::Delete {
                name: FILE,
                etag: Some(value),
            },
        );
        if ok {
            let (r, next) = ask(delete);
            assert_eq!(r.method, "DELETE");
            assert_eq!(header(&r, "If-Match"), Some(value));
            assert_eq!(
                next.reply(http(412, b"")).err(),
                Some(Failure {
                    failure: "CHANGED",
                    status: 412
                })
            );
        } else {
            assert_eq!(delete.err(), Some(PROTOCOL));
        }
    }
    for status in [200, 202, 204, 404, 412] {
        let (r, next) = ask(start(
            config(),
            Operation::Delete {
                name: FILE,
                etag: None,
            },
        ));
        assert_eq!(header(&r, "If-Match"), None);
        let step = next.reply(http(status, b""));
        if status == 412 {
            assert_eq!(step.err(), Some(Failure::http(412)))
        } else {
            assert!(matches!(step, Ok(Step::Done)))
        }
    }
}

#[test]
fn status_and_transport_failures_keep_their_distinction() {
    for (code, reason) in [
        (200, "PROTOCOL"),
        (401, "AUTH"),
        (403, "FORBIDDEN"),
        (404, "NOT_FOUND"),
        (409, "NOT_FOUND"),
        (423, "PROTOCOL"),
        (500, "SERVER"),
        (507, "QUOTA"),
        (599, "SERVER"),
    ] {
        assert_eq!(
            ask(start(config(), Operation::List))
                .1
                .reply(http(code, b""))
                .err(),
            Some(Failure {
                failure: reason,
                status: code.into()
            })
        );
    }
    for (reply, reason) in [
        (Reply::Network, "NETWORK"),
        (Reply::Certificate, "CERTIFICATE"),
        (Reply::TooLarge, "TOO_LARGE"),
    ] {
        assert_eq!(
            ask(start(config(), Operation::Get { name: FILE }))
                .1
                .reply(reply)
                .err(),
            Some(Failure::new(reason))
        );
    }
    let bytes = vec![0; LIMIT + 1];
    assert_eq!(
        start(
            config(),
            Operation::Create {
                name: FILE,
                bytes: &bytes
            }
        )
        .err(),
        Some(TOO_LARGE)
    );
    let (_, next) = ask(start(config(), Operation::Get { name: FILE }));
    assert_eq!(
        next.reply(Reply::Http {
            status: 200,
            etag: None,
            location: None,
            body: bytes
        })
        .err(),
        Some(TOO_LARGE)
    );
}

#[test]
fn shared_multistatus_examples() {
    for line in include_str!("../../tests/fixtures/webdav.tsv").lines() {
        let mut fields = line.split('\t');
        let case = fields.next().unwrap();
        let want = fields.next().unwrap();
        let xml = fields.next().unwrap();
        let (_, next) = ask(start(config(), Operation::List));
        let text = match next.reply(http(207, xml.as_bytes())) {
            Ok(Step::Listed(files)) if files.is_empty() => "-".to_owned(),
            Ok(Step::Listed(files)) => files
                .into_iter()
                .map(|f| {
                    format!(
                        "{}|{}|{}|{}",
                        f.name,
                        f.size,
                        f.modified_millis
                            .map_or_else(|| "-".into(), |n| n.to_string()),
                        f.etag.as_deref().unwrap_or("-")
                    )
                })
                .collect::<Vec<_>>()
                .join(","),
            Err(e) => format!("{}:{}", e.failure, e.status),
            _ => panic!("{case}"),
        };
        assert_eq!(text, want, "{case}");
    }
}

#[test]
fn xml_rejects_unsafe_or_ambiguous_input() {
    let root = "<multistatus xmlns='DAV:'>";
    for item in [
        "<!DOCTYPE a>",
        "<!ENTITY x SYSTEM 'resource'>",
        "&lt",
        "&other;",
        "&#0;",
        "&#xDFFF;",
        "&#x110000;",
        "&#-1;",
        "&#x+1;",
        "&#xFFFF;",
        "]]>",
        "<?xml x?>",
        "<a:a/>",
        "<:bad/>",
        "<a:b:c/>",
        "<x: xmlns:x='DAV:'/>",
        "<1/>",
        "<x><y></x></y>",
        "<a bad='<'>",
        "<a bad='&evil;'/>",
        "<a b='1'b='2'/>",
        "<a b='1' b='2'/>",
        "<a xmlns:v='DAV:' xmlns:w='DAV:' v:x='a' w:x='b'/>",
        "<a xmlns:xml='other'/>",
        "<!--x--x-->",
        "<![CDATA[unclosed",
    ] {
        assert!(
            xml::parse(format!("{root}{item}</multistatus>").as_bytes()).is_err(),
            "{item}"
        );
    }
    for xml in [
        format!(
            "{}{}",
            String::from_utf8_lossy(EMPTY),
            String::from_utf8_lossy(EMPTY)
        ),
        format!(
            "{root}{}{}</multistatus>",
            "<a>".repeat(40),
            "</a>".repeat(40)
        ),
        format!("{root}{}</multistatus>", "x".repeat(17_000)),
        format!(
            "{root}<a {}/></multistatus>",
            (0..65).map(|i| format!("x{i}='1' ")).collect::<String>()
        ),
        format!("{root}{}</multistatus>", "<a/>".repeat(250_000)),
    ] {
        assert!(xml::parse(xml.as_bytes()).is_err());
    }
    assert!(xml::parse(&[0xff, 0xfe]).is_err());
}

#[test]
fn only_direct_file_names_are_returned() {
    let dir = Url::parse("https://dav.example.com/base/moke/").unwrap();
    for href in [
        "../a.mokesync",
        "/base/else/a.mokesync",
        "/base/moke/a/b.mokesync",
        "//other.example/base/moke/a.mokesync",
        "%2Fa.mokesync",
        "bad%5Cname.mokesync",
        "bad%00name.mokesync",
        "bad%ff.mokesync",
        "a.mokesync/",
    ] {
        assert!(dir.member(href).is_none(), "{href}");
    }
    assert_eq!(
        dir.member("%252F.mokesync").as_deref(),
        Some("%2F.mokesync")
    );
}

#[test]
fn arbitrary_responses_and_mutated_documents_are_bounded() {
    let dir = Url::parse("https://dav.example.com/base/moke/").unwrap();
    let mut seed = 734657u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    let corpus = include_str!("../../tests/fixtures/webdav.tsv")
        .lines()
        .map(|s| s.split('\t').next_back().unwrap().as_bytes())
        .collect::<Vec<_>>();
    for i in 0..10000 {
        let mut bytes = if i % 3 == 0 {
            (0..random() % 512).map(|_| random() as u8).collect()
        } else {
            corpus[random() % corpus.len()].to_vec()
        };
        for _ in 0..=random() % 8 {
            if bytes.is_empty() {
                break;
            }
            let at = random() % bytes.len();
            bytes[at] = if i % 2 == 0 {
                random() as u8
            } else {
                b"<>&'\";=!/-#?: []\0"[random() % 17]
            };
        }
        if let Ok(files) = listing::parse(&bytes, &dir) {
            for file in files {
                assert!(crate::backup_name::is_backup_name(&file.name));
                assert!(!file.name.contains(['/', '\\']));
                assert!(file.etag.as_deref().is_none_or(strong_tag));
            }
        }
    }
}
