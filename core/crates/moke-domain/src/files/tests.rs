// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use System::*;

#[test]
fn a_number_is_not_a_machine_integer() {
    let mut names = [
        "x012", "x2", "x12", "x2b", "x0002a", "x10", "x1", "x0", "X1", "x00",
    ];
    names.sort_by(|a, b| natural(a, b));
    assert_eq!(
        names,
        [
            "x0", "x00", "X1", "x1", "x2", "x0002a", "x2b", "x10", "x12", "x012"
        ]
    );
    assert!(natural(&"9".repeat(128), &"1".repeat(129)).is_lt());
    let a = Row {
        name: "b",
        folder: false,
        modified: Some(3),
        size: None,
    };
    let b = Row {
        name: "a",
        folder: false,
        modified: Some(2),
        size: Some(1),
    };
    assert!(compare(Sort::Time, a, b).is_lt());
    assert!(compare(Sort::Size, a, b).is_gt());
    for order in [Sort::Name, Sort::Time, Sort::Size] {
        assert!(compare(order, Row { folder: true, ..a }, b).is_lt());
    }
    assert!(matches_filter("文档.AbC", " 文档.a "));
    assert!(!matches_filter("folder", "*.txt"));
}

#[test]
fn names_depend_on_the_destination() {
    for system in [Linux, MacOS, Windows] {
        for bad in ["", ".", "..", "/", "a/b", "a\0b", "line\nbreak"] {
            assert!(!valid_name(system, bad));
        }
    }
    for bad in [
        "lpt³.a",
        "x*",
        "x.",
        "X ",
        "CON",
        "nul.foo.bar",
        "con .txt",
        "COM9",
        "x:y",
        "a\\b",
        "conout$",
        "x\x1f",
    ] {
        assert!(!valid_name(Windows, bad), "{bad}");
        assert!(valid_name(Linux, bad));
    }
    for good in ["com0", "COM10", "file.com1", "lpt4a", " .name"] {
        assert!(valid_name(Windows, good));
    }
    assert!(!hidden(Windows, ".rc", false));
    assert!(hidden(MacOS, ".rc", false) && hidden(MacOS, "rc", true));
    assert!(!hidden(Linux, "rc", true));
    assert_eq!(candidate(".env", 1), ".env-1");
    assert_eq!(candidate("a.b.c", 2), "a.b-2.c");
    let long = candidate(&format!("{}.txt", "文".repeat(83)), 1234);
    assert!(long.len() <= 255 && long.ends_with("-1234.txt"));
}

#[test]
fn a_path_cannot_climb_out_of_its_root() {
    let parent = |s, p| split_path(s, p).unwrap().parent();
    assert_eq!(parent(Linux, "/a/../../"), Parent::Root);
    assert_eq!(
        parent(MacOS, "/one//./two/"),
        Parent::Directory("/one".into())
    );
    assert_eq!(parent(Windows, r"C:\"), Parent::Drives);
    assert_eq!(
        parent(Windows, r"d:/one/../two"),
        Parent::Directory(r"d:\".into())
    );
    assert_eq!(parent(Windows, r"\\host\data\.."), Parent::Root);
    assert_eq!(
        parent(Windows, r"\\host\share\a"),
        Parent::Directory(r"\\host\share\".into())
    );
    for bad in [r"C:x", r"\x", r"\\host", r"\\?\C:\a", r"\\.\PhysicalDrive0"] {
        assert!(split_path(Windows, bad).is_none());
    }
}

#[test]
fn never_run_markup_or_open_special_files() {
    use EntryKind::*;
    let plan = |path, size, sample: &[u8]| preview(Regular, false, path, size, false, sample);
    assert_eq!(plan("x.html", 2, &[]), Preview::Text);
    assert_eq!(plan("x.html", 1_000_000, b"ok"), Preview::Text);
    assert_eq!(plan("x.md", 1_000_001, b"ok"), Preview::Tail(512 * 1024));
    assert_eq!(plan("x", 10_000_000, b"a\0b"), Preview::Info);
    assert_eq!(plan("a.svg", 5, &[]), Preview::Info);
    assert_eq!(plan("a.png", 5, &[]), Preview::Image);
    assert_eq!(plan("a.png", 12_000_000, &[]), Preview::ConfirmImage);
    assert_eq!(plan("a.png", 101_000_000, &[]), Preview::Info);
    for kind in [Other, Symlink, Directory] {
        assert_eq!(
            preview(kind, false, "file.png", 5, true, &[]),
            Preview::Info
        );
    }
    assert_eq!(
        preview(Regular, true, "cloud.jpg", 5, true, &[]),
        Preview::Info
    );
}

#[test]
fn downloads_use_one_safe_local_component() {
    for system in [Linux, MacOS, Windows] {
        for name in [
            "",
            ".",
            "..",
            "../x",
            r"..\..\evil.exe",
            "a\0b",
            "lpt².txt",
            "con .exe",
            "a\r\nb",
            "pic\u{202e}gpj.exe",
            "trailing . ",
            "日志.log",
            &"文".repeat(1024),
        ] {
            let leaf = download_name(system, name);
            assert!(valid_name(system, &leaf), "{leaf:?}");
            assert!(
                !leaf.contains(['/', '\\']) && !leaf.contains("..") && !leaf.ends_with(['.', ' '])
            );
            assert!(leaf.len() <= 255 && !leaf.chars().any(unsafe_display));
        }
    }
    assert_eq!(download_name(MacOS, "a:b"), "a_b");
    assert_eq!(download_name(Linux, "a:b"), "a:b");
    assert_eq!(download_name(Windows, "CON.txt"), "_CON.txt");
    assert_eq!(display_name("a\nb\u{202e}c"), r"a\nb\u{202e}c");
}

#[test]
fn a_tail_keeps_complete_lines_and_never_splits_a_utf8_scalar() {
    let text = "中🙂文\n下一行\n";
    for offset in 1..=7 {
        let bytes = &text.as_bytes()[offset..];
        assert_eq!(
            &bytes[tail_start(bytes, offset as u64)..],
            "下一行\n".as_bytes()
        );
    }
    assert_eq!(tail_start(&"文字".as_bytes()[1..], 1), 2);
    assert_eq!(tail_start(text.as_bytes(), 0), 0);
    assert_eq!(tail_start(&[], 1), 0);
}
