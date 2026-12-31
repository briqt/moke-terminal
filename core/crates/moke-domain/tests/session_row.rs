// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_domain::*;

#[test]
fn session_row_titles_and_idle_detail() {
    for (custom, tmux, osc, path, title, detail) in [
        ("", "", "", "", "Work", "dev@box"),
        ("", "", "Editor", "/a", "Editor", "/a"),
        ("", "", "dev@node: ~/src/api", "", "api", "~/src/api"),
        ("", "", "dev@node: ~", "", "~", "dev@box"),
        ("", "", "dev@node: ~", "/data/dev", "~", "/data/dev"),
        ("", "", "dev@node:/usr/bin", "/real/api", "api", "/real/api"),
        ("", "", "me@node: /src", "", "me@node: /src", "dev@box"),
        ("", "", "dev@node: Issue", "", "dev@node: Issue", "dev@box"),
        ("", "", "dev@: /", "", "dev@: /", "dev@box"),
        ("", "", "", "/", "/", "dev@box"),
        ("", "", "", "/home/dev", "~", "/home/dev"),
        ("", "tools", "", "/srv", "tools", "/srv"),
        ("", "tools", "Editor", "/srv", "tools · Editor", "/srv"),
        ("", "tools", "dev@node: ~/src", "", "tools", "~/src"),
        (" Mine ", "tools", "Editor", "/srv", "tools · Mine", "/srv"),
        ("/srv", "", "Editor", "/srv", "/srv", "dev@box"),
    ] {
        let row = session_row(SessionRowInput {
            custom,
            remote_session: tmux,
            program_title: osc,
            directory: path,
            home: "/home/dev",
            user: "dev",
            address: "box",
            label: "Work",
            ..Default::default()
        });
        assert_eq!(
            (row.title.as_str(), row.idle.as_str()),
            (title, detail),
            "{osc}"
        );
    }
    for (user, osc, path, title, detail) in [
        ("", "", r"C:\USERS\Dev\", "pwsh", r"C:\USERS\Dev\"),
        ("", "", r"C:\Users\Dev\api", "api", r"C:\Users\Dev\api"),
        ("", "", "", "pwsh", ""),
        ("", "pwsh", "", "pwsh", ""),
        ("", "", "  ", "pwsh", ""),
        ("", "Editor", "", "Editor", "pwsh"),
        ("dev", "dev@pc: ~", "", "pwsh", "~"),
        ("dev", "dev@pc: ~/api", "", "api", "~/api"),
        ("", "Editor", r"C:\Users\Dev", "Editor", r"C:\Users\Dev"),
    ] {
        let local = session_row(SessionRowInput {
            program_title: osc,
            directory: path,
            home: r"C:\Users\Dev",
            label: "pwsh",
            user,
            ..Default::default()
        });
        assert_eq!((local.title.as_str(), local.idle.as_str()), (title, detail));
    }
    let shell = session_row(SessionRowInput {
        label: "bash",
        ungrouped: true,
        ..Default::default()
    });
    assert_eq!(shell.before, "bash · ");
    assert!(shell.idle.is_empty() && shell.idle_includes_label);
    for (mosh, telnet, suffix) in [(true, false, " · mosh"), (false, true, " · Telnet")] {
        let row = session_row(SessionRowInput {
            mosh,
            telnet,
            ungrouped: true,
            label: "Work",
            program_title: if mosh { "[mosh] Editor" } else { "Editor" },
            ..Default::default()
        });
        assert_eq!(row.title, "Editor");
        assert_eq!(row.before, "Work · ");
        assert_eq!(row.after, suffix);
    }
}

#[test]
fn session_row_numbers_follow_creation_not_position() {
    let mut marks = SessionRowMarks::default();
    let mut titles = |rows: &[(u64, &str, &str)]| {
        let mut list = rows
            .iter()
            .map(|&(id, target, title)| {
                (
                    id,
                    target.to_owned(),
                    SessionRowText {
                        title: title.to_owned(),
                        ..Default::default()
                    },
                )
            })
            .collect::<Vec<_>>();
        marks.apply(&mut list);
        list.into_iter()
            .map(|(_, _, t)| t.title)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles(&[
            (4, "a", "ui"),
            (1, "a", "ui"),
            (2, "b", "ui"),
            (3, "a", "ui")
        ]),
        ["ui (3)", "ui", "ui", "ui (2)"]
    );
    assert_eq!(titles(&[(4, "a", "ui")]), ["ui (3)"]);
    assert_eq!(
        titles(&[(5, "a", "ui"), (4, "a", "ui")]),
        ["ui (2)", "ui (3)"]
    );
    assert_eq!(
        titles(&[(5, "a", "other"), (4, "c", "ui")]),
        ["other", "ui"]
    );
}

#[test]
fn temporarily_hidden_or_connecting_rows_keep_their_numbers() {
    let mut marks = SessionRowMarks::default();
    let mut titles = |ids: &[u64], held: &[u64]| {
        let mut rows = ids
            .iter()
            .map(|&id| {
                (
                    id,
                    "host".into(),
                    SessionRowText {
                        title: "dev".into(),
                        ..Default::default()
                    },
                )
            })
            .collect::<Vec<_>>();
        rows.extend(held.iter().filter_map(|&id| marks.previous(id)));
        marks.apply(&mut rows);
        rows.into_iter()
            .take(ids.len())
            .map(|(_, _, text)| text.title)
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&[1], &[]), ["dev"]);
    assert_eq!(titles(&[2], &[1]), ["dev (2)"]);
    assert_eq!(titles(&[1, 2, 3], &[]), ["dev", "dev (2)", "dev (3)"]);
    assert_eq!(titles(&[3], &[2]), ["dev (3)"]);
    assert_eq!(titles(&[2, 3], &[]), ["dev (2)", "dev (3)"]);
    assert_eq!(titles(&[3, 4], &[2]), ["dev (3)", "dev (4)"]);
    assert_eq!(titles(&[2, 3, 4], &[]), ["dev (2)", "dev (3)", "dev (4)"]);
    assert_eq!(titles(&[3, 4, 5], &[]), ["dev (3)", "dev (4)", "dev (2)"]);
}

