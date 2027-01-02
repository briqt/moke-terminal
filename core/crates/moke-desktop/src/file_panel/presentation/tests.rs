// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use closing::{Closing, Effect, Input as Response};
use moke_domain::files::System;
#[cfg(unix)]
use std::path::PathBuf;

#[test]
fn drive_and_share_roots_cannot_navigate_to_a_bare_server() {
    let local = |s: &str| Trail::new(&files::Path::Local(s.into()), None, System::Windows);
    assert!(local("C:\\").parent);
    assert!(!local(r"\\server\share").parent);
    assert!(local(r"\\server").segments.is_empty());
    let share = local(r"\\server\share\first\最后");
    assert_eq!(share.segments[0].path.as_os_str(), r"\\server\share\");
    assert_eq!(share.segments[1].path.as_os_str(), r"\\server\share\first");
    assert_eq!(share.short, r"\\server\share\first\最后");
    let home = Trail::new(
        &files::Path::Local(r"C:\Users\Name\Folder".into()),
        Some(r"C:\Users\Name"),
        System::Windows,
    );
    assert_eq!(home.short, r"~\Folder");
    assert_eq!(home.segments[0].path.as_os_str(), r"C:\Users\Name");
    let remote = Trail::new(
        &files::Path::Remote("/home/x/a\\b".into()),
        Some("/home/x"),
        System::Windows,
    );
    assert_eq!(remote.short, r"~/a\b");
    assert_eq!(remote.segments[1].path.as_os_str(), r"/home/x/a\b");
    let near = Trail::new(
        &files::Path::Remote("/home/xy".into()),
        Some("/home/x"),
        System::Linux,
    );
    assert_eq!(near.short, "/home/xy");
    assert_eq!(
        drop_label(true, "server", &remote.short, Some("folder"), true),
        r"上传到 server:~/a\b/folder"
    );
}

#[cfg(unix)]
#[test]
fn native_segments_do_not_round_trip_through_the_display_label() {
    use std::os::unix::ffi::OsStrExt;
    let raw = b"/dir/\xff/e\xcc\x81";
    let path = PathBuf::from(std::ffi::OsStr::from_bytes(raw));
    let bar = Trail::new(&files::Path::Local(path), Some("/dir"), System::MacOS);
    assert_eq!(
        bar.segments[1].value()["path"],
        json!([47, 100, 105, 114, 47, 255])
    );
    assert_eq!(bar.segments[2].path.as_os_str().as_bytes(), raw);
    assert_eq!(bar.segments[2].label.as_bytes(), b"e\xcc\x81");
}

#[test]
fn local_places_exclude_the_internal_volume_and_preserve_native_targets() {
    let root = |path: &str| Segment {
        label: path.into(),
        path: path.into(),
    };
    let mac = places(
        System::MacOS,
        vec![
            root("/"),
            root("/Volumes/Media"),
            root("/Volumes2/Internal"),
        ],
        true,
    );
    assert!(
        matches!(&mac[..],[Place::Home("主目录"),Place::Directory(r),Place::Directory(m)] if r.path.as_os_str()=="/" && m.path.as_os_str()=="/Volumes/Media")
    );
    assert_eq!(
        places(System::Linux, vec![root("/media/USB")], false).len(),
        3
    );
    assert_eq!(places(System::Windows, vec![root("D:\\")], true).len(), 2);
}

#[test]
fn controls_use_the_displayed_selection() {
    let mut s = Selection {
        source: Source::Remote,
        count: 1,
        writable: true,
        sort: "size".into(),
        reverse: true,
        hidden: true,
        ..Default::default()
    };
    let rows = menu(Menu::Rows, &s, false);
    let ids = |items: &[Item]| items.iter().map(|i| i.id).collect::<Vec<_>>();
    assert_eq!(
        ids(&rows),
        [
            "preview",
            "external",
            "separator",
            "download",
            "save",
            "separator",
            "copy",
            "insert",
            "separator",
            "rename",
            "deleteRemote"
        ]
    );
    assert!(!rows.iter().find(|i| i.id == "insert").unwrap().enabled);
    let more = menu(Menu::More, &s, false);
    let sort = &more.iter().find(|i| i.id == "sort").unwrap().items;
    assert_eq!(sort[2].direction, Some("down"));
    assert_eq!(
        more.iter().find(|i| i.id == "hidden").unwrap().checked,
        Some(true)
    );
    s.folders = 1;
    assert_eq!(
        ids(&menu(Menu::Rows, &s, false)),
        [
            "open",
            "separator",
            "download",
            "save",
            "separator",
            "copy",
            "insert",
            "separator",
            "rename",
            "deleteRemote"
        ]
    );
    s.count = 2;
    s.disconnected = true;
    assert_eq!(
        ids(&menu(Menu::Rows, &s, false)),
        [
            "download",
            "save",
            "separator",
            "copy",
            "insert",
            "separator",
            "deleteRemote"
        ]
    );
    assert!(!menu(Menu::Rows, &s, false).last().unwrap().enabled);
    s.text = true;
    s.wrapped = true;
    let preview = menu(Menu::Preview, &s, false);
    assert_eq!(preview[0].checked, Some(true));
    assert!(
        preview
            .iter()
            .filter(|i| matches!(i.id, "download" | "save" | "reload"))
            .all(|i| !i.enabled)
    );
    let answer = crate::layout::query(
        &json!({"ask":"files","kind":"menu","menu":"rows","source":"local","count":1,"writable":true}),
    );
    assert_eq!(answer["items"][2]["id"], "reveal");
    assert_eq!(answer["items"][2]["enabled"], true);
}

#[test]
fn transfers_are_bound_to_their_host_and_never_act_while_draining() {
    use moke_domain::CheckpointState as State;
    let mut row = Task {
        id: "t".into(),
        host: "host".into(),
        label: "".into(),
        name: "file".into(),
        saved_as: None,
        folder: None,
        destination: "".into(),
        done: 3,
        total: Some(7),
        upload: false,
        state: State::Running,
        failure: None,
        draining: false,
        restart: None,
    };
    assert_eq!(
        transfer_buttons(&row, false, false, false)[0].action,
        "cancel"
    );
    row.state = State::Failed;
    let actions = transfer_buttons(&row, false, false, false);
    assert_eq!(actions[0].action, "resume");
    assert!(!actions[0].enabled && actions[1].enabled);
    row.draining = true;
    assert!(
        transfer_buttons(&row, true, false, false)
            .iter()
            .all(|b| !b.enabled)
    );
    row.state = State::Done;
    row.draining = false;
    assert_eq!(
        transfer_buttons(&row, false, true, false)[0].action,
        "reveal"
    );
    assert_eq!(
        transfer_buttons(&row, false, false, false)[0].action,
        "remove"
    );
    // A cancelled download no longer owns its partial file. Do not
    // announce a destination or a byte count that no longer exists.
    let mut cancelled = row.clone();
    cancelled.state = State::Cancelled;
    cancelled.done = 0;
    cancelled.total = None;
    for zh in [false, true] {
        assert!(text::transfer(&cancelled, true, zh).1.is_empty());
    }
    cancelled.destination = "result.txt".into();
    assert!(text::transfer(&cancelled, true, false).1.contains("result.txt"));
    assert_eq!(choice("cancel", "Cancel")["default"], true);
    for word in ["delete", "overwrite", "restartUpload"] {
        assert_eq!(choice(word, "")["destructive"], true);
        assert_eq!(choice(word, "")["default"], false);
    }
    let line = preview_line(
        &json!({"type":"info","sizeLabel":"32 B","modified":10,"mode":33188,"note":"binary"}),
        false,
    );
    assert_eq!(
        line["parts"],
        json!([{"text":"32 B"},{"date":10},{"text":"Permissions 0644"}])
    );
    row.upload = true;
    row.destination = "/out".into();
    row.saved_as = Some("/out/file-1".into());
    assert_eq!(
        transfer_buttons(&row, true, false, true)[0].action,
        "remove"
    );
    assert_eq!(
        crate::message::files::transfer(&row, true, true).1,
        "未替换「/out/file」，已另存为「/out/file-1」。"
    );
}

fn closing(tab: bool, note: &str) -> Closing {
    let mut state = Closing::new(vec![8], tab, !tab, tab, note.into(), "Close".into(), false);
    assert!(matches!(
        state.advance(Response::Start, 0),
        Some(Effect::Send {
            action: "prepareClose",
            timeout_ms: 2000,
            ..
        })
    ));
    state
}

#[test]
fn close_requires_both_decisions_and_keeps_the_ticket() {
    let mut s = closing(false, "A process is running");
    let question = s.advance(
        Response::Prepared {
            request: 8,
            note: "Transferring".into(),
        },
        0,
    );
    assert!(
        matches!(question,Some(Effect::Ask{detail,..}) if detail=="A process is running\n\nTransferring")
    );
    assert!(s.advance(Response::Ready, 1).is_none());
    assert!(matches!(
        s.advance(Response::Accept, 50),
        Some(Effect::Send {
            action: "confirmClose",
            request: Some(8),
            ..
        })
    ));
    assert!(matches!(
        s.advance(Response::Waiting, 51),
        Some(Effect::Send {
            action: "closeState",
            after_ms: 100,
            ..
        })
    ));
    assert!(
        matches!(s.advance(Response::Unsaved{note:"Unsaved".into(),button:"Quit".into()},60),Some(Effect::Ask{detail,..}) if detail=="Unsaved")
    );
    assert!(matches!(
        s.advance(Response::Accept, 61),
        Some(Effect::Send {
            exit_anyway: true,
            request: Some(8),
            ..
        })
    ));
    assert_eq!(
        s.advance(Response::Ready, 62),
        Some(Effect::Close {
            guarded: false,
            request: Some(8)
        })
    );
    assert!(s.advance(Response::Accept, 63).is_none());
}

#[test]
fn missing_host_falls_back_only_before_a_tab_is_committed() {
    assert_eq!(
        closing(true, "").advance(Response::Timeout, 2000),
        Some(Effect::Close {
            guarded: true,
            request: None
        })
    );
    let mut tab = closing(true, "Running");
    assert!(
        matches!(tab.advance(Response::Failure{code:"unsupported".into()},0),Some(Effect::Ask{detail,..}) if detail=="Running")
    );
    assert!(matches!(
        tab.advance(Response::Reject, 1),
        Some(Effect::Cancel { request: None, .. })
    ));
    let mut tab = closing(true, "");
    tab.advance(
        Response::Prepared {
            request: 17,
            note: String::new(),
        },
        70,
    );
    assert!(matches!(
        tab.advance(Response::Waiting, 6070),
        Some(Effect::Cancel {
            request: Some(17),
            ..
        })
    ));
    let mut quit = closing(false, "");
    assert!(
        matches!(quit.advance(Response::Timeout,2000),Some(Effect::Ask{button,..}) if button=="Quit Anyway")
    );
    assert!(matches!(
        quit.advance(Response::Accept, 2100),
        Some(Effect::Close { request: None, .. })
    ));
    let mut quit = closing(false, "");
    quit.advance(
        Response::Prepared {
            request: 31,
            note: String::new(),
        },
        0,
    );
    assert!(matches!(
        quit.advance(Response::Timeout, 2000),
        Some(Effect::Ask { .. })
    ));
    assert!(matches!(
        quit.advance(Response::Reject, 2200),
        Some(Effect::Cancel {
            request: Some(31),
            ..
        })
    ));
}
