// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use serde_json::{Value, json};

fn drain(events: &Events) -> Vec<Value> {
    let mut all = Vec::new();
    loop {
        let mut len = 0;
        match events.poll(&mut [], &mut len) {
            EMPTY => return all,
            MORE => {
                assert!(len > 0);
                let mut bytes = vec![0; len];
                assert_eq!(events.poll(&mut bytes, &mut len), OK);
                all.push(serde_json::from_slice(&bytes).unwrap());
            }
            s => panic!("Unexpected status {s}"),
        }
    }
}

#[test]
fn every_accepted_request_finishes_once_even_if_cancel_and_shutdown_race() {
    let events = Events::new(Wake(0));
    assert_eq!(events.accept(0).unwrap_err(), INVALID);
    let cancel = events.accept(1).unwrap();
    events.accept(2).unwrap();
    events.accept(3).unwrap();
    assert_eq!(events.accept(2).unwrap_err(), INVALID);
    assert_eq!(events.cancel(1), OK);
    assert!(cancel.load(Ordering::Acquire));
    events.finish(1, Err("cancelled"));
    assert_eq!(events.cancel(1), INVALID);
    assert_eq!(events.cancel(2), OK);
    events.finish(2, Ok(()));
    events.finish(2, Err("cancelled"));
    events.stop(false);
    assert_eq!(events.accept(4).unwrap_err(), CLOSED);
    assert!(!events.drained());
    assert_eq!(
        drain(&events),
        vec![
            json!({"id":1,"status":"cancelled"}),
            json!({"id":2,"status":"ok"}),
            json!({"id":3,"status":"closed"}),
            json!({"event":"stopped"})
        ]
    );
    assert!(events.drained());
}

#[test]
fn only_state_can_be_superseded() {
    let events = Events::new(Wake(0));
    events.accept(1).unwrap();
    events.notify(1, "title", json!("a"));
    events.notify(2, "title", json!("b"));
    events.notify(1, "selection", json!(false));
    events.finish(1, Ok(()));
    events.notify(1, "exit", json!(4));
    events.notify(1, "title", json!("c"));
    events.notify(1, "selection", json!(true));
    assert_eq!(
        drain(&events),
        vec![
            json!({"event":"title","view":2,"value":"b"}),
            json!({"id":1,"status":"ok"}),
            json!({"event":"exit","view":1,"code":4}),
            json!({"event":"title","view":1,"value":"c"}),
            json!({"event":"selection","view":1,"value":true})
        ]
    );
}

#[test]
fn version_checked_before_start_and_unwind_is_contained() {
    let mut handle = ptr::dangling_mut();
    assert_eq!(
        unsafe { moke_create(ABI + 1, ptr::null_mut(), &mut handle) },
        VERSION
    );
    assert!(handle.is_null());
    assert_eq!(guard(|| panic!("contained")), PANIC);
    let events = Events::new(Wake(0));
    events.accept(1).unwrap();
    events.stop(true);
    assert_eq!(
        drain(&events)[0],
        json!({"id":1,"status":"error","code":"panic"})
    );
}

#[test]
fn pretranslation_respects_composition_and_releases() {
    let mut keys = input::Keys::default();
    let key = |vk, modifiers| Key {
        message: 256,
        vk,
        scan_flags: 1,
        modifiers,
    };
    let up = |k: Key| Key { message: 257, ..k };
    for k in [key(0x73, 16), key(32, 16), key(65, 0), key(0xe5, 0)] {
        assert!(keys.claim(k, false).is_none());
        assert!(keys.claim(up(k), false).is_none());
    }
    for k in [key(37, 0), key(13, 0), key(8, 0), key(49, 0)] {
        assert!(keys.claim(k, true).is_none());
        assert!(keys.claim(up(k), false).is_none());
        assert!(keys.claim(key(9, 0), false).is_some());
        assert!(keys.claim(up(key(9, 0)), false).is_some());
    }
    for k in [key(18, 16), key(121, 0), key(9, 8), key(8, 8), key(13, 4)] {
        assert!(keys.claim(k, false).is_some());
        assert!(keys.claim(up(k), false).is_some());
        assert!(keys.claim(up(k), false).is_none());
    }
}

