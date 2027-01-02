// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::unix::storage::temporary;
use moke_kernel::store::StoreCall;
use std::{sync::mpsc as channel, time::Instant};

struct Bell(channel::SyncSender<()>);
impl Wake for Bell {
    fn signal(&self) {
        let _ = self.0.try_send(());
    }
}

#[test]
fn a_returned_pane_discards_the_old_binding_and_reaps_the_login_shell() {
    let home = std::env::temp_dir().join(format!("moke-login-{}", crate::new_id().unwrap()));
    std::fs::create_dir(&home).unwrap();
    struct Temporary(std::path::PathBuf);
    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _temporary = Temporary(home.clone());
    let (tx, rx) = channel::sync_channel(1);
    let host = Host::new(Bell(tx), String::new(), Some(home.clone())).unwrap();
    assert_eq!(host.appearance(true, false), OK);
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 18,
    };
    let f = Focus {
        view: 1,
        binding: 1,
        attempt: 1,
        question: 0,
    };
    assert_eq!(host.surface(f, size), OK);
    assert_eq!(host.current(f), OK);
    let empty = Size {
        cols: 0,
        rows: 0,
        cell_width: 0,
        cell_height: 0,
    };
    assert_eq!(host.surface(f, empty), INVALID);
    assert_eq!(host.surface(Focus { view: 0, ..f }, empty), INVALID);
    assert_eq!(host.withdraw(f), OK);
    let f = Focus { binding: 2, ..f };
    assert_eq!(host.command(1, br#"{"op":"open","view":1}"#), OK);
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut ready = false;
    let mut sent = false;
    let mut stale = false;
    let mut shutdown = false;
    let mut output = false;
    let mut interrupted = false;
    let mut bytes = [0u8; 4096];
    while !host.drained() {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        let mut n = 0;
        while host.poll(&mut bytes, &mut n) == OK {
            let value: Value = serde_json::from_slice(&bytes[..n]).unwrap();
            if value["id"] == 1 {
                assert_eq!(value["status"], "ok");
                assert!(host.take_frame().is_none());
                assert_eq!(host.surface(f, size), OK);
                assert_eq!(host.current(f), OK);
                ready = true;
            }
            assert_ne!(value["event"], "pasteConfirm", "cancelled while queued");
            if value["id"] == 2 {
                interrupted = true;
            }
            if value["event"] == "error" {
                assert_eq!(value["code"], "stale");
                stale = true;
            }
        }
        if let Some(image) = host.take_frame() {
            let text = image
                .frame
                .rows
                .iter()
                .flat_map(|row| &row.cells)
                .map(|c| c.text.as_str())
                .collect::<String>();
            host.presented(image.binding, image.serial);
            if ready && !sent && !text.trim().is_empty() {
                assert_eq!(host.withdraw(f), OK);
                let next = Focus { binding: 3, ..f };
                assert_eq!(host.surface(next, size), OK);
                assert_eq!(host.current(next), OK);
                assert_eq!(host.text(f, "lost", false), OK);
                assert_eq!(
                    host.text(next, "printf '\\033[?2004l中文%s\\n' ok; exec cat", false),
                    OK
                );
                assert_eq!(
                    host.key(
                        next,
                        VtInput::Physical {
                            key: "ENTER".into(),
                            modifiers: 0
                        }
                    ),
                    OK
                );
                sent = true;
            }
            assert!(!text.contains("lost"));
            if !output && text.contains("中文ok") {
                output = true;
                let next = Focus { binding: 3, ..f };
                // Hold the presentation fence until both calls are queued.
                let fence = host.shared.frames.lock().unwrap();
                host.presented(next.binding, image.serial);
                assert_eq!(host.text(next, "one\ntwo\n", true), OK);
                assert_eq!(
                    host.key(
                        next,
                        VtInput::Character {
                            scalar: 99,
                            physical: true,
                            modifiers: 4,
                        }
                    ),
                    OK
                );
                drop(fence);
                assert_eq!(host.command(2, br#"{"op":"foreground"}"#), OK);
            }
        }
        if !shutdown && stale && interrupted {
            host.shutdown();
            shutdown = true;
        }
        assert!(Instant::now() < deadline);
    }
    assert!(shutdown);
    drop(host);
}

// Include a live prompt, a partial history row, and two revisions of the
// same selection. No system clipboard or personal configuration is used.
#[test]
fn only_a_copy_receipt_for_the_drawn_revision_releases_a_selection() {
    let home = std::env::temp_dir().join(crate::new_id().unwrap());
    std::fs::create_dir(&home).unwrap();
    struct Temporary(PathBuf);
    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _temporary = Temporary(home.clone());
    let (tx, rx) = channel::sync_channel(1);
    let host = Host::new(Bell(tx), String::new(), Some(home)).unwrap();
    assert_eq!(host.appearance(true, false), OK);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut latest = None;
    let mut presented = HashMap::new();
    let mut receive = |event: &str, id: u64, condition: fn(&Image) -> bool| {
        loop {
            let mut bytes = [0; 4096];
            let mut n = 0;
            match host.poll(&mut bytes, &mut n) {
                OK => {
                    let mut value: Value = serde_json::from_slice(&bytes[..n]).unwrap();
                    assert_ne!(value["event"], "error", "{value}");
                    if id != 0 && value["id"] == id {
                        return value;
                    }
                    if !event.is_empty() && value["event"] == event {
                        if event == "selectionReady" {
                            // Presentation and event delivery are independent.
                            // Copy from the current frame only if the exact
                            // selection and revision are still visible.
                            let image: &Image = latest.as_ref().unwrap();
                            let data = &mut value["value"];
                            assert_eq!(data["binding"], image.binding);
                            assert_eq!(data["attempt"], image.attempt);
                            let (selection, revision) = image.selection.unwrap();
                            assert_eq!(data["selection"], selection);
                            assert_eq!(data["revision"], revision);
                            let reported = data["serial"].as_u64().unwrap();
                            assert_eq!(presented[&reported], image.selection);
                            data["serial"] = image.serial.into();
                        }
                        return value;
                    }
                    continue;
                }
                EMPTY => (),
                _ => panic!("unexpected message size {n}"),
            }
            if let Some(image) = host.take_frame() {
                host.presented(image.binding, image.serial);
                presented.insert(image.serial, image.selection);
                latest = Some(image);
            }
            if let Some(image) = &latest
                && condition(image)
            {
                return json!({"serial":image.serial,"selection":image.selection});
            }
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| {
                    panic!(
                        "missed {event:?} reply {id}, last frame {:?}",
                        latest.as_ref().map(|v| (v.serial, v.selection))
                    )
                });
        }
    };
    let focus = Focus {
        view: 1,
        binding: 1,
        attempt: 1,
        question: 0,
    };
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 18,
    };
    assert_eq!(host.surface(focus, size), OK);
    assert_eq!(host.current(focus), OK);
    assert_eq!(host.command(1, br#"{"op":"open","view":1}"#), OK);
    assert_eq!(receive("", 1, |_| false)["status"], "ok");
    receive("", 0, |i| {
        i.frame
            .rows
            .iter()
            .flat_map(|r| &r.cells)
            .any(|c| !c.text.trim().is_empty())
    });
    let script = "for i in {1..32}; do echo line; done; printf '\\033[2J\\033[Halpha 中文 omega\\n'; exec cat";
    assert_eq!(host.text(focus, script, false), OK);
    assert_eq!(
        host.key(
            focus,
            VtInput::Physical {
                key: "ENTER".into(),
                modifiers: 0
            }
        ),
        OK
    );
    let shown = receive("", 0, |i| {
        i.frame.rows[0]
            .cells
            .iter()
            .map(|c| c.text.as_str())
            .collect::<String>()
            .starts_with("alpha 中文 omega")
    });
    let pointer = |shown: &Value, action, modifiers, col, clicks| {
        assert_eq!(
            host.pointer(
                focus,
                shown["serial"].as_u64().unwrap(),
                Pointer {
                    action,
                    button: 1,
                    clicks,
                    modifiers,
                    col,
                    row: 1,
                    lines: 8
                }
            ),
            OK
        );
    };
    pointer(&shown, PointerAction::Smooth, 0, 0, 0);
    let scrolled = receive("", 0, |i| {
        i.crop == 16 && i.frame.rows.len() == 25 && i.frame.first == -1
    });
    let select = |frame: &Value, col, modifier, clicks| {
        pointer(frame, PointerAction::Down, modifier, col, clicks);
        pointer(frame, PointerAction::Up, modifier, col, clicks);
    };
    let ask = |id, op: &str, s: &Value| {
        let mut body = s.clone();
        body["op"] = op.into();
        body["view"] = 1.into();
        assert_eq!(host.command(id, &serde_json::to_vec(&body).unwrap()), OK);
    };
    select(&scrolled, 1, 0, 2);
    let first = receive("selectionReady", 0, |_| false)["value"].clone();
    ask(2, "copy", &first);
    let copied = receive("", 2, |_| false);
    assert_eq!(copied["data"]["text"], "alpha", "{copied}");
    // A repaint between the copy and shift-click can replace the visible
    // frame even when the selected range is unchanged.
    assert_eq!(host.appearance(true, true), OK);
    let repainted = receive("", 0, |i| i.high_contrast && i.selection.is_some());
    assert_ne!(repainted["serial"], first["serial"]);
    assert_eq!(
        repainted["selection"],
        json!([first["selection"], first["revision"]])
    );
    select(&repainted, 7, 2, 1);
    let second = receive("selectionReady", 0, |_| false)["value"].clone();
    assert_eq!(first["selection"], second["selection"]);
    assert_ne!(first["revision"], second["revision"]);
    ask(3, "copyDone", &first);
    assert_eq!(receive("", 3, |_| false)["code"], "stale");
    ask(4, "copy", &second);
    let copied = receive("", 4, |_| false);
    assert_eq!(copied["data"]["text"], "alpha 中文", "{copied}");
    for (id, field) in [(5, "binding"), (6, "attempt"), (7, "serial")] {
        let mut stale = second.clone();
        stale[field] = 0.into();
        ask(id, "copy", &stale);
        assert_eq!(receive("", id, |_| false)["code"], "stale");
    }
    ask(8, "copyDone", &second);
    assert_eq!(receive("", 8, |_| false)["status"], "ok");
    let before = receive("", 0, |i| i.selection.is_none() && i.highlights.is_empty());
    // A single out-of-bounds movement must keep advancing while stationary.
    pointer(&before, PointerAction::Down, 0, 1, 1);
    let motion = Pointer {
        action: PointerAction::Move,
        button: 1,
        col: 1,
        row: -1,
        clicks: 0,
        modifiers: 0,
        lines: 0,
    };
    assert_eq!(
        host.pointer(focus, before["serial"].as_u64().unwrap(), motion),
        OK
    );
    let moved = receive("", 0, |i| {
        i.frame.first < -1 && i.selection.is_some() && !i.highlights.is_empty()
    });
    pointer(&moved, PointerAction::Up, 0, 1, 1);
    let dropped = receive("selectionReady", 0, |_| false)["value"].clone();
    assert_ne!(dropped["selection"], second["selection"]);
    host.shutdown();
    receive("stopped", 0, |_| false);
    assert!(host.drained());
}

#[test]
fn a_queued_find_step_uses_the_confirmed_page_and_preserves_the_grid() {
    let home = std::env::temp_dir().join(crate::new_id().unwrap());
    std::fs::create_dir(&home).unwrap();
    struct Temporary(PathBuf);
    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _temporary = Temporary(home.clone());
    let (tx, rx) = channel::sync_channel(1);
    let host = Host::new(Bell(tx), String::new(), Some(home)).unwrap();
    assert_eq!(host.appearance(true, false), OK);
    let f = Focus {
        view: 1,
        binding: 1,
        attempt: 1,
        question: 0,
    };
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 18,
    };
    let send = |id, body| assert_eq!(host.command(id, &serde_json::to_vec(&body).unwrap()), OK);
    assert_eq!(host.surface(f, size), OK);
    assert_eq!(host.current(f), OK);
    send(1, json!({"op":"open","view":1}));
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut ready = false;
    let mut entered = false;
    let mut query = false;
    let mut held = None;
    let mut stepped = false;
    let mut old = false;
    let mut closing = false;
    let mut closed = false;
    let mut dismissed = false;
    let mut shutdown = false;
    while !host.drained() {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        loop {
            let mut buf = [0u8; 4096];
            let mut n = 0;
            match host.poll(&mut buf, &mut n) {
                EMPTY => break,
                OK => (),
                _ => panic!("unexpected message size {n}"),
            }
            let value: Value = serde_json::from_slice(&buf[..n]).unwrap();
            assert_ne!(value["event"], "error", "{value}");
            if let Some(id) = value["id"].as_u64() {
                assert_eq!(value["status"], "ok", "{value}");
                if id == 1 {
                    ready = true;
                }
                if id == 4 || id == 5 {
                    // A command issued after capturing the image is a fence.
                    // Neither the pending page nor the final hit can publish
                    // a count until after the corresponding acknowledgement.
                    let serial = held.take().unwrap();
                    host.presented(1, serial);
                    if id == 4 {
                        stepped = true;
                    } else {
                        old = true;
                    }
                }
            }
            if value["event"] == "find" {
                let report = &value["value"];
                assert_eq!(report["query"], 2);
                if report["closed"] == true {
                    closed = true;
                } else if report["pending"] != true {
                    assert!(stepped && old, "a count preceded the actual frame");
                    assert_eq!(report["current"], 1);
                    assert_eq!(report["total"], 2);
                    assert_eq!(report["screenOnly"], false);
                    if !closing {
                        send(6, json!({"op":"findClose","view":1,"query":2}));
                        closing = true;
                    }
                }
            }
        }
        if let Some(image) = host.take_frame() {
            assert_eq!(image.frame.size, size);
            let text = image
                .frame
                .rows
                .iter()
                .flat_map(|r| &r.cells)
                .map(|c| c.text.as_str())
                .collect::<String>();
            if image.find_query == Some(2) && !stepped {
                assert!(held.replace(image.serial).is_none());
                send(3, json!({"op":"findStep","view":1,"query":2,"newer":false}));
                send(4, json!({"op":"foreground","view":1}));
            } else if !old
                && image.find_query == Some(2)
                && image.frame.first < 0
                && image.crop == 0
                && image
                    .highlights
                    .iter()
                    .any(|h| h.kind == 3 && h.end - h.start == 4)
            {
                assert!(held.replace(image.serial).is_none());
                send(5, json!({"op":"foreground","view":1}));
            } else {
                dismissed |= closing && image.find_query.is_none() && image.highlights.is_empty();
                host.presented(image.binding, image.serial);
            }
            if ready && !entered && !text.trim().is_empty() {
                let line = "printf '中%s\\n' 文; for i in {1..150}; do echo row; done; printf '中%s finished\\n' 文; exec cat";
                assert_eq!(host.text(f, line, false), OK);
                assert_eq!(
                    host.key(
                        f,
                        VtInput::Physical {
                            key: "ENTER".into(),
                            modifiers: 0
                        }
                    ),
                    OK
                );
                entered = true;
            }
            if !query && text.contains("中文 finished") && image.frame.history > 100 {
                send(
                    2,
                    json!({"op":"find","view":1,"binding":1,"attempt":1,"paneSample":0,"coveredRows":3,"text":"中文"}),
                );
                query = true;
            }
        }
        if closed && dismissed && !shutdown {
            host.shutdown();
            shutdown = true;
        }
        assert!(Instant::now() < deadline);
    }
    assert!(shutdown);
}

#[test]
fn settings_and_diagnostics_use_the_supplied_directories_without_a_saved_host_store() {
    let home = std::env::temp_dir().join(format!("moke-options-{}", crate::new_id().unwrap()));
    std::fs::create_dir(&home).unwrap();
    let settings = home.join("settings");
    let crashes = home.join("crashes");
    for pass in 0..3 {
        let (tx, rx) = channel::sync_channel(1);
        let profile = Profile {
            settings: settings.clone(),
            crashes: crashes.clone(),
            build: None,
        };
        let host = Host::with_profile(
            Bell(tx),
            String::new(),
            Some(home.clone()),
            Some(profile),
            || None,
        )
        .unwrap();
        let mut id = 0;
        let mut call = |body: Value| {
            id += 1;
            assert_eq!(host.command(id, &serde_json::to_vec(&body).unwrap()), OK);
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut bytes = [0; 4096];
            loop {
                rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap();
                let mut n = 0;
                while host.poll(&mut bytes, &mut n) == OK {
                    let reply: Value = serde_json::from_slice(&bytes[..n]).unwrap();
                    if reply["id"] == id {
                        return reply;
                    }
                }
            }
        };
        let menu = call(json!({"op":"shells"}));
        let automatic = &menu["data"]["automatic"];
        assert_eq!(*automatic, format!("unix:{}", profile::TEST_SHELL));
        let read = call(json!({"op":"settings"}));
        if pass == 0 {
            assert_eq!(read["data"]["defaultShell"], Value::Null);
            assert_eq!(
                call(json!({"op":"set","patch":{"defaultShell":automatic,"tmuxScroll":false}}))["status"],
                "ok"
            );
            assert_eq!(
                call(
                    json!({"op":"set","patch":{"defaultShell":"unix:/missing","tmuxScroll":true}})
                )["code"],
                "missing"
            );
        } else if pass == 1 {
            assert_eq!(read["data"]["defaultShell"], *automatic);
            assert_eq!(read["data"]["tmuxScroll"], false);
            std::fs::write(settings.join("settings.json"), b"{").unwrap();
        } else {
            assert_eq!(read["code"], "read");
            assert_eq!(
                call(json!({"op":"set","patch":{"font":32}}))["code"],
                "read"
            );
            assert_eq!(std::fs::read(settings.join("settings.json")).unwrap(), b"{");
        }
        assert_eq!(call(json!({"op":"crashes"}))["data"]["reports"], json!([]));
        assert_eq!(
            call(json!({"op":"crashNotice"}))["data"],
            json!({"reportId":null})
        );
        assert_ne!(
            call(json!({"op":"deleteCrash","reportId":"../settings"}))["status"],
            "ok"
        );
        host.shutdown();
    }
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn appearance_changes_repaint_live_and_hidden_unix_sessions() {
    let home = std::env::temp_dir().join(format!("moke-colors-{}", crate::new_id().unwrap()));
    std::fs::create_dir(&home).unwrap();
    let (tx, rx) = channel::sync_channel(1);
    let profile = Profile {
        settings: home.join("settings"),
        crashes: home.join("crashes"),
        build: None,
    };
    let host = Host::with_profile(
        Bell(tx),
        String::new(),
        Some(home.clone()),
        Some(profile),
        || Some(temporary()),
    )
    .unwrap();
    let size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 18,
    };
    let focus = |view, binding| Focus {
        view,
        binding,
        attempt: view,
        question: 0,
    };
    let send = |id, body| assert_eq!(host.command(id, &serde_json::to_vec(&body).unwrap()), OK);
    let mut ready = 0;
    let mut expect = |view, binding, scheme, high| {
        let until = Instant::now() + Duration::from_secs(12);
        let table = crate::colors::palette(scheme, "").table();
        let mut seen = false;
        while !seen || ready < view {
            rx.recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap();
            let mut n = 0;
            let mut bytes = [0; 4096];
            while host.poll(&mut bytes, &mut n) == OK {
                let v: Value = serde_json::from_slice(&bytes[..n]).unwrap();
                if let Some(id) = v["id"].as_u64() {
                    assert_eq!(v["status"], "ok", "{v}");
                    if id <= 2 {
                        ready = id;
                    }
                }
            }
            if let Some(image) = host.take_frame() {
                host.presented(image.binding, image.serial);
                if (image.view, image.binding) == (view, binding) {
                    assert_eq!(image.frame.size, size);
                    seen = image.frame.colors[256..258] == table[256..258]
                        && image.high_contrast == high;
                }
            }
        }
    };
    assert_eq!(host.appearance(false, true), OK);
    assert_eq!(host.surface(focus(1, 1), size), OK);
    assert_eq!(host.current(focus(1, 1)), OK);
    send(1, json!({"op":"open","view":1}));
    expect(1, 1, "default_light", true);
    assert_eq!(host.withdraw(focus(1, 1)), OK);
    assert_eq!(host.surface(focus(2, 2), size), OK);
    assert_eq!(host.current(focus(2, 2)), OK);
    send(2, json!({"op":"open","view":2}));
    expect(2, 2, "default_light", true);
    send(
        3,
        json!({"op":"set","patch":{"schemeLight":"alucard","schemeDark":"dracula","highContrast":false}}),
    );
    // Either the user or the system asks for it.
    expect(2, 2, "alucard", true);
    assert_eq!(host.appearance(false, false), OK);
    expect(2, 2, "alucard", false);
    assert_eq!(host.appearance(true, true), OK);
    expect(2, 2, "dracula", true);
    assert_eq!(host.appearance(true, false), OK);
    assert_eq!(host.withdraw(focus(2, 2)), OK);
    assert_eq!(host.surface(focus(1, 3), size), OK);
    assert_eq!(host.current(focus(1, 3)), OK);
    expect(1, 3, "dracula", false);
    send(
        4,
        json!({"op":"set","patch":{"schemeDark":"nord","highContrast":true}}),
    );
    expect(1, 3, "nord", true);
    assert_eq!(host.appearance(false, false), OK);
    expect(1, 3, "alucard", true);
    // One that has ended is still looked at.
    assert_eq!(host.text(focus(1, 3), "exit", false), OK);
    let enter = VtInput::Physical {
        key: "ENTER".into(),
        modifiers: 0,
    };
    assert_eq!(host.key(focus(1, 3), enter), OK);
    let until = Instant::now() + Duration::from_secs(12);
    let mut ended = false;
    while !ended {
        rx.recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap();
        let (mut bytes, mut n) = ([0; 4096], 0);
        while host.poll(&mut bytes, &mut n) == OK {
            let v: Value = serde_json::from_slice(&bytes[..n]).unwrap();
            ended |= v["event"] == "session" && v["value"]["phase"] == "ended";
        }
        if let Some(image) = host.take_frame() {
            host.presented(image.binding, image.serial);
        }
    }
    assert_eq!(host.appearance(true, false), OK);
    expect(1, 3, "nord", true);
    drop(host);
    std::fs::remove_dir_all(home).unwrap();
}

/// A host without a window, and the last session event of each view.
struct Probe {
    host: Host<Bell>,
    rx: channel::Receiver<()>,
    home: PathBuf,
    id: u64,
    replies: HashMap<u64, Value>,
    rows: HashMap<u64, Value>,
    /// The sections of the list, each with its name and its views.
    sections: Vec<String>,
    tabs: Value,
    /// The views that are gone.
    gone: Vec<u64>,
    /// What the last picture says, and of which view.
    shown: (u64, String),
    bound: Option<Focus>,
    /// The serial of that picture, and whether a program has the mouse.
    drawn: (u64, bool),
    /// The questions about a paste, and the notices that they are over.
    asked: Vec<Value>,
    copies: Vec<Value>,
    fallbacks: Vec<Value>,
    /// What went wrong without anyone having asked.
    failed: Vec<Value>,
}

impl Probe {
    fn new(name: &str) -> Self {
        Self::with_store(name, || Some(temporary()))
    }
    fn with_store(
        name: &str,
        open: impl Fn() -> Option<crate::control::Store> + Send + Sync + 'static,
    ) -> Self {
        Self::with_settings(name, open, false)
    }
    fn with_settings(
        name: &str,
        open: impl Fn() -> Option<crate::control::Store> + Send + Sync + 'static,
        persistent: bool,
    ) -> Self {
        let home = std::env::temp_dir().join(format!("moke-{name}-{}", crate::new_id().unwrap()));
        std::fs::create_dir_all(home.join("api")).unwrap();
        let (tx, rx) = channel::sync_channel(1);
        let profile = persistent.then(|| Profile {
            settings: home.join("settings"),
            crashes: home.join("crashes"),
            build: None,
        });
        let host =
            Host::with_profile(Bell(tx), String::new(), Some(home.clone()), profile, open).unwrap();
        assert_eq!(host.appearance(true, false), OK);
        Self {
            host,
            rx,
            home: home.canonicalize().unwrap(),
            id: 0,
            replies: HashMap::new(),
            rows: HashMap::new(),
            sections: vec![],
            tabs: Value::Null,
            gone: vec![],
            shown: Default::default(),
            bound: None,
            drawn: (0, false),
            asked: vec![],
            copies: vec![],
            fallbacks: vec![],
            failed: vec![],
        }
    }
    fn send(&mut self, body: Value) -> u64 {
        self.id += 1;
        let body = serde_json::to_vec(&body).unwrap();
        assert_eq!(self.host.command(self.id, &body), OK);
        self.id
    }
    fn until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !done(self) {
            let left = deadline.saturating_duration_since(Instant::now());
            let seen = self.rx.recv_timeout(left);
            assert!(
                seen.is_ok(),
                "{what}: {:?} {:?} {:?} {:?}",
                self.failed,
                self.shown,
                self.rows,
                self.replies
            );
            let (mut bytes, mut n) = ([0; 8192], 0);
            while self.host.poll(&mut bytes, &mut n) == OK {
                let mut event: Value = serde_json::from_slice(&bytes[..n]).unwrap();
                if let Some(id) = event["id"].as_u64() {
                    self.replies.insert(id, event);
                } else if event["event"] == "session" {
                    let view = event["view"].as_u64().unwrap();
                    self.rows.insert(view, event["value"].take());
                } else if event["event"] == "tabs" {
                    self.tabs = event["value"].take();
                } else if event["event"] == "sections" {
                    let sections = event["value"].as_array().unwrap().iter();
                    let line =
                        |s: &Value| format!("{}:{}", s["name"].as_str().unwrap(), s["views"]);
                    self.sections = sections.map(line).collect();
                } else if event["event"] == "error" {
                    self.failed.push(event["code"].take());
                } else if event["event"] == "fallback" {
                    self.fallbacks.push(event["value"].take());
                } else if event["event"] == "programCopy" {
                    self.copies.push(event["value"].take());
                } else if event["event"] == "pasteConfirm" {
                    self.asked.push(event["value"].take());
                } else if event["event"] == "exit" {
                    let view = event["view"].as_u64().unwrap();
                    self.gone.push(view);
                    self.rows.remove(&view);
                }
            }
            while let Some(image) = self.host.take_frame() {
                self.host.presented(image.binding, image.serial);
                let cells = image.frame.rows.iter().flat_map(|row| &row.cells);
                self.shown = (image.view, cells.map(|c| c.text.as_str()).collect());
                let frame = &image.frame;
                self.drawn = (image.serial, frame.modes.mouse);
                if done(self) {
                    return;
                }
            }
        }
    }
    /// Opens a shell of this computer and shows it.
    fn shell(&mut self, view: u64) -> Focus {
        assert_eq!(self.call(json!({"op":"open","view":view}))["status"], "ok");
        self.show(view)
    }
    fn second_surface(&mut self) -> Focus {
        assert_eq!(self.call(json!({"op":"open","view":2}))["status"], "ok");
        self.id += 1;
        let other = Focus {
            view: 2,
            binding: self.id,
            attempt: self.rows[&2]["attempt"].as_u64().unwrap(),
            question: 0,
        };
        assert_eq!(self.host.surface(other, INITIAL_SIZE), OK);
        self.until("second surface", |p| p.shown.0 == 2);
        other
    }
    fn show(&mut self, view: u64) -> Focus {
        self.id += 1;
        let focus = Focus {
            view,
            binding: self.id,
            attempt: self.rows[&view]["attempt"].as_u64().unwrap(),
            question: 0,
        };
        let size = Size {
            cols: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 18,
        };
        if let Some(old) = self.bound.replace(focus) {
            assert_eq!(self.host.withdraw(old), OK);
        }
        assert_eq!(self.host.surface(focus, size), OK);
        assert_eq!(self.host.current(focus), OK);
        focus
    }
    fn enter(&self, focus: Focus, line: &str) {
        if !line.is_empty() {
            assert_eq!(self.host.text(focus, line, false), OK);
        }
        let key = VtInput::Physical {
            key: "ENTER".into(),
            modifiers: 0,
        };
        assert_eq!(self.host.key(focus, key), OK);
    }
    /// The program in it answers what is typed.
    fn answers(&mut self, focus: Focus, word: &str) {
        self.enter(focus, &format!("echo {word}''ed"));
        let said = format!("{word}ed");
        self.until(word, |p| {
            p.shown.0 == focus.view && p.shown.1.contains(&said)
        });
    }
    /// Quits, and says how long it took until nothing was left.
    fn quit(&mut self) -> Duration {
        let begun = Instant::now();
        self.host.shutdown();
        while !self.host.drained() {
            let _ = self.rx.recv_timeout(Duration::from_millis(50));
            let (mut bytes, mut n) = ([0; 8192], 0);
            while self.host.poll(&mut bytes, &mut n) == OK {}
            assert!(begun.elapsed().as_secs() < 20, "does not end");
        }
        begun.elapsed()
    }
    fn call(&mut self, body: Value) -> Value {
        let id = self.send(body);
        self.until("no reply", |p| p.replies.contains_key(&id));
        self.replies.remove(&id).unwrap()
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.host.shutdown();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

#[test]
fn rows_take_their_words_from_the_shared_rule() {
    let mut p = Probe::new("rows");
    let shell = profile::TEST_SHELL.rsplit('/').next().unwrap();
    let home = p.home.to_str().unwrap().to_owned();
    for view in [1, 2] {
        assert_eq!(p.call(json!({"op":"open","view":view}))["status"], "ok");
        let focus = Focus {
            view,
            binding: view,
            attempt: view,
            question: 0,
        };
        let size = Size {
            cols: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 18,
        };
        assert_eq!(p.host.surface(focus, size), OK);
        assert_eq!(p.host.current(focus), OK);
        // At home its name tells a shell apart, not the last part of the path.
        p.until("at home", |p| {
            p.rows.get(&view).is_some_and(|row| row["idle"] == home)
        });
        if view == 2 {
            assert_eq!(p.rows[&1]["title"], shell);
            assert_eq!(p.rows[&2]["title"], format!("{shell} (2)"));
            assert_eq!(p.host.text(focus, "cd api", false), OK);
            let enter = VtInput::Physical {
                key: "ENTER".into(),
                modifiers: 0,
            };
            assert_eq!(p.host.key(focus, enter), OK);
            p.until("in a folder", |p| p.rows[&2]["title"] == "api");
        }
    }
    // What the editor starts from is the user's own part of the title.
    p.call(json!({"op":"rename","view":2,"title":"Debug"}));
    p.until("renamed", |p| p.rows[&2]["title"] == "Debug");
    assert_eq!(p.rows[&2]["userTitle"], "Debug");
    assert_eq!(p.rows[&2]["automaticTitle"], "api");
}

#[test]
fn a_row_tells_what_goes_on_while_nobody_looks() {
    let mut p = Probe::new("marks");
    let shows = |mark: &'static str, detail: &'static str| {
        move |p: &Probe| p.rows[&1]["mark"] == mark && p.rows[&1]["detail"] == detail
    };
    let first = p.shell(1);
    p.answers(first, "work");
    p.enter(first, "sleep 1");
    // For a moment it is still a copy of the shell.
    p.until("runs", |p| {
        p.rows[&1]["detail"] == "running" && p.rows[&1]["program"] == "sleep"
    });
    p.shell(2);
    p.until("ended", shows("unread", "finished"));
    let first = p.show(1);
    p.until("looked at", shows("none", "directory"));

    // The window is still there to see, but the user is somewhere else.
    let done = "\\033]7501;state=done:app=build:msg=T0s\\007";
    let gone = "\\033]7501;state=clear\\007";
    p.enter(first, "sleep 1; printf '\\007'");
    p.host.activity(0, 0, false);
    p.until("bell", shows("attention", "bell"));
    assert!(p.shown.1.contains("sleep 1; printf"));
    p.host.activity(1, 0, false);
    p.until("heard", shows("none", "directory"));
    p.enter(
        first,
        &format!("sleep 1; printf '{done}'; read -r x; printf '{gone}'"),
    );
    p.host.activity(0, 0, false);
    p.until("done", shows("unread", "done"));
    let row = p.rows[&1].clone();
    assert_eq!(
        (&row["program"], &row["message"]),
        (&json!("build"), &json!("OK"))
    );
    std::thread::sleep(Duration::from_millis(1200));
    p.call(json!({"op":"shells"}));
    assert_eq!(p.rows[&1]["mark"], "unread", "it stays while nobody looks");
    p.host.activity(2, 0, false);
    p.until("read", |p| p.rows[&1]["mark"] == "none");
    p.enter(first, "");
    p.until("at the prompt", shows("none", "directory"));

    // One that was killed takes back nothing. What it needed is over all the same, whatever
    // else is written there.
    let needs = "printf '\\033]7501;state=blocked:app=build\\007'";
    p.enter(
        first,
        &format!("(sleep 4; echo la''te) & sh -c \"{needs}; sleep 2; kill -9 \\$\\$\""),
    );
    p.until("needs the user", shows("attention", "blocked"));
    p.until("killed", shows("none", "directory"));
    p.until("written later", |p| p.shown.1.contains("late"));
    std::thread::sleep(Duration::from_millis(400));
    p.call(json!({"op":"shells"}));
    assert_eq!(p.rows[&1]["mark"], "none", "still over");

    // A program tells what it does in its title. That of a shell at its prompt says less.
    // A separate foreground job owns the title. A read in the login
    // shell itself would already count as being back at the prompt.
    p.enter(
        first,
        r#"sh -c 'printf "\033]0;Index tests\007"; read -r x'"#,
    );
    p.until("title", |p| p.rows[&1]["title"] == "Index tests");
    p.enter(first, "");
    p.until("own words again", |p| p.rows[&1]["title"] != "Index tests");
    p.enter(first, "exit");
    p.until("over", shows("ended", "ended"));
}

#[test]
fn an_unnamed_host_does_not_retitle_an_older_destination() {
    let mut p = Probe::new("unnamed");
    let mut edit = json!({"op":"saveHost","address":"127.0.0.1","port":1,"user":"u"});
    let host = p.call(edit.clone())["data"].clone();
    let reply = p.call(json!({"op":"open","view":1,"host":host}));
    assert_eq!(reply["status"], "error");
    for key in ["id", "source", "revision"] {
        edit[key] = host[key].clone();
    }
    edit["address"] = "moved.invalid".into();
    assert_eq!(p.call(edit)["status"], "ok");
    p.until("old endpoint", |p| {
        p.rows
            .get(&1)
            .is_some_and(|row| row["endpoint"] == "u@127.0.0.1:1")
    });
    assert_eq!(p.rows[&1]["title"], "127.0.0.1");
    p.quit();
}

#[test]
fn sessions_stand_with_their_host_behind_the_one_they_were_opened_from() {
    let mut p = Probe::new("sections");
    p.shell(1);
    assert_eq!(p.call(json!({"op":"open","view":2}))["status"], "ok");
    assert_eq!(
        p.call(json!({"op":"open","view":3,"after":1}))["status"],
        "ok"
    );
    p.until("behind the first", |p| p.sections == [":[1,3,2]"]);
    // Two hosts with the same address are two hosts. Nobody listens there.
    let address = "127.0.0.1";
    let open = |p: &mut Probe, view: u64, name: &str| {
        let host = json!({"op":"saveHost","address":address,"port":1,"user":"u","name":name});
        let card = p.call(host)["data"].clone();
        let reply = p.call(json!({"op":"open","view":view,"host":card,"after":1}));
        assert_eq!(reply["status"], "error");
        card
    };
    let web = open(&mut p, 4, "web");
    open(&mut p, 5, "");
    p.until("a section each", |p| {
        p.sections == [":[1,3,2]", "web:[4]", "127.0.0.1:[5]"]
    });
    let mut renamed = json!({"op":"saveHost","name":"cedar"});
    for key in [
        "id", "source", "revision", "address", "port", "user", "auth",
    ] {
        renamed[key] = web[key].clone();
    }
    let reply = p.call(renamed.clone());
    assert_eq!(reply["status"], "ok", "{reply}");
    p.until("new name", |p| p.sections[1] == "cedar:[4]");
    assert!(p.rows[&4]["endpoint"].is_null());
    let mut moved = renamed;
    moved["revision"] = reply["data"]["revision"].clone();
    moved["address"] = "another.invalid".into();
    let reply = p.call(moved);
    assert_eq!(reply["status"], "ok", "{reply}");
    let original = format!("u@{address}:1");
    p.until("original destination", |p| {
        p.rows[&4]["endpoint"] == original && p.rows[&4]["reason"] == "conflict"
    });
    // Its session outlives the host, under the name that it had.
    let mut deleted = reply["data"].clone();
    deleted["op"] = "deleteHost".into();
    assert_eq!(p.call(deleted)["status"], "ok");
    p.until("deleted destination", |p| {
        p.rows[&4]["endpoint"] == original && p.rows[&4]["reason"] == "missing"
    });
    p.call(json!({"op":"open","view":6,"after":1}));
    p.until("the name it had", |p| {
        p.sections == [":[1,6,3,2]", "cedar:[4]", "127.0.0.1:[5]"]
    });
    assert_eq!(p.call(json!({"op":"close","view":4}))["status"], "ok");
    p.until("last one gone", |p| {
        p.sections == [":[1,6,3,2]", "127.0.0.1:[5]"]
    });
    // A closed one can come back for a while. Until then it is in no section, and then in its place.
    assert_eq!(p.call(json!({"op":"close","view":3}))["data"]["undo"], true);
    p.until("closed", |p| p.sections[0] == ":[1,6,2]");
    assert_eq!(p.call(json!({"op":"undo","view":3}))["status"], "ok");
    p.until("back in its place", |p| p.sections[0] == ":[1,6,3,2]");
    let attempt = p.rows[&1]["attempt"].clone();
    let copy = json!({"op":"open","view":7,"duplicate":1,"sourceAttempt":attempt});
    assert_eq!(p.call(copy)["status"], "ok");
    p.until("behind its original", |p| p.sections[0] == ":[1,7,6,3,2]");
}

#[test]
fn a_host_that_refuses_is_told_apart_from_one_that_hung_up() {
    let mut p = Probe::new("refused");
    let refusing = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = refusing.local_addr().unwrap().port();
    drop(refusing);
    let host = json!({"op":"saveHost","user":"u","address":"127.0.0.1","port":port,"tmux":false});
    let mut saved = p.call(host);
    assert_eq!(saved["status"], "ok", "{saved}");
    let card = saved["data"].take();
    for body in [
        json!({"op":"open","view":1,"host":card}),
        json!({"op":"restart","view":1}),
    ] {
        let reply = p.call(body);
        assert_eq!(reply["code"], "hostRefused", "{reply}");
        let row = &p.rows[&1];
        assert_eq!(
            (&row["phase"], &row["stage"], &row["reason"]),
            (
                &json!("failed"),
                &json!("disconnected"),
                &json!("hostRefused")
            )
        );
        assert!(row["failureDetail"].is_string(), "{row}");
    }
}

/// What an attempt found out goes with it. One that never began has only its reason to tell.
#[test]
fn a_session_that_is_not_tried_again_says_only_why() {
    let mut p = Probe::new("untried");
    let refusing = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = refusing.local_addr().unwrap().port();
    drop(refusing);
    let host = json!({"op":"saveHost","user":"u","address":"127.0.0.1","port":port,"tmux":false});
    let mut card = p.call(host)["data"].take();
    let reply = p.call(json!({"op":"open","view":1,"host":card}));
    assert_eq!(reply["code"], "hostRefused", "{reply}");
    assert!(p.rows[&1]["failureDetail"].is_string(), "{:?}", p.rows);
    let attempt = p.rows[&1]["attempt"].clone();
    card["op"] = "deleteHost".into();
    assert_eq!(p.call(card)["status"], "ok");
    for _ in 0..2 {
        p.rows.clear();
        let reply = p.call(json!({"op":"restart","view":1}));
        assert_eq!(reply["code"], "missing", "{reply}");
        p.until("told again", |p| p.rows.contains_key(&1));
        let row = &p.rows[&1];
        assert_eq!(
            (&row["attempt"], &row["stage"], &row["reason"]),
            (&attempt, &json!("disconnected"), &json!("missing"))
        );
        assert_eq!(row["phase"], "failed");
        assert!(row["failureDetail"].is_null(), "{row}");
    }
}

#[test]
fn a_frame_shows_the_echo_that_is_expected() {
    use moke_kernel::{control::OperationId, session::Local};
    use moke_vt::engine::{Mutation, Shadow, ShadowCell};
    let size = Size {
        cols: 20,
        rows: 4,
        cell_width: 8,
        cell_height: 18,
    };
    let kernel = moke_kernel::Kernel::new();
    kernel.handle().block_on(async {
        let op = OperationId {
            instance: kernel.port.instance(),
            serial: 1,
        };
        let (membership, connector) = Local::preview(b"$ ".to_vec()).unwrap().link();
        let seed = crate::session::seed(
            "local-1".into(),
            size,
            moke_domain::colors::palette("default", "").table(),
        );
        let admitted = kernel
            .port
            .open_session(op, seed, membership, connector)
            .await;
        assert_eq!(admitted, Ok(moke_kernel::control::Admission::Accepted));
        let session = kernel.port.session(op).await.unwrap().unwrap();
        let shown = session
            .turn(move |d| {
                let cell = ShadowCell {
                    row: 1,
                    col: 3,
                    text: Some('a'),
                    style: moke_vt::Style {
                        fg: -1,
                        bg: -1,
                        underline: -1,
                        flags: 0,
                        protected: false,
                    },
                };
                let shadow = Shadow {
                    cursor: None,
                    cells: vec![cell],
                };
                let id = "local-1".to_owned();
                let expected = Mutation::Shadow(Some(shadow));
                d.terminal().apply_mutation(id.clone(), expected).unwrap();
                let read = crate::find::read_frame(d, id, 1, size, false, None, false).unwrap();
                read.frame.rows[1].cells[3].text.to_string()
            })
            .await
            .unwrap();
        assert_eq!(shown, "a");
        // What cannot be registered, for its size or for another reason, is shown all the same.
        let read = session
            .turn(move |d| {
                let other = "local-2".to_owned();
                crate::find::read_frame(d, other, 1, size, false, None, false).unwrap()
            })
            .await
            .unwrap();
        assert!(read.frozen.is_err());
        let focus = Focus::default();
        let (image, drawn) =
            mouse::Mouse::default().image(focus, 0, 7, read.frame, read.frozen.ok(), 0);
        assert_eq!((image.serial, image.frame.rows.len()), (7, 4));
        assert!(drawn.is_none());
    });
}

/// A store that answers nothing about hosts and keys until it is let go, as one does whose key is
/// locked away until the user has typed a password.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<bool>, std::sync::Condvar)>);

impl Gate {
    fn shut(&self, shut: bool) {
        *self.0.0.lock().unwrap() = shut;
        self.0.1.notify_all();
    }
    fn probe(&self, name: &str) -> Probe {
        let gate = self.clone();
        Probe::with_store(name, move || {
            let gate = gate.clone();
            let mut store = temporary();
            Some(Box::new(move |call, claim| {
                if !matches!(call, StoreCall::Seal { .. }) {
                    let (shut, changed) = &*gate.0;
                    drop(changed.wait_while(shut.lock().unwrap(), |shut| *shut));
                }
                store(call, claim)
            }))
        })
    }
}

/// Lets a stuck store go also when an assertion fails, so that its thread ends.
struct Opened(Gate);
impl Drop for Opened {
    fn drop(&mut self) {
        self.0.shut(false);
    }
}

fn telnet(port: u16) -> Value {
    json!({"op":"saveHost","protocol":"telnet","user":"","address":"127.0.0.1","port":port,"tmux":false})
}

#[test]
fn a_keyring_that_does_not_answer_holds_up_nothing_else() {
    let gate = Gate::default();
    let mut p = gate.probe("locked");
    let saved = p.call(telnet(9))["data"].take();
    let first = p.shell(1);
    p.answers(first, "before");
    gate.shut(true);
    let _opened = Opened(gate);
    // None of these has an answer as long as the store has none.
    let list = p.send(json!({"op":"hosts"}));
    let open = p.send(json!({"op":"open","view":2,"host":saved}));
    p.answers(first, "during");
    // The second row already has a slot, even while waiting for the keyring.
    let closed = p.call(json!({"op":"close","view":1,"requireUndo":true}));
    assert_eq!(closed["data"]["undo"], true);
    assert_eq!(p.call(json!({"op":"undo","view":1}))["status"], "ok");
    let restored = p.show(1);
    p.answers(restored, "retained");
    let second = p.shell(3);
    p.answers(second, "another");
    let first = p.show(1);
    p.answers(first, "back");
    assert_eq!(p.call(json!({"op":"close","view":1}))["data"]["undo"], true);
    assert_eq!(p.call(json!({"op":"undo","view":1}))["status"], "ok");
    let second = p.show(3);
    p.answers(second, "still");
    assert!(!p.replies.contains_key(&list) && !p.replies.contains_key(&open));
    let closing = p.call(json!({"op":"close","view":2,"requireUndo":true}));
    assert_eq!(closing["data"]["undo"], false, "{closing}");
    let failed = p.call(json!({"op":"open","view":4,"shell":"missing"}));
    assert_eq!(failed["code"], "launch.missing");
    let closing = p.call(json!({"op":"close","view":4,"requireUndo":true}));
    assert_eq!(closing["data"]["undo"], false, "{closing}");
    let took = p.quit();
    assert!(took < Duration::from_secs(8), "{took:?}");
}

#[test]
fn a_program_that_reads_nothing_holds_up_nothing_else() {
    let mut p = Probe::new("deaf");
    let first = p.shell(1);
    p.enter(first, "stty raw -echo; printf 'de''af'; sleep 60");
    p.until("deaf", |p| p.shown.1.contains("deaf"));
    let long = "x".repeat(1 << 19);
    assert_eq!(p.host.text(first, &long, true), OK);
    let second = p.shell(2);
    p.answers(second, "another");
    let first = p.show(1);
    assert_eq!(p.host.text(first, &long, true), OK);
    // Closing ends a paste on its way.
    let begun = Instant::now();
    assert_eq!(p.call(json!({"op":"close","view":1}))["status"], "ok");
    assert!(
        begun.elapsed() < Duration::from_secs(4),
        "{:?}",
        begun.elapsed()
    );
    let third = p.shell(3);
    p.enter(third, "stty raw -echo; printf 'de''af'; sleep 60");
    p.until("deaf", |p| p.shown.0 == 3 && p.shown.1.contains("deaf"));
    assert_eq!(p.host.text(third, &long, true), OK);
    let took = p.quit();
    assert!(took < Duration::from_secs(8), "{took:?}");
}

#[test]
fn what_was_waited_for_does_not_come_back_after_it_was_given_up() {
    let gate = Gate::default();
    let mut p = gate.probe("late");
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let saved = p.call(telnet(server.local_addr().unwrap().port()))["data"].take();
    gate.shut(true);
    let _opened = Opened(gate.clone());
    let cancelled = p.send(json!({"op":"open","view":1,"host":saved}));
    assert_eq!(p.host.cancel(cancelled), OK);
    p.until("cancelled", |p| p.replies.contains_key(&cancelled));
    assert_eq!(p.replies[&cancelled]["status"], "cancelled");
    let closed = p.send(json!({"op":"open","view":2,"host":saved}));
    // One pane is opened once.
    let again = p.call(json!({"op":"restart","view":2}));
    assert_eq!(again["code"], "busy", "{again}");
    let again = p.call(json!({"op":"open","view":2,"host":saved}));
    assert_eq!(again["code"], "already_open", "{again}");
    assert_eq!(p.call(json!({"op":"close","view":2}))["status"], "ok");
    p.until("closed", |p| p.replies.contains_key(&closed));
    assert_eq!(p.replies[&closed]["status"], "closed");
    assert_eq!(p.gone, [1, 2]);
    gate.shut(false);
    // By then the answers of the store have come.
    assert_eq!(p.call(json!({"op":"hosts"}))["status"], "ok");
    p.shell(3);
    assert!(
        !p.rows.contains_key(&1) && !p.rows.contains_key(&2),
        "{:?}",
        p.rows
    );
    server.set_nonblocking(true).unwrap();
    assert!(server.accept().is_err(), "connected all the same");
}

#[test]
fn changes_of_a_host_are_made_in_the_order_they_were_asked_for() {
    let gate = Gate::default();
    let mut p = gate.probe("order");
    for round in 0..8 {
        let card = p.call(telnet(23))["data"].take();
        let mut saved = telnet(23);
        for key in ["source", "id", "revision"] {
            saved[key] = card[key].clone();
        }
        let mut delete = saved.clone();
        delete["op"] = "deleteHost".into();
        saved["name"] = format!("edited {round}").into();
        gate.shut(true);
        let _opened = Opened(gate.clone());
        // Only the first one can still find what it was asked to change.
        let (first, second) = if round % 2 == 0 {
            (p.send(saved), p.send(delete))
        } else {
            (p.send(delete), p.send(saved))
        };
        let list = p.send(json!({"op":"hosts"}));
        gate.shut(false);
        p.until("all three", |p| {
            [first, second, list]
                .iter()
                .all(|id| p.replies.contains_key(id))
        });
        assert_eq!(p.replies[&first]["status"], "ok", "{:?}", p.replies);
        let refused = if round % 2 == 0 {
            "conflict"
        } else {
            "missing"
        };
        assert_eq!(p.replies[&second]["code"], refused, "{:?}", p.replies);
        // It was asked for last and knows of both.
        let hosts = p.replies[&list]["data"]["hosts"]
            .as_array()
            .unwrap()
            .clone();
        let edited = hosts
            .iter()
            .filter(|h| h["name"] == format!("edited {round}"));
        assert_eq!(edited.count(), usize::from(round % 2 == 0), "{hosts:?}");
    }
}

/// Says something to whoever connects, and hangs up when it is told to.
fn greet(server: &std::net::TcpListener, end: &channel::Receiver<()>) {
    use std::io::{Read, Write};
    let (mut stream, _) = server.accept().unwrap();
    stream.write_all(b"said before\r\n").unwrap();
    end.recv().unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let _ = stream.read_to_end(&mut vec![]);
}

/// A listener whose queue is full, so that connecting to it takes until it is given up.
struct Full {
    server: std::net::TcpListener,
    _queued: Vec<std::net::TcpStream>,
}
impl Full {
    fn new(server: std::net::TcpListener) -> Self {
        use std::os::fd::AsRawFd;
        // SAFETY: shortens the queue of a live listener.
        assert_eq!(unsafe { libc::listen(server.as_raw_fd(), 1) }, 0);
        let address = server.local_addr().unwrap();
        let mut queued = vec![];
        while let Ok(stream) =
            std::net::TcpStream::connect_timeout(&address, Duration::from_millis(300))
        {
            queued.push(stream);
            assert!(queued.len() < 200, "the queue has no end");
        }
        Self {
            server,
            _queued: queued,
        }
    }
}

#[test]
fn an_edited_retry_checks_the_view_host_and_revision_before_changing_ports() {
    let mut p = Probe::new("edited-retry");
    let next = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let saved = p.call(telnet(port))["data"].take();
    let (hang_up, end) = channel::channel();
    let greeted = std::thread::spawn(move || greet(&server, &end));
    assert_eq!(
        p.call(json!({"op":"open","view":1,"host":saved}))["status"],
        "ok"
    );
    p.show(1);
    p.until("original screen", |p| p.shown.1.contains("said before"));
    let attempt = p.rows[&1]["attempt"].clone();
    let mut retry = json!({"op":"restart","view":1,"attempt":attempt,"host":saved});
    assert_eq!(p.call(retry.clone())["code"], "stale");
    hang_up.send(()).unwrap();
    p.until("offline", |p| p.rows[&1]["stage"] == "disconnected");
    greeted.join().unwrap();
    retry["attempt"] = json!(9999);
    assert_eq!(p.call(retry.clone())["code"], "stale");
    retry["attempt"] = attempt;
    retry["host"]["id"] = "another".into();
    assert_eq!(p.call(retry.clone())["code"], "invalid");
    retry["host"] = saved.clone();
    retry["host"]["source"] = "config".into();
    assert_eq!(p.call(retry.clone())["code"], "invalid");

    let mut change = telnet(next.local_addr().unwrap().port());
    for key in ["source", "id", "revision"] {
        change[key] = saved[key].clone();
    }
    let edited = p.call(change)["data"].take();
    retry["host"] = saved;
    p.shown = Default::default();
    assert_eq!(p.call(retry.clone())["code"], "conflict");
    p.show(1);
    p.until("old screen after stale edit", |p| {
        p.shown.1.contains("said before")
    });

    retry["host"] = edited;
    let reply = p.call(retry);
    assert_eq!(reply["status"], "ok", "{reply}");
    let (mut stream, _) = next.accept().unwrap();
    std::io::Write::write_all(&mut stream, b"new port\r\n").unwrap();
    p.show(1);
    p.until("new port", |p| p.shown.1.starts_with("new port"));
    assert!(!p.shown.1.contains("said before"));
}

#[test]
fn a_session_that_ended_stays_until_the_next_one_can_be_used() {
    let gate = Gate::default();
    let mut p = gate.probe("again");
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let saved = p.call(telnet(port))["data"].take();
    let (hang_up, end) = channel::channel();
    let greeted = std::thread::spawn(move || {
        greet(&server, &end);
        server
    });
    let reply = p.call(json!({"op":"open","view":1,"host":saved}));
    assert_eq!(reply["status"], "ok", "{reply}");
    hang_up.send(()).unwrap();
    p.show(1);
    let still = |p: &mut Probe, what: &str| {
        p.until(what, |p| {
            p.shown.1.contains("said before") && p.rows[&1]["stage"] == "disconnected"
        });
        p.shown = Default::default();
    };
    still(&mut p, "ended");
    assert_eq!(p.rows[&1]["phase"], "ended");
    let first = p.rows[&1]["attempt"].clone();
    let _opened = Opened(gate.clone());

    // Given up while the host is still looked up.
    gate.shut(true);
    let id = p.send(json!({"op":"restart","view":1}));
    assert_eq!(p.call(json!({"op":"restart","view":1}))["code"], "busy");
    assert_eq!(p.host.cancel(id), OK);
    p.until("given up", |p| p.replies.contains_key(&id));
    assert_eq!(p.replies[&id]["status"], "cancelled");
    gate.shut(false);
    p.show(1);
    still(&mut p, "after a look");
    assert_eq!(p.rows[&1]["attempt"], first);

    // Given up while it is connecting.
    let full = Full::new(greeted.join().unwrap());
    let id = p.send(json!({"op":"restart","view":1}));
    p.until("connecting", |p| p.rows[&1]["stage"] == "connecting");
    let second = p.rows[&1]["attempt"].clone();
    assert_ne!(second, first);
    assert_eq!(p.host.cancel(id), OK);
    p.until("given up", |p| p.replies.contains_key(&id));
    assert_eq!(p.replies[&id]["status"], "cancelled");
    still(&mut p, "after connecting");
    let row = &p.rows[&1];
    assert_eq!(
        (&row["attempt"], &row["phase"], &row["rollbackFrom"]),
        (&first, &json!("ended"), &second)
    );
    assert!(p.gone.is_empty());

    // Refused. The reason belongs to the last attempt, the screen to the one before.
    drop(full.server);
    let reply = p.call(json!({"op":"restart","view":1}));
    assert_eq!(reply["code"], "hostRefused", "{reply}");
    let focus = p.show(1);
    still(&mut p, "after a refusal");
    let row = &p.rows[&1];
    assert_eq!(
        (&row["phase"], &row["reason"]),
        (&json!("failed"), &json!("hostRefused"))
    );
    assert!(row["attempt"].as_u64() > second.as_u64());
    assert_eq!(row["attempt"], focus.attempt);

    // The next one that works takes its place.
    let server = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let talking = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        std::io::Write::write_all(&mut stream, b"new\r\n").unwrap();
        stream
    });
    assert_eq!(p.call(json!({"op":"restart","view":1}))["status"], "ok");
    p.show(1);
    p.until("new", |p| p.shown.1.starts_with("new"));
    assert!(!p.shown.1.contains("said before"));
    drop(talking.join().unwrap());
    assert_eq!(p.call(json!({"op":"close","view":1}))["status"], "ok");
    assert_eq!(p.gone, [1]);
}

#[test]
fn a_program_that_asked_for_the_mouse_gets_the_right_button_too() {
    let mut p = Probe::new("mouse");
    let focus = p.shell(1);
    p.enter(focus, "printf '\\033[?1000h\\033[?1006hre''ady'; exec cat");
    p.until("ready", |p| p.shown.1.contains("ready") && p.drawn.1);
    // The terminal echoes what the program is told.
    for (action, told) in [
        (PointerAction::Down, "^[[<2;5;3M"),
        (PointerAction::Up, "^[[<2;5;3m"),
    ] {
        let event = Pointer {
            action,
            button: 3,
            clicks: 1,
            modifiers: 0,
            col: 4,
            row: 2,
            lines: 0,
        };
        // The confirmation of the picture goes before it in the same queue.
        assert_eq!(p.host.pointer(focus, p.drawn.0, event), OK);
        p.until(told, |p| p.shown.1.contains(told));
    }
}

#[test]
fn what_is_typed_behind_a_paste_arrives_behind_it() {
    let mut p = Probe::new("behind");
    let focus = p.shell(1);
    let long = "x".repeat(300_000);
    let all = long.len() + 3;
    p.enter(
        focus,
        &format!("stty raw -echo; printf re''ady; head -c {all} > got; stty sane; printf do''ne"),
    );
    p.until("ready", |p| p.shown.1.contains("ready"));
    assert_eq!(p.host.text(focus, &long, true), OK);
    for scalar in ['e', 'n', 'd'] {
        assert_eq!(p.host.text(focus, &scalar.to_string(), false), OK);
    }
    // What is typed while the terminal changes back can get lost on the way to the shell.
    p.until("done", |p| p.shown.1.contains("done"));
    p.answers(focus, "after");
    let got = std::fs::read_to_string(p.home.join("got")).unwrap();
    assert_eq!(got.len(), all);
    assert!(got.ends_with("xend"), "{:?}", &got[got.len() - 8..]);
}

#[test]
fn a_shell_that_cannot_start_again_leaves_the_last_one_on_the_screen() {
    let mut p = Probe::new("restart");
    let focus = p.shell(1);
    p.answers(focus, "work");
    p.enter(focus, "exit");
    p.until("ended", |p| p.rows[&1]["phase"] == "ended");
    // It has no folder to start in any more.
    std::fs::remove_dir_all(&p.home).unwrap();
    let reply = p.call(json!({"op":"restart","view":1}));
    assert_eq!(reply["status"], "error", "{reply}");
    // It speaks of a session of this computer, not of a host.
    assert_eq!(reply["code"], "launch.start");
    let missing = json!({"op":"open","view":2,"shell":"unix:/none/such"});
    assert_eq!(p.call(missing)["code"], "launch.missing");
    p.shown = Default::default();
    p.show(1);
    p.until("still there", |p| p.shown.1.contains("worked"));
    assert_eq!(p.rows[&1]["stage"], "disconnected");
}

#[test]
fn a_session_starts_once_the_look_of_the_window_is_known_and_hears_of_changes() {
    let home = std::env::temp_dir().join(format!("moke-look-{}", crate::new_id().unwrap()));
    std::fs::create_dir(&home).unwrap();
    let (tx, rx) = channel::sync_channel(1);
    let host = Host::new(Bell(tx), String::new(), Some(home.clone())).unwrap();
    let mut p = Probe {
        host,
        rx,
        home,
        id: 0,
        replies: HashMap::new(),
        rows: HashMap::new(),
        sections: vec![],
        tabs: Value::Null,
        gone: vec![],
        shown: Default::default(),
        bound: None,
        drawn: (0, false),
        asked: vec![],
        copies: vec![],
        fallbacks: vec![],
        failed: vec![],
    };
    let id = p.send(json!({"op":"open","view":1}));
    // Answered behind it, so that it had its chance.
    for _ in 0..3 {
        assert_eq!(p.call(json!({"op":"shells"}))["status"], "ok");
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(p.call(json!({"op":"shells"}))["status"], "ok");
    assert!(!p.replies.contains_key(&id) && p.rows.is_empty());
    assert_eq!(p.host.appearance(false, false), OK);
    p.until("open", |p| p.replies.contains_key(&id));
    assert_eq!(p.replies[&id]["status"], "ok");
    let focus = p.show(1);
    // The terminal echoes what the program is told.
    let ask = "stty -icanon; printf '\\033]11;?\\007\\033[?2031h'; exec cat";
    p.enter(focus, ask);
    let [r, g, b] = crate::colors::palette("default_light", "").table()[257];
    let light = format!("^[]11;rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}^G");
    p.until("light", |p| p.shown.1.contains(&light));
    assert_eq!(p.host.appearance(true, false), OK);
    p.until("dark now", |p| p.shown.1.contains("^[[?997;1n"));
}

#[test]
fn what_is_typed_behind_a_paste_that_failed_is_not_run() {
    let mut p = Probe::new("failed");
    let focus = p.shell(1);
    p.answers(focus, "before");
    let shared = p.host.shared.clone();
    // Hold the window until everything is in its queue, as it is when someone types fast.
    let fence = shared.frames.lock().unwrap();
    p.host.presented(focus.binding, p.drawn.0);
    // Nothing is left of it to send.
    assert_eq!(p.host.text(focus, "\u{1}\u{2}", true), OK);
    p.enter(focus, "echo ru''n");
    drop(fence);
    // By then all of that has been dealt with.
    std::thread::sleep(Duration::from_millis(300));
    p.answers(focus, "after");
    assert!(!p.shown.1.contains("run"), "{}", p.shown.1);
}

#[test]
fn a_question_that_nobody_shows_does_not_hold_the_keyboard() {
    let mut p = Probe::new("question");
    let focus = p.shell(1);
    // It reads lines and knows nothing of pastes.
    p.enter(focus, "printf re''ady; exec cat");
    p.until("ready", |p| p.shown.1.contains("ready"));
    assert_eq!(p.host.text(focus, "one\ntwo\n", true), OK);
    p.until("asked", |p| !p.asked.is_empty());
    let token = p.asked[0]["token"].clone();
    // Whoever shows it has the keyboard. This key says that nobody does.
    p.enter(focus, "");
    p.until("taken back", |p| p.asked.len() == 2);
    assert_eq!(p.asked[1], json!({"token":token,"closed":true}));
    let decide = json!({"op":"pasteDecision","view":1,"token":token,"accept":true});
    assert_eq!(p.call(decide)["code"], "stale");
    p.enter(focus, "alive");
    p.until("alive", |p| p.shown.1.contains("alive"));
    assert!(!p.shown.1.contains("one") && !p.shown.1.contains("two"));
    // Nor does the question stay when another session is shown.
    assert_eq!(p.host.text(focus, "one\ntwo\n", true), OK);
    p.until("asked", |p| p.asked.last().unwrap()["closed"] != true);
    let token = p.asked.last().unwrap()["token"].clone();
    let second = p.shell(2);
    p.until("over", |p| p.asked.last().unwrap()["closed"] == true);
    assert_eq!(p.asked.last().unwrap()["token"], token);
    p.answers(second, "second");
    let focus = p.show(1);
    // Another paste takes the place of the one that was asked about.
    let mut last = token;
    for _ in 0..2 {
        assert_eq!(p.host.text(focus, "one\ntwo\n", true), OK);
        p.until("asked again", |p| {
            let asked = p.asked.last().unwrap();
            asked["closed"] != true && asked["token"] != last
        });
        last = p.asked.last().unwrap()["token"].clone();
    }
    // A covered window keeps the binding and the outstanding decision.
    p.host.activity(0, 0, true);
    p.call(json!({"op":"shells"}));
    p.host.activity(1, 0, false);
    let decide = json!({"op":"pasteDecision","view":1,"token":last,"accept":true});
    assert_eq!(p.call(decide)["status"], "ok");
    p.until("pasted", |p| {
        p.shown.1.contains("one") && p.shown.1.contains("two")
    });
}

#[test]
fn network_changes_and_resume_are_window_events_without_a_focused_pane() {
    let mut p = Probe::new("network");
    for kind in ["path", "resume"] {
        let result = p.call(json!({"op":"transportEvent","kind":kind}));
        assert_eq!(result["status"], "ok", "{result}");
    }
    p.quit();
}

#[test]
fn control_login_cannot_prompt_for_a_local_shell() {
    let mut p = Probe::new("control");
    let focus = p.shell(1);
    let outcome = p.call(json!({"op":"controlLogin","view":1,"attempt":focus.attempt}));
    assert_eq!(outcome["code"], "stale", "{outcome}");
    p.answers(focus, "continues");
    p.quit();
}

#[test]
fn telnet_menu_changes_live_bytes_but_reconnect_uses_the_saved_pair() {
    use std::io::{Read, Write};
    let mut p = Probe::new("coding");
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let saved = p.call(telnet(server.local_addr().unwrap().port()))["data"].take();
    let open = p.call(json!({"op":"open","view":1,"host":saved}));
    assert_eq!(open["status"], "ok", "{open}");
    server.set_nonblocking(true).unwrap();
    let (mut peer, _) = server.accept().unwrap();
    peer.set_nonblocking(false).unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let focus = p.show(1);
    let change = json!({"op":"telnetCoding","view":1,"attempt":focus.attempt,
        "telnetCharset":"GB18030","telnetBackspace":"CTRL_H"});
    assert_eq!(p.call(change.clone())["status"], "ok");
    p.until("pair", |p| p.rows[&1]["telnetBackspace"] == "CTRL_H");
    assert_eq!(p.rows[&1]["telnetCharset"], "GB18030");
    assert_eq!(p.rows[&1]["host"]["telnetCharset"], "UTF_8");
    peer.write_all(&[0xd6, 0xd0]).unwrap();
    p.until("decoded", |p| p.shown.1.contains('中'));
    assert_eq!(p.host.text(focus, "中", false), OK);
    assert_eq!(
        p.host.key(
            focus,
            VtInput::Physical {
                key: "DEL".into(),
                modifiers: 0
            }
        ),
        OK
    );
    let mut data = vec![];
    let deadline = Instant::now() + Duration::from_secs(5);
    while !data.ends_with(&[0xd6, 0xd0, 8]) {
        assert!(Instant::now() < deadline);
        let mut bytes = [0; 64];
        let n = peer.read(&mut bytes).unwrap();
        assert_ne!(n, 0);
        data.extend_from_slice(&bytes[..n]);
    }
    drop(peer);
    p.until("ended", |p| p.rows[&1]["stage"] == "disconnected");
    assert_eq!(p.call(json!({"op":"restart","view":1}))["status"], "ok");
    assert_eq!(p.call(change)["code"], "stale");
    assert_eq!(p.rows[&1]["telnetCharset"], "UTF_8");
    assert_eq!(p.rows[&1]["telnetBackspace"], "DEL");
    p.quit();
}

#[test]
fn local_shells_report_command_and_session_shell_id() {
    let mut p = Probe::new("shell-id");
    let shells = p.call(json!({"op":"shells"}));
    assert_eq!(shells["status"], "ok");
    let items = shells["data"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let id = items[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(items[0]["command"], profile::TEST_SHELL);
    assert_eq!(shells["data"]["default"], id);
    let focus = p.shell(1);
    assert_eq!(p.rows[&1]["source"], "local");
    assert_eq!(p.rows[&1]["shell"], id);
    let expected = format!("app-{}", crate::app_version());
    p.enter(focus, "echo app-$TERM_PROGRAM_VERSION");
    p.until("shell received the app version", |p| {
        p.shown.1.contains(&expected)
    });
}

#[test]
fn a_closed_tab_reserves_its_number_until_undo_expires() {
    let mut p = Probe::new("undo-marks");
    for view in 1..=3 {
        p.shell(view);
        p.call(json!({"op":"rename","view":view,"title":"work"}));
    }
    p.until("three tabs", |p| p.rows[&3]["title"] == "work (3)");
    assert_eq!(p.call(json!({"op":"close","view":2}))["data"]["undo"], true);
    p.shell(4);
    p.call(json!({"op":"rename","view":4,"title":"work"}));
    p.until("fourth name", |p| p.rows[&4]["userTitle"] == "work");
    assert_eq!(p.rows[&4]["title"], "work (4)");
    assert_eq!(p.call(json!({"op":"undo","view":2}))["status"], "ok");
    p.show(2);
    assert_eq!(p.rows[&2]["title"], "work (2)");
    p.quit();
}

#[test]
fn a_duplicate_starts_in_the_same_directory_and_undo_keeps_the_original_process() {
    let mut p = Probe::new("undo");
    let original = p.shell(1);
    p.enter(original, "cd api && held=preserved && echo here''now");
    p.until("changed directory", |p| p.shown.1.contains("herenow"));
    let duplicated =
        p.call(json!({"op":"open","view":2,"duplicate":1,"sourceAttempt":original.attempt}));
    assert_eq!(duplicated["status"], "ok", "{duplicated}");
    let copy = p.show(2);
    p.enter(copy, "echo directory-$PWD");
    p.until("copy in api", |p| {
        p.shown.0 == 2 && p.shown.1.contains("/api")
    });
    let result = p.call(json!({"op":"close","view":1}));
    assert_eq!(result["data"]["undo"], true);
    assert_eq!(
        p.call(json!({"op":"close","view":2,"requireUndo":true}))["code"],
        "last"
    );
    assert_eq!(p.call(json!({"op":"undo","view":1}))["status"], "ok");
    assert_eq!(p.call(json!({"op":"undo","view":1}))["code"], "expired");
    let back = p.show(1);
    assert_eq!(back.attempt, original.attempt);
    p.enter(back, "echo same-$held");
    p.until("original shell still running", |p| {
        p.shown.1.contains("same-preserved")
    });
    assert_eq!(p.call(json!({"op":"close","view":1}))["data"]["undo"], true);
    p.until("closed shell retired", |p| p.gone.contains(&1));
    assert_eq!(p.call(json!({"op":"undo","view":1}))["code"], "expired");
    p.quit();
}

#[test]
fn link_menu_requires_the_drawn_target_and_never_opens_loopback() {
    let mut p = Probe::new("link");
    let f = p.shell(1);
    p.answers(f, "prompt");
    p.enter(
        f,
        r"printf '\033[2J\033[Hhttps://example.org/a\nhttp://localhost:8000/\n'; exec cat",
    );
    p.until("links", |p| {
        p.shown.1.starts_with("https://example.org/a") && p.shown.1.contains("localhost:8000/")
    });
    let mut args = json!({"op":"link","view":1,"attempt":f.attempt,"binding":f.binding,"serial":p.drawn.0,"x":4,"y":0});
    assert_eq!(
        p.call(args.clone())["data"]["link"],
        json!({"url":"https://example.org/a","opens":true})
    );
    args["y"] = 1.into();
    args["serial"] = p.drawn.0.into();
    let target = "http://localhost:8000/";
    let reply = p.call(args.clone());
    assert_eq!(
        reply["data"]["link"],
        json!({"url":target,"opens":false}),
        "{reply}"
    );
    args["serial"] = p.drawn.0.into();
    args["op"] = "copyLink".into();
    args["url"] = target.into();
    assert_eq!(p.call(args.clone())["data"]["text"], target);
    args["url"] = "https://example.org/a".into();
    assert_eq!(p.call(args.clone())["code"], "stale");
    args["url"] = target.into();
    p.show(1);
    assert_eq!(p.call(args)["code"], "stale");
    p.quit();
}

#[test]
fn clipboard_writes_belong_to_the_foreground_activation_and_pane() {
    let mut p = Probe::new("copy");
    p.host.activity(1, 9, false);
    let f = p.shell(1);
    p.answers(f, "first");
    p.enter(f, r"printf '\033]52;c;b25l\007'");
    p.until("clipboard", |p| !p.copies.is_empty());
    assert_eq!(p.copies[0]["text"], "one");
    assert_eq!(p.copies[0]["window"], 1);
    p.enter(f,r"printf 'start%s\033]52;c;dHdv' marker; read -r x; printf '\007\033]52;c;?\007end%s' marker");
    p.until("split escape", |p| p.shown.1.contains("startmarker"));
    p.host.activity(0, 10, false);
    p.call(json!({"op":"foreground"}));
    p.host.activity(2, 11, false);
    p.call(json!({"op":"foreground"}));
    p.enter(f, "");
    p.until("new activation", |p| p.shown.1.contains("endmarker"));
    p.enter(f, r"printf '\033]52;c;dGhyZWU=\007'");
    p.until("second write", |p| p.copies.len() >= 2);
    assert_eq!(p.copies[1]["text"], "three");
    assert_eq!(p.copies[1]["window"], 2);
    assert_eq!(p.copies[1]["sequence"], 11);
    p.quit();
}

#[test]
fn file_paste_is_one_literal_argument_with_no_submit_and_no_retargeting() {
    let mut p = Probe::new("paths");
    let f = p.shell(1);
    p.answers(f, "started");
    p.host.activity(0, 1, false);
    p.call(json!({"op":"foreground"}));
    p.answers(f, "inactive");
    let name = "中文 $x 'quoted' &.txt";
    let path = p.home.join(name);
    let submit = json!({"op":"dropFiles","view":f.view,"attempt":f.attempt,"binding":f.binding,"paths":[&path]});
    assert_eq!(p.host.text(f, "printf '%s' ", false), OK);
    assert_eq!(p.call(submit.clone())["status"], "ok");
    p.host.activity(2, 2, false);
    p.enter(f, "> receipt; echo all''done");
    p.until("suffix followed the pasted argument", |p| {
        p.shown.1.contains("alldone")
    });
    assert_eq!(
        std::fs::read_to_string(p.home.join("receipt")).unwrap(),
        path.to_str().unwrap()
    );
    let mut bad = submit.clone();
    bad["paths"] = json!(["/directory\nline"]);
    assert_eq!(p.call(bad)["status"], "ok");
    p.until("bad path", |p| {
        p.failed.iter().any(|v| v == "drop.clipboard")
    });
    p.show(1);
    assert_eq!(p.call(submit)["code"], "stale");
    p.quit();
}

#[test]
fn an_empty_read_keeps_later_pastes_and_drops_in_order() {
    let mut p = Probe::new("retry");
    let f = p.shell(1);
    p.answers(f, "ready");
    assert_eq!(p.host.text(f, "printf '%s' ", false), OK);
    assert_eq!(p.host.begin_read(f, 1), OK);
    p.enter(f, "discard > orphan");
    assert_eq!(p.host.begin_read(f, 2), OK);
    assert_eq!(p.host.text(f, " second ", true), OK);
    // The drop reply fences the queue before either provider completes.
    let drop = json!({"op":"dropFiles","view":f.view,"attempt":f.attempt,
        "binding":f.binding,"paths":["/third file"]});
    assert_eq!(p.call(drop)["status"], "ok");
    p.enter(f, " > receipt; echo retry''done");
    p.host
        .finish_read(2, Ok(ClipboardData::Text("first".to_owned().into())));
    p.host.finish_read(1, Err("no_text"));
    p.until("second paste and drop", |p| p.shown.1.contains("retrydone"));
    assert!(!p.home.join("orphan").exists());
    let receipt = std::fs::read_to_string(p.home.join("receipt")).unwrap();
    assert_eq!(receipt, "firstsecond/third file");
    p.quit();
}

#[test]
fn delayed_clipboard_reads_keep_mixed_input_in_order_and_discard_an_orphaned_return() {
    let mut p = Probe::new("deferred");
    let f = p.shell(1);
    p.answers(f, "prepared");
    // A held provider cannot be overtaken by Return, even if completion
    // callbacks of later reads arrive in reverse order.
    assert_eq!(p.host.text(f, "printf '%s\\n' ", false), OK);
    for i in 1..=10 {
        assert_eq!(p.host.begin_read(f, i), OK);
    }
    p.enter(f, "> input; echo read''back");
    for i in (1..=10).rev() {
        let data = match i {
            2 | 5 | 8 => ClipboardData::Picture(Box::new(|| {
                Ok(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01".to_vec())
            })),
            3 | 6 | 9 => ClipboardData::Files(vec![format!("/directory {i}")]),
            _ => ClipboardData::Text(format!("item{i} ").into()),
        };
        p.host.finish_read(i, Ok(data));
    }
    p.until("all ten pastes", |p| p.shown.1.contains("readback"));
    let receipt = std::fs::read_to_string(p.home.join("input")).unwrap();
    let args: Vec<_> = receipt.lines().collect();
    assert_eq!(args.len(), 10);
    for (n, arg) in args.iter().enumerate() {
        match n + 1 {
            2 | 5 | 8 => assert!(arg.ends_with(".png") && std::path::Path::new(arg).is_file()),
            3 | 6 | 9 => assert_eq!(*arg, format!("/directory {}", n + 1)),
            i => assert_eq!(*arg, format!("item{i}")),
        }
    }
    for i in 11..=12 {
        assert_eq!(p.host.text(f, "touch orphan", false), OK);
        assert_eq!(p.host.begin_read(f, i), OK);
        p.enter(f, "");
        assert_eq!(p.host.begin_read(f, i + 10), OK);
        p.host
            .finish_read(i + 10, Ok(ClipboardData::Text(format!("next{i}").into())));
        if i == 11 {
            p.host.finish_read(i, Err("paste.clipboard"));
        }
        let error = if i == 11 {
            "paste.clipboard"
        } else {
            "paste.timeout"
        };
        p.until("clipboard failure", |p| p.failed.iter().any(|e| e == error));
        p.host
            .finish_read(i, Ok(ClipboardData::Text("late".to_owned().into())));
        p.until("next clipboard", |p| {
            p.shown.1.contains(&format!("orphannext{i}"))
        });
        assert_eq!(
            p.host.key(
                f,
                VtInput::Character {
                    scalar: 117,
                    physical: true,
                    modifiers: 4
                }
            ),
            OK
        );
        p.answers(f, &format!("after{i}"));
        assert!(!p.home.join("orphan").exists());
    }
    p.quit();
}

#[test]
fn network_commands_preserve_the_selection_without_echoing_the_password() {
    let _binding = crate::network::TEST_BINDING.lock().unwrap();
    let mut p = Probe::new("network");
    assert_eq!(
        p.call(json!({"op":"networkStatus"}))["data"]["state"],
        "closed"
    );
    let opened = p.call(json!({"op":"networkOpen"}));
    assert_eq!(opened["status"], "ok", "{opened}");
    assert_eq!(p.call(json!({"op":"networkOpen"}))["code"], "busy");
    let saved = p.call(json!({"op":"networkSave","name":"Office","kind":"PROXY",
        "proxyHost":"proxy.invalid","proxyPort":1080,"proxyType":"SOCKS5",
        "username":"guest","password":"private value"}));
    assert_eq!(saved["status"], "ok");
    let list = p.call(json!({"op":"networkList"}));
    assert!(!list.to_string().contains("private value"));
    let row = &list["data"]["items"][0];
    assert_eq!(row["hasPassword"], true);
    assert_eq!(row["id"], saved["data"]["id"]);
    let host = p.call(json!({"op":"saveHost","address":"target.invalid","port":22,
        "user":"guest","tmux":false,"auth":"password","networkId":row["id"]}));
    assert_eq!(host["status"], "ok");
    let listed = p.call(json!({"op":"hosts"}));
    let card = &listed["data"]["hosts"][0];
    assert_eq!(card["networkId"], row["id"]);
    assert_eq!(card["networkName"], "Office");
    assert!(!card.to_string().contains("private value"));
    assert_eq!(
        p.call(json!({"op":"networkStatus"}))["data"]["state"],
        "idle"
    );
    assert_eq!(
        p.call(json!({"op":"networkDelete","id":row["id"],"stamp":"old"}))["code"],
        "conflict"
    );
    assert_eq!(p.call(json!({"op":"networkClose"}))["status"], "ok");
    assert_eq!(
        p.call(json!({"op":"networkStatus"}))["data"]["state"],
        "closed"
    );
    p.quit();
}

#[test]
fn import_preview_pins_the_file_and_binds_a_single_key_to_every_selected_host() {
    use crate::remote::ImportList;
    let mut p = Probe::new("import");
    let file = p.home.join("external");
    let entries = "Host first\n HostName first.invalid\n User dev\n IdentityFile ~/.ssh/shared\nHost second\n HostName second.invalid\n User dev\n IdentityFile ~/.ssh/shared\n";
    std::fs::write(&file, entries).unwrap();
    let mut list = ImportList::default();
    let preview =
        |p: &mut Probe| p.call(json!({"op":"importPreview","files":[file]}))["data"].take();
    let request = |p: &mut Probe, list: &mut ImportList| {
        let data = preview(p);
        let state = list.edit(&json!({"preview":data})).unwrap();
        assert_eq!(state["choices"].as_array().unwrap().len(), 2);
        assert_eq!(state["keys"].as_array().unwrap().len(), 1);
        json!({"op":"import","files":[file],"revision":data["revision"],"choices":state["choices"]})
    };
    let stale = request(&mut p, &mut list);
    std::fs::write(&file, entries.replace("first.invalid", "changed.invalid")).unwrap();
    assert_eq!(p.call(stale)["code"], "conflict");
    let req = request(&mut p, &mut list);
    let result = p.call(req);
    let ids = &result["data"]["keys"][0]["hosts"];
    assert_eq!(ids.as_array().unwrap().len(), 2);
    let saved = p.call(json!({"op":"saveKey","method":"ed25519","name":"shared"}));
    let key = &saved["data"]["id"];
    assert!(key.is_string(), "{saved}");
    assert_eq!(
        p.call(json!({"op":"useKey","keyId":key,"hosts":ids}))["status"],
        "ok"
    );
    let hosts = p.call(json!({"op":"hosts"}));
    let cards = hosts["data"]["hosts"].as_array().unwrap();
    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|h| &h["keyId"] == key));
    let again = list.edit(&json!({"preview":preview(&mut p)})).unwrap();
    assert_eq!(again["choices"], json!([]));
    p.quit();
}

#[test]
fn the_desktop_raises_its_file_limit_but_the_shell_keeps_the_original() {
    use std::{fs::File, os::fd::AsRawFd, process::Command};
    // Run in a fresh process: all the other tests share their file limit.
    const CHILD: &str = "MOKE_TEST_FILE_LIMIT";
    if std::env::var_os(CHILD).is_none() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .spawn()
            .unwrap();
        let (tx, rx) = channel::channel();
        thread::spawn(move || {
            let _ = tx.send(child.wait());
        });
        assert!(
            rx.recv_timeout(Duration::from_secs(45))
                .unwrap()
                .unwrap()
                .success()
        );
        return;
    }

    fn limit() -> libc::rlimit {
        let mut value = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: the kernel writes one rlimit into this process's buffer.
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut value) },
            0
        );
        value
    }
    let mut original = limit();
    original.rlim_cur = 256.min(original.rlim_max);
    // SAFETY: only this isolated test process is affected.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &original) },
        0
    );
    let mut p = Probe::new("file-limit");
    let raised = limit();
    assert_eq!(raised.rlim_max, original.rlim_max);
    assert_eq!(raised.rlim_cur, 4096.min(original.rlim_max));
    // A restricted process may not be allowed more than 256 descriptors.
    // Keep some free for the host and the pseudoterminal.
    let count = 1100.min(raised.rlim_cur.saturating_sub(64));
    let files: Vec<_> = (0..count)
        .map(|_| File::open("/dev/null").unwrap())
        .collect();
    if raised.rlim_cur > 320 {
        assert!(files.last().unwrap().as_raw_fd() > 256);
    }
    let focus = p.shell(1);
    p.enter(
        focus,
        r#"printf 'soft=%s! checked-%s\n' "$(ulimit -Sn)" limit"#,
    );
    p.until("shell file limit", |p| p.shown.1.contains("checked-limit"));
    let expected = format!("soft={}!", original.rlim_cur);
    assert!(p.shown.1.contains(&expected), "{}", p.shown.1);
    assert_eq!(limit().rlim_cur, raised.rlim_cur);
    p.quit();
}

