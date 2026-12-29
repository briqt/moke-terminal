// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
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
    let empty = Size {
        cols: 0,
        rows: 0,
        cell_width: 0,
        cell_height: 0,
    };
    assert_eq!(host.surface(f, empty), INVALID);
    assert_eq!(host.surface(Focus { view: 0, ..f }, empty), OK);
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
                assert_eq!(host.surface(Focus { view: 0, ..f }, size), OK);
                let next = Focus { binding: 3, ..f };
                assert_eq!(host.surface(next, size), OK);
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
                let fence = host.shared.presented.lock().unwrap();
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
        || Some(temporary_store()),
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
    send(1, json!({"op":"open","view":1}));
    expect(1, 1, "default_light", true);
    assert_eq!(host.surface(focus(2, 2), size), OK);
    send(2, json!({"op":"open","view":2}));
    expect(2, 2, "default_light", true);
    send(
        3,
        json!({"op":"set","patch":{"schemeLight":"alucard","schemeDark":"dracula","contrast":"standard"}}),
    );
    expect(2, 2, "alucard", false);
    assert_eq!(host.appearance(true, true), OK);
    expect(2, 2, "dracula", false);
    assert_eq!(host.surface(focus(1, 3), size), OK);
    expect(1, 3, "dracula", false);
    send(
        4,
        json!({"op":"set","patch":{"schemeDark":"nord","contrast":"high"}}),
    );
    expect(1, 3, "nord", true);
    assert_eq!(host.appearance(false, false), OK);
    expect(1, 3, "alucard", true);
    drop(host);
    std::fs::remove_dir_all(home).unwrap();
}