#[test]
fn only_local_absolute_directory_reports_are_displayed() {
    assert_eq!(
        shell::reported_directory("nonce;C%3A%5Ca%20b", "nonce"),
        Some(r"C:\a b".into())
    );
    for bad in [
        "file:///tmp",
        "nonce;relative",
        "wrong;C%3A%5Cok",
        "nonce;%5C%5Cserver%5Cshare",
        "nonce;%5C%5C%3F%5CC%3A%5C",
        "nonce;C%3A%5C%E2%80%AEa",
        "nonce;C%3A%5C%00",
        "nonce;C%3A%5C%",
    ] {
        assert!(shell::reported_directory(bad, "nonce").is_none());
    }
}

#[test]
fn a_terminal_without_a_panel_can_start_and_stop() {
    use std::time::Duration;
    let kernel = crate::control::Desktop::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(18), async {
            let root = std::env::var_os("SystemRoot").unwrap();
            let program = moke_pty::Program {
                program: std::path::PathBuf::from(root)
                    .join("System32")
                    .join("cmd.exe"),
                args: ["/d", "/q"].map(Into::into).into(),
                ..Default::default()
            };
            let mut shell = session::Shell::open(
                &kernel,
                1,
                Size {
                    width: 900,
                    height: 640,
                    dpi: 96,
                    ..Default::default()
                }
                .grid(),
                program,
                "shell".into(),
            )
            .await
            .unwrap();
            loop {
                let snapshot = session::next(Some(&shell)).await.unwrap();
                shell.through = snapshot.through;
                assert!(
                    !snapshot.stage.terminal(),
                    "stage={:?} code={} exit={:?} failure={:?}",
                    snapshot.stage,
                    snapshot.display_code,
                    snapshot.exit,
                    snapshot.failure
                );
                if session::ready(&snapshot) {
                    break;
                }
            }
            let size = moke_vt::Size {
                cols: 400,
                rows: 200,
                cell_width: 8,
                cell_height: 18,
            };
            shell.resize(size).await.unwrap();
            shell
                .write(
                    moke_kernel::session::Input::Bytes(b"echo MOKE-^O^K\r".to_vec()),
                    true,
                )
                .await
                .unwrap();
            loop {
                let snapshot = session::next(Some(&shell)).await.unwrap();
                shell.through = snapshot.through;
                assert!(
                    !snapshot.stage.terminal(),
                    "stage={:?} code={} exit={:?} failure={:?}",
                    snapshot.stage,
                    snapshot.display_code,
                    snapshot.exit,
                    snapshot.failure
                );
                let frame = shell.frame().await.unwrap();
                assert_eq!(frame.rows.len(), 200);
                let text = shell
                    .session
                    .turn(|d| d.terminal().transcript_text().unwrap())
                    .await
                    .unwrap();
                if text.contains("MOKE-OK") {
                    break;
                }
            }
            shell.close(&kernel).await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn shift_enter_uses_console_virtual_keys() {
    for (vk, scan, unit) in [(16, 42, 0), (13, 28, 13)] {
        let k = Key {
            message: 256,
            vk,
            scan_flags: 1 | (scan << 16),
            modifiers: 5,
        };
        let moke_kernel::session::Input::Keys(keys, _) =
            input::encode(input::Keys::default().claim(k, false).unwrap())
        else {
            panic!()
        };
        assert_eq!(
            keys,
            vec![moke_vt::engine::ConsoleKey {
                virtual_key: vk as u16,
                scan_code: scan as u16,
                unit,
                down: true,
                state: 16,
                repeat: 1
            }]
        );
    }
}