#[test]
fn an_external_directory_uses_a_local_shell_even_with_a_remote_default() {
    use std::os::unix::fs::PermissionsExt;
    let mut p = Probe::with_settings("external", || Some(temporary()), true);
    let card = p.call(telnet(9))["data"].clone();
    let patch = json!({"defaultShell":{"host":card["id"]},"newTabAtHome":true});
    assert_eq!(p.call(json!({"op":"set","patch":patch}))["status"], "ok");
    let literal = p.home.join("-中 文 ' \" $x $(touch unexpected)\nnext");
    let denied = p.home.join("denied");
    let deleted = p.home.join("gone");
    for path in [&literal, &denied, &deleted] {
        std::fs::create_dir(path).unwrap();
    }
    std::fs::remove_dir(&deleted).unwrap();
    std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o000)).unwrap();
    let home = p.home.clone();
    let cases = [(&literal, &literal), (&deleted, &home), (&denied, &home)];
    for (i, (requested, expected)) in cases.into_iter().enumerate() {
        let view = i as u64 + 1;
        let result = p.call(json!({"op":"open","view":view,"directory":requested}));
        assert_eq!(result["status"], "ok", "{result}");
        assert_eq!(p.rows[&view]["source"], "local");
        let f = p.show(view);
        p.enter(
            f,
            &format!(r#"printf '%s' "$PWD" > "$HOME/result{view}" && echo done-''{view}"#),
        );
        p.until("working directory", |p| {
            p.shown.0 == view && p.shown.1.contains(&format!("done-{view}"))
        });
        let actual = std::fs::read_to_string(p.home.join(format!("result{view}"))).unwrap();
        if requested != &denied || !crate::unix::discover::directory_exists(requested) {
            assert_eq!(std::fs::canonicalize(actual).unwrap(), *expected);
        }
        assert!(!p.home.join("unexpected").exists());
    }
    std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o700)).unwrap();
    p.quit();
}