#[test]
fn session_row_directory_is_display_text() {
    for (uri, expected) in [
        ("file://node/a%20b/%E7%95%8C", Some("/a b/界")),
        ("file:///src", Some("/src")),
        ("file://node", None),
        ("file:///a%00b", None),
        ("file://host/%FF", None),
        ("file://host/%", None),
        ("https://node/dir", None),
    ] {
        assert_eq!(session_row_directory(uri).as_deref(), expected);
    }
}

#[test]
fn row_fields_are_trimmed_and_untrusted_text_cannot_reorder_the_row() {
    let remote = SessionRowInput {
        label: " Work ",
        user: " dev ",
        address: " box ",
        directory: " ~/ ",
        ungrouped: true,
        ..Default::default()
    };
    let row = session_row(remote);
    assert_eq!(row.title, "~");
    assert_eq!(row.idle, "dev@box");
    assert_eq!(row.before, "Work · ");
    for bad in [
        "   ",
        "abc\nxyz",
        "left\u{202e}right",
        "x\u{2066}y",
        "x\u{061c}y",
    ] {
        let row = session_row(SessionRowInput {
            label: " Work ",
            custom: bad,
            remote_session: bad,
            directory: bad,
            program_title: bad,
            address: bad,
            user: bad,
            ..Default::default()
        });
        assert_eq!(row.title, "Work");
        assert!(row.idle.is_empty());
    }
    assert!(session_row_directory("file:///a%E2%80%AEb").is_none());
}

#[test]
fn a_title_override_does_not_lock_the_prefix_or_hide_its_automatic_value() {
    for (prefix, title, program, expected) in [
        ("", " tests ", "build", "api · tests"),
        (" jobs ", " ", "build", "jobs · build"),
        ("jobs", "", "", "jobs"),
        ("jobs", "tests", "", "jobs · tests"),
        ("", "", "", "api"),
    ] {
        let row = session_row_with_prefix(
            SessionRowInput {
                remote_session: "api",
                program_title: program,
                custom: title,
                directory: "/work",
                ..Default::default()
            },
            prefix,
        );
        assert_eq!(row.title, expected);
        assert_eq!(row.automatic_title, program);
        assert_eq!(row.automatic_prefix, "api");
    }
}