#[test]
fn an_external_directory_reports_a_missing_local_default_only() {
    let mut p = Probe::with_settings("fallback", || Some(temporary()), true);
    let local = json!({"shells":{"default":{"local":{"unix":"/bin/absent"}}}});
    let dir = crate::unix::directory::Directory::open(&p.home.join("settings")).unwrap();
    dir.write("settings.json", &serde_json::to_vec(&local).unwrap())
        .unwrap();
    let open = |view| json!({"op":"open","view":view,"directory":"/"});
    assert_eq!(p.call(open(1))["status"], "ok");
    assert_eq!(p.fallbacks.len(), 1);
    assert_eq!(p.fallbacks[0]["missing"], "absent");
    assert_eq!(p.fallbacks[0]["remote"], false);
    assert_eq!(
        p.call(json!({"op":"set","patch":{"defaultShell":{"host":"absent"}}}))["status"],
        "ok"
    );
    assert_eq!(p.call(open(2))["status"], "ok");
    assert_eq!(p.fallbacks.len(), 1);
    p.quit();
}

#[test]
fn only_a_missing_default_host_falls_back_to_the_login_shell() {
    let mut p = Probe::with_settings("defaults", || Some(temporary()), true);
    let card = p.call(telnet(9))["data"].clone();
    let patch = |id: Value| json!({"op":"set","patch":{"defaultShell":{"host":id}}});
    assert_eq!(p.call(patch(card["id"].clone()))["status"], "ok");
    let denied = p.call(json!({"op":"open","view":1}));
    assert_eq!(denied["status"], "error", "{denied}");
    assert_ne!(p.rows[&1]["source"], "local");
    assert_eq!(p.call(patch(json!("deleted")))["status"], "ok");
    let local = p.shell(2);
    assert_eq!(p.rows[&2]["source"], "local");
    p.answers(local, "fallback");
    p.quit();
}

#[test]
fn a_default_host_that_can_not_be_opened_stands_in_a_section_of_its_own() {
    let mut p = Probe::with_settings("default-section", || Some(temporary()), true);
    p.shell(1);
    // An entry can be called what a saved host has for an id.
    let host = json!({"op":"saveHost","name":"web","address":"127.0.0.1","port":1,"user":"u"});
    let card = p.call(host)["data"].take();
    let id = card["id"].as_str().unwrap().to_owned();
    p.call(json!({"op":"open","view":2,"host":card}));
    std::fs::create_dir(p.home.join(".ssh")).unwrap();
    let entry = format!("Host build {id}\n HostName box.invalid\n ProxyCommand nc %h %p\n");
    std::fs::write(p.home.join(".ssh/config"), entry).unwrap();
    let default = |p: &mut Probe, alias: &str| {
        let patch = json!({"defaultShell":{"sshConfig":alias}});
        let set = p.call(json!({"op":"set","patch":patch}));
        assert_eq!(set["status"], "ok", "{set}");
    };
    default(&mut p, "build");
    for op in ["open", "restart"] {
        let refused = p.call(json!({"op":op,"view":3}));
        assert_eq!(refused["code"], "unsupported", "{refused}");
        p.until("section of its own", |p| {
            p.sections == [":[1]", "web:[2]", "build:[3]"]
        });
    }
    default(&mut p, &id);
    assert_eq!(p.call(json!({"op":"open","view":4}))["code"], "unsupported");
    p.until("not with the saved host", |p| {
        p.sections[1..] == ["web:[2]".into(), "build:[3]".into(), format!("{id}:[4]")]
    });
    p.quit();
}

#[test]
fn restoring_a_window_waits_for_selection_and_rejects_a_changed_route_on_retry() {
    use crate::window::{Open, Pane as Tab, Window as Layout};
    let mut p = Probe::with_settings("layout", || Some(temporary()), true);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let card = p.call(telnet(listener.local_addr().unwrap().port()))["data"].clone();
    let saved = json!({"focus":0,"pinned":false,"zoom":null,"root":{"pane":{"title":"later","dir":"","open":{
        "host":{"id":card["id"],"source":"saved"},"remote":{"mode":"shell","route":"f".repeat(64)}
    }}}});
    let local = Tab {
        open: Open::Shell(format!("unix:{}", profile::TEST_SHELL)),
        title: "terminal".into(),
        dir: p.home.join("api").to_str().unwrap().into(),
    };
    let mut raw: Value =
        serde_json::from_slice(&Layout::ordered(1, [(1, local)]).encode().unwrap()).unwrap();
    raw["tabs"]
        .as_array_mut()
        .unwrap()
        .extend([saved.clone(), saved]);
    let path = p.home.join("settings/window.json");
    let dir = crate::unix::directory::Directory::open(path.parent().unwrap()).unwrap();
    dir.write("window.json", raw.to_string().as_bytes())
        .unwrap();
    let result = p.call(json!({"op":"restoreWindow"}));
    assert_eq!(result["data"]["tabs"][0]["start"], true, "{result}");
    assert_eq!(result["data"]["tabs"][1]["start"], false);
    assert_eq!(result["data"]["tabs"][1]["label"], "later");
    assert_eq!(result["data"]["tabs"][2]["label"], "later (2)");
    assert_eq!(result["data"]["tabs"][2]["title"], "later");
    assert_eq!(p.call(json!({"op":"restart","view":1}))["status"], "ok");
    let focus = p.show(1);
    p.enter(focus, "echo $PWD");
    p.until("saved directory and title", |p| {
        p.shown.1.contains("/api") && p.rows[&1]["userTitle"] == "terminal"
    });
    for _ in 0..2 {
        let answer = p.call(json!({"op":"restart","view":2}));
        assert_eq!(answer["code"], "conflict", "{answer}");
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    p.quit();
    let after = Layout::decode(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(after.tabs.len(), 3);
    assert_eq!(after.tabs[1].title, "later");
    assert_eq!(after.tabs[2].title, "later");
}

#[test]
fn a_restored_shell_keeps_its_changed_directory_after_exit_and_restart() {
    use crate::window::{Open, Pane as Tab, Window as Layout};
    let mut p = Probe::with_settings("shell-directory", || Some(temporary()), true);
    let local = Tab {
        open: Open::Shell(format!("unix:{}", profile::TEST_SHELL)),
        title: String::new(),
        dir: p.home.join("api").to_str().unwrap().into(),
    };
    let layout = Layout::ordered(1, [(1, local)]);
    let dir = crate::unix::directory::Directory::open(&p.home.join("settings")).unwrap();
    dir.write("window.json", &layout.encode().unwrap()).unwrap();
    assert_eq!(p.call(json!({"op":"restoreWindow"}))["status"], "ok");
    let restart = json!({"op":"restart","view":1});
    assert_eq!(p.call(restart.clone())["status"], "ok");
    let first = p.show(1);
    let work = p.home.join("work");
    std::fs::create_dir(&work).unwrap();
    p.enter(first, "cd ../work && echo changed");
    p.until("observed directory", |p| p.rows[&1]["title"] == "work");
    p.enter(first, "exit");
    p.until("exit", |p| p.rows[&1]["phase"] == "ended");
    assert_eq!(p.call(restart)["status"], "ok");
    let second = p.show(1);
    p.enter(second, "echo reopened-$PWD");
    let expected = format!("reopened-{}", work.display());
    p.until("restart in work", |p| p.shown.1.contains(&expected));
    p.enter(second, "exit");
    p.until("second exit", |p| p.rows[&1]["phase"] == "ended");
    p.quit();
    let saved = std::fs::read(p.home.join("settings/window.json")).unwrap();
    assert_eq!(
        Layout::decode(&saved).unwrap().tabs[0].dir,
        work.to_str().unwrap()
    );
}

#[test]
fn a_switch_queued_behind_a_clipboard_read_cannot_submit_the_line() {
    for split in [false, true] {
        let mut p = Probe::new("return");
        let f = p.shell(1);
        let peer = split.then(|| p.second_surface());
        p.answers(f, "ready");
        p.enter(
            f,
            "stty raw -echo; printf rea''ding; head -c 1 > key; printf fi''nished; exec cat",
        );
        p.until("reader", |p| p.shown.1.contains("reading"));
        let shared = p.host.shared.clone();
        // The next refresh must take this lock before reading another message.
        let fence = shared.activity.lock().unwrap();
        assert_eq!(p.host.post(Work::Check), OK);
        assert_eq!(p.host.begin_read(f, 7), OK);
        p.enter(f, "");
        let back = if let Some(other) = peer {
            assert_eq!(p.host.current(other), OK);
            assert_eq!(p.host.current(f), OK);
            f
        } else {
            p.show(1)
        };
        assert_eq!(p.host.text(back, "!", false), OK);
        drop(fence);
        p.until("first byte", |p| p.shown.1.contains("finished"));
        assert_eq!(std::fs::read(p.home.join("key")).unwrap(), b"!");
    }
}

#[test]
fn overlapping_clipboard_replies_keep_the_line_on_a_running_host() {
    for split in [false, true] {
        let mut p = Probe::new("ordered");
        let f = p.shell(1);
        if split {
            p.second_surface();
        }
        p.enter(
            f,
            r#"stty raw -echo; printf '\033[?2004lrea%s\n' dy; exec cat > wire"#,
        );
        p.until("reader", |p| p.shown.1.contains("ready"));
        let mut expected = String::new();
        for (i, r) in model::rounds(303).enumerate() {
            let base = 1 + i as u64 * 3;
            for j in 0..3 {
                assert_eq!(p.host.begin_read(f, base + j), OK);
                if j == 1 {
                    p.enter(f, "x");
                }
            }
            // The worker is live throughout. No caller schedules its turns.
            for j in r.replies {
                let text = match j {
                    0 => "a",
                    1 if r.accept => "b",
                    1 => "",
                    _ => "c",
                };
                p.host.finish_read(
                    base + j as u64,
                    Ok(ClipboardData::Text(text.to_owned().into())),
                );
            }
            p.enter(f, &r.after);
            expected.push_str(if r.accept { "abx\rc" } else { "ac" });
            expected.push_str(&r.after);
            expected.push('\r');
        }
        assert_eq!(p.host.text(f, "~", false), OK);
        expected.push('~');
        let deadline = Instant::now() + Duration::from_secs(12);
        let path = p.home.join("wire");
        loop {
            if let Ok(actual) = std::fs::read_to_string(&path)
                && actual.ends_with('~')
            {
                assert_eq!(actual, expected);
                break;
            }
            assert!(Instant::now() < deadline, "waiting for the last input");
            std::thread::yield_now();
        }
        p.quit();
    }
}

#[test]
fn two_surfaces_keep_their_own_frames_sizes_and_presentation_order() {
    use choices::tests::{alone, open};
    alone(async |w| {
        tokio::time::timeout(Duration::from_secs(12), async {
            // The worker is driven here so neither callback order nor queue
            // pressure depends on how quickly the shells write their prompts.
            let (tx, mut rx) = mpsc::channel(1);
            let ui = Host {
                tx,
                shared: w.shared.clone(),
                worker: None,
            };
            let left = Focus {
                view: 1,
                binding: 10,
                attempt: 1,
                question: 0,
            };
            let right = Focus {
                view: 2,
                binding: 11,
                attempt: 2,
                question: 0,
            };
            let narrow = Size {
                cols: 42,
                rows: 17,
                ..INITIAL_SIZE
            };
            let wide = Size {
                cols: 86,
                rows: 23,
                ..INITIAL_SIZE
            };
            for (focus, size) in [(left, narrow), (right, wide)] {
                assert_eq!(ui.surface(focus, size), OK);
                w.handle(rx.try_recv().unwrap()).await;
                open(w, focus.view).await;
                let pane = w.panes.remove(&focus.view).unwrap();
                assert_eq!(pane.size, size);
                w.install(pane).await;
            }
            w.tx = ui.tx.clone();
            assert_eq!(ui.current(right), OK);
            w.handle(rx.try_recv().unwrap()).await;
            ui.activity(1, 1, false);
            w.handle(rx.try_recv().unwrap()).await;
            w.refresh().await;
            assert!(w.panes.values().all(|p| p.seen() && p.counts.resized == 0));
            let b = ui.take_frame().unwrap();
            let a = ui.take_frame().unwrap();
            assert_eq!((b.binding, b.frame.size), (right.binding, wide));
            assert_eq!((a.binding, a.frame.size), (left.binding, narrow));
            assert!(ui.take_frame().is_none());

            ui.presented(a.binding, b.serial);
            w.handle(rx.try_recv().unwrap()).await;
            assert!(w.surfaces.iter().all(|s| s.pending.is_some()));
            // Fill the queue and deliver both confirmations in reverse order.
            ui.activity(0, 2, false);
            ui.presented(a.binding, a.serial);
            ui.presented(b.binding, b.serial);
            for _ in 0..3 {
                w.handle(rx.try_recv().unwrap()).await;
                w.refresh().await;
            }
            for image in [a, b] {
                let p = &w.panes[&image.view];
                assert_eq!(p.mouse.shown.as_ref().unwrap().serial, image.serial);
                assert_eq!(p.counts.presented, 1);
                assert!(!p.seen());
            }
            // A non-current view still handles the pointer on its own image.
            let hover = Pointer {
                action: PointerAction::Hover,
                col: 0,
                row: 0,
                button: 0,
                clicks: 0,
                modifiers: 4,
                lines: 0,
            };
            let serial = w.panes[&1].mouse.shown.as_ref().unwrap().serial;
            w.point(left, serial, hover).await.unwrap();
            assert!(w.point(right, serial, hover).await.is_err());
            let resized = Size { cols: 54, ..narrow };
            for _ in 0..2 {
                assert_eq!(ui.surface(left, resized), OK);
                w.handle(rx.try_recv().unwrap()).await;
                w.refresh().await;
            }
            assert_eq!(w.panes[&1].counts.resized, 1);
            assert_eq!(w.panes[&2].counts.resized, 0);
            assert_eq!(w.panes[&2].size, wide);
            let changed = ui.take_frame().unwrap();
            assert_eq!((changed.view, changed.frame.size), (1, resized));
            assert_eq!(ui.withdraw(left), OK);
            w.handle(rx.try_recv().unwrap()).await;
            w.panes.get_mut(&1).unwrap().counts = Default::default();
            ui.presented(left.binding, changed.serial);
            w.handle(rx.try_recv().unwrap()).await;
            ui.activity(2, 3, false);
            w.handle(rx.try_recv().unwrap()).await;
            for p in w.panes.values_mut() {
                p.dirty = true;
            }
            w.refresh().await;
            assert_eq!(w.panes[&1].counts, pane::Counts::default());
            assert!(!w.panes[&1].seen());
            assert!(w.panes[&2].seen());
            assert_eq!(ui.take_frame().unwrap().view, 2);
            assert!(ui.take_frame().is_none());
        })
        .await
        .unwrap();
    });
}

#[test]
fn only_the_current_surface_takes_keys_and_a_late_read_cannot_follow_it() {
    let mut p = Probe::new("switch");
    let left = p.shell(1);
    p.answers(left, "start");
    let mut right = Focus {
        view: 2,
        binding: 20,
        ..Focus::default()
    };
    assert_eq!(p.host.surface(right, INITIAL_SIZE), OK);
    assert_eq!(p.call(json!({"op":"open","view":2}))["status"], "ok");
    right.attempt = p.rows[&2]["attempt"].as_u64().unwrap();
    p.answers(left, "still");
    assert_eq!(p.host.begin_read(left, 7), OK);
    p.enter(left, "echo orphan''ed");
    assert_eq!(p.host.current(right), OK);
    p.enter(left, "echo misdirect''ed");
    p.answers(right, "right");
    assert!(!p.shown.1.contains("misdirected"));
    assert_eq!(p.host.current(left), OK);
    p.host.finish_read(
        7,
        Ok(ClipboardData::Text(InputText::new("too late".into()))),
    );
    p.answers(left, "return");
    for text in ["misdirected", "orphaned", "too late", "righted"] {
        assert!(!p.shown.1.contains(text), "{}", p.shown.1);
    }
    assert_eq!(p.failed, [json!("stale"), json!("stale")]);
}

#[test]
fn switching_visible_surfaces_stops_composition_and_an_in_progress_paste() {
    use choices::tests::{alone, open};
    alone(async |w| {
        tokio::time::timeout(Duration::from_secs(12), async {
            let (tx, mut rx) = mpsc::channel(8);
            let ui = Host {
                tx,
                shared: w.shared.clone(),
                worker: None,
            };
            let focus = |view| Focus {
                view,
                binding: view,
                attempt: view,
                question: 0,
            };
            let (a, b) = (focus(1), focus(2));
            for f in [a, b] {
                open(w, f.view).await;
                assert_eq!(ui.surface(f, INITIAL_SIZE), OK);
                w.handle(rx.try_recv().unwrap()).await;
            }
            assert_eq!(ui.current(a), OK);
            assert_eq!(ui.composing(a, true), OK);
            assert_eq!(ui.composing(b, true), OK);
            // Preparation runs on the worker's separate channel. Hold its
            // answer there until after the switch, as with a slow provider.
            assert_eq!(ui.text(a, "unfinished", true), OK);
            assert_eq!(ui.text(a, "queued", false), OK);
            while let Ok(work) = rx.try_recv() {
                w.handle(work).await;
            }
            let first = &w.panes[&1];
            assert!(first.composing && !w.panes[&2].composing);
            assert!(first.transfer.is_some());
            assert_eq!(first.early.len(), 1);
            let target = first.session.place().await.unwrap();

            assert_eq!(ui.surface(b, INITIAL_SIZE), OK);
            w.handle(rx.try_recv().unwrap()).await;
            assert!(w.panes[&1].composing);
            assert!(w.panes[&1].transfer.is_some());
            assert_eq!(ui.current(b), OK);
            w.handle(rx.try_recv().unwrap()).await;
            let first = &w.panes[&1];
            assert!(!first.composing && first.transfer.is_none() && first.early.is_empty());
            assert_ne!(first.session.place().await.unwrap(), target);
            assert!(w.target(a).is_ok() && w.input_target(a).is_err());
            assert!(w.input_target(b).is_ok());
            assert_eq!(w.layout.selected, Some(2));
        })
        .await
        .unwrap();
    });
}

#[test]
fn split_sessions_restore_as_a_unit_and_restarts_keep_the_revision() {
    use crate::{layout, window};
    let mut p = Probe::with_settings("split", || Some(temporary()), true);
    let saved = window::Window::capture(
        Some(
            &layout::Workspace::restored(vec![
                layout::Layout::single(1).split(1, layout::Side::Right, 2),
                layout::Layout::single(3),
            ])
            .unwrap(),
        ),
        Some(2),
        |_| window::Source::Session {
            previous: None,
            link: None,
            shell: Some("unix:/bin/sh"),
            title: "",
            directory: None,
        },
    )
    .unwrap()
    .unwrap();
    let dir = crate::unix::directory::Directory::open(&p.home.join("settings")).unwrap();
    dir.write("window.json", &saved.encode().unwrap()).unwrap();
    let result = p.call(json!({"op":"restoreWindow"}));
    assert_eq!(result["data"]["active"], 1);
    assert_eq!(result["data"]["tabs"].as_array().unwrap().len(), 3);
    p.until("initial tabs", |p| p.tabs["revision"] == 0);
    assert_eq!(p.tabs["tabs"].as_array().unwrap().len(), 2);
    let restart = json!({"op":"restart","view":2});
    assert_eq!(p.call(restart.clone())["status"], "ok");
    let focus = p.show(2);
    p.answers(focus, "start");
    p.enter(focus, "exit");
    p.until("ended", |p| p.rows[&2]["phase"] == "ended");
    assert_eq!(p.call(restart)["status"], "ok");
    let focus = p.show(2);
    p.answers(focus, "again");
    let split = json!({"target":2,"side":"bottom","revision":0,"scale":1,"cell":[8,16],"chrome":[0,0],"bounds":[0,0,1600,900]});
    assert_eq!(
        p.call(json!({"op":"open","view":4,"split":split}))["status"],
        "ok"
    );
    p.until("split", |p| p.tabs["revision"] == 1);
    let close = p.call(json!({"op":"close","view":4,"requireUndo":true}));
    assert_eq!(close["data"]["undo"], true);
    assert_eq!(p.call(json!({"op":"undo","view":4}))["status"], "ok");
    let zoom = p.call(json!({"op":"layout","kind":"zoom","view":2,"enabled":true,"revision":3}));
    assert_eq!(zoom["data"]["current"], 2);
    let stale = p.call(json!({"op":"layout","kind":"undo","revision":3}));
    assert_eq!(stale["code"], "stale");
    assert_eq!(stale["revision"], 4);
    let undo = p.call(json!({"op":"layout","kind":"undo","revision":4}));
    assert_eq!(undo["data"]["current"], 4);
    assert_eq!(
        p.call(json!({"op":"layout","kind":"zoom","view":2,"enabled":true,"revision":5}))["status"],
        "ok"
    );
    p.until("zoom", |p| p.tabs["revision"] == 6);
    p.quit();
    let bytes = std::fs::read(p.home.join("settings/window.json")).unwrap();
    let mut next = Probe::with_settings("reload", || Some(temporary()), true);
    let dir = crate::unix::directory::Directory::open(&next.home.join("settings")).unwrap();
    dir.write("window.json", &bytes).unwrap();
    let result = next.call(json!({"op":"restoreWindow"}));
    assert_eq!(result["data"]["active"], 1);
    next.until("restored tabs", |p| p.tabs["revision"] == 0);
    assert_eq!(next.tabs["tabs"][0]["zoom"], 2);
    assert_eq!(next.tabs["tabs"].as_array().unwrap().len(), 2);
    assert_eq!(result["data"]["tabs"].as_array().unwrap().len(), 4);
    next.quit();
}

#[test]
fn a_copy_of_a_row_without_a_session_uses_its_own_shell() {
    use crate::window::{Open, Pane as Tab, Window as Saved};
    let mut p = Probe::with_settings("copy-shell", || Some(temporary()), true);
    let shell = |id| Tab {
        open: Open::Shell(id),
        title: String::new(),
        dir: String::new(),
    };
    let saved = Saved::ordered(
        1,
        [
            (1, shell(format!("unix:{}", profile::TEST_SHELL))),
            (2, shell("manual:absent".into())),
        ],
    );
    let dir = crate::unix::directory::Directory::open(&p.home.join("settings")).unwrap();
    dir.write("window.json", &saved.encode().unwrap()).unwrap();
    assert_eq!(
        p.call(json!({"op":"restoreWindow"}))["data"]["tabs"][1]["manual"],
        true
    );
    let copy = |p: &mut Probe, view: u64, source: u64| {
        p.call(json!({"op":"open","view":view,"duplicate":source,"sourceAttempt":0}))
    };
    assert_eq!(copy(&mut p, 3, 1)["status"], "ok");
    assert_eq!(copy(&mut p, 4, 2)["code"], "launch.missing");
    assert_eq!(copy(&mut p, 5, 4)["code"], "launch.missing");
    assert_eq!(
        p.call(json!({"op":"restart","view":5}))["code"],
        "launch.missing"
    );
    p.until("failed copies remain in the list", |p| {
        p.sections == [":[1,3,2,4,5]"]
    });
    assert!(p.gone.is_empty());
    p.quit();
}

async fn output(
    window: &Window<'_, choices::tests::Bell>,
    view: u64,
) -> (Work, oneshot::Receiver<()>) {
    let pane = &window.panes[&view];
    let mut snapshot = pane.session.turn(|d| d.snapshot(0)).await.unwrap();
    // Keep a real shell snapshot, controlling the one-shot events separately.
    snapshot.update.events.clear();
    snapshot.gap = false;
    snapshot.received_output = true;
    snapshot.title.clear();
    let (ack, wait) = oneshot::channel();
    (
        Work::Update(view, pane.attempt, Some(Box::new(snapshot)), ack),
        wait,
    )
}

#[test]
fn shutdown_saves_the_host_taken_ahead_of_the_queue() {
    use choices::tests::{Bell as TestBell, alone, open};
    use std::task::{Context, Wake, Waker};

    // Close on the acknowledgement, before dispatch returns its lookahead.
    struct Shutdown(Arc<Shared<TestBell>>);
    impl Wake for Shutdown {
        fn wake(self: Arc<Self>) {
            self.0.shut();
        }
    }

    alone(async |w| {
        tokio::time::timeout(Duration::from_secs(10), async {
            open(w, 1).await;
            w.handle(output(w, 1).await.0).await;
            w.refresh().await;
            let (tx, rx) = mpsc::channel(2);
            let ui = Host { tx, shared: w.shared.clone(), worker: None };
            let (last, mut ack) = output(w, 1).await;
            let wake = Waker::from(Arc::new(Shutdown(w.shared.clone())));
            assert!(std::pin::Pin::new(&mut ack).poll(&mut Context::from_waker(&wake)).is_pending());
            ui.tx.try_send(last).unwrap();
            let save = br#"{"op":"saveHost","name":"kept","address":"example.invalid","user":"u","port":22}"#;
            assert_eq!(ui.command(10, save), OK);
            w.run(rx).await;
            assert_eq!(ack.try_recv(), Ok(()));
            let (done, written) = oneshot::channel();
            w.directory.push(async move { let _ = done.send(()); });
            written.await.unwrap();
            let saved = w.desktop.catalog.list().await.unwrap();
            assert_eq!(saved["hosts"][0]["name"], "kept");
        }).await.unwrap();
    });
}

#[test]
fn adjacent_output_shares_a_refresh_and_stops_at_ordered_work() {
    use choices::tests::{alone, open};
    use moke_vt::engine::{EngineEffect, EngineEvent};

    alone(async |w| {
        tokio::time::timeout(Duration::from_secs(10), async {
            for id in 1..=2 {
                open(w, id).await;
                let (warm, _) = output(w, id).await;
                w.handle(warm).await;
            }
            w.refresh().await;
            let (tx, mut rx) = mpsc::channel(8);
            let focus = Focus {
                view: 1,
                binding: 3,
                attempt: w.panes[&1].attempt,
                question: 0,
            };
            let (one, mut a) = output(w, 1).await;
            let (two, mut b) = output(w, 2).await;
            let (later, mut c) = output(w, 1).await;
            tx.try_send(two).unwrap();
            tx.try_send(Work::Current(focus)).unwrap();
            tx.try_send(later).unwrap();
            let count = w.refreshes;
            let next = w.dispatch(one, &mut rx).await;
            assert_eq!(w.refreshes, count + 1);
            assert_eq!(a.try_recv(), Ok(()));
            assert_eq!(b.try_recv(), Ok(()));
            assert_eq!(c.try_recv(), Err(oneshot::error::TryRecvError::Empty));
            assert!(matches!(next, Some(Work::Current(f)) if f == focus));
            let tail = rx.try_recv().unwrap();
            assert!(w.dispatch(tail, &mut rx).await.is_none());
            assert_eq!(c.try_recv(), Ok(()));

            let (bell, _) = output(w, 2).await;
            let Work::Update(id, attempt, Some(mut snap), ack) = bell else {
                unreachable!()
            };
            snap.update.events.push(EngineEvent {
                sequence: 1,
                effect: EngineEffect::Bell,
            });
            let (old, _) = output(w, 2).await;
            let Work::Update(_, _, stale, old_ack) = old else {
                unreachable!()
            };
            let barriers = [
                Work::Update(id, attempt, Some(snap), ack),
                Work::Update(id, attempt, None, oneshot::channel().0),
                Work::Text(focus, InputText::new("x".into()), None, 0),
                Work::Composing(focus, true),
                Work::Presented(focus.binding, 1),
                Work::Read(
                    focus,
                    Flag::default(),
                    oneshot::channel().1,
                    tokio::time::Instant::now(),
                ),
                Work::Withdraw(focus),
                Work::Update(id, attempt + 1, stale, old_ack),
            ];
            for boundary in barriers {
                let kind = std::mem::discriminant(&boundary);
                let (one, _) = output(w, 1).await;
                tx.try_send(boundary).unwrap();
                let next = w.dispatch(one, &mut rx).await.unwrap();
                assert_eq!(std::mem::discriminant(&next), kind);
            }
            assert_eq!(w.arrangements, 1);
            w.change(
                crate::layout::Change::Close {
                    view: 2,
                    keep: true,
                },
                &Value::Null,
            )
            .unwrap();
            w.hidden.insert(2, crate::operations::deadline());
            w.refresh().await;
            assert_eq!(w.arrangements, 2);
            assert_eq!(w.sections.last()[0]["views"], json!([1]));
            w.undo_close(2).unwrap();
            w.refresh().await;
            assert_eq!(w.arrangements, 3);
            assert_eq!(w.sections.last()[0]["views"], json!([1, 2]));
        })
        .await
        .unwrap();
    });
}

#[test]
fn a_busy_first_binding_can_retry_after_another_pane_has_bound() {
    use choices::tests::{alone, open};
    alone(async |w| {
        tokio::time::timeout(Duration::from_secs(10), async {
            for view in 1..=2 {
                open(w, view).await;
            }
            let (tx, mut rx) = mpsc::channel(1);
            let ui = Host {
                tx,
                shared: w.shared.clone(),
                worker: None,
            };
            let left = Focus {
                view: 1,
                binding: 1,
                attempt: w.panes[&1].attempt,
                question: 0,
            };
            let right = Focus {
                view: 2,
                binding: 2,
                attempt: w.panes[&2].attempt,
                question: 0,
            };
            ui.tx.try_send(Work::Check).unwrap();
            let opening = Focus { attempt: 0, ..left };
            assert_eq!(ui.surface(opening, INITIAL_SIZE), BUSY);
            assert_eq!(ui.current(left), BUSY);
            w.handle(rx.try_recv().unwrap()).await;
            assert_eq!(ui.surface(right, INITIAL_SIZE), OK);
            w.handle(rx.try_recv().unwrap()).await;
            assert_eq!(ui.surface(left, INITIAL_SIZE), OK);
            w.handle(rx.try_recv().expect("first binding must reach the worker"))
                .await;
            assert_eq!(ui.current(left), OK);
            w.handle(rx.try_recv().unwrap()).await;
            assert!(w.input_target(left).is_ok());
            w.refresh().await;
            let first = ui.take_frame().unwrap();
            let second = ui.take_frame().unwrap();
            assert_eq!((first.binding, second.binding), (1, 2));

            // Rejected requests must not revive after withdrawal or replacement.
            let old = Focus { binding: 3, ..left };
            let skipped = Focus {
                binding: 4,
                ..right
            };
            let new = Focus {
                binding: 5,
                ..right
            };
            ui.tx.try_send(Work::Check).unwrap();
            assert_eq!(ui.surface(old, INITIAL_SIZE), BUSY);
            assert_eq!(ui.surface(skipped, INITIAL_SIZE), BUSY);
            assert_eq!(ui.withdraw(old), OK);
            w.handle(rx.try_recv().unwrap()).await;
            assert_eq!(ui.surface(new, INITIAL_SIZE), OK);
            w.handle(rx.try_recv().unwrap()).await;
            let retired = Focus { binding: 6, ..left };
            assert_eq!(ui.withdraw(retired), OK);
            for stale in [old, skipped, right, retired] {
                assert_eq!(ui.surface(stale, INITIAL_SIZE), OK);
                assert_eq!(ui.current(stale), OK);
                assert!(rx.is_empty());
            }
            assert!(w.surface(2).unwrap().focus.matches(new));
        })
        .await
        .unwrap();
    });
}

mod backup;
