// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{cell::RefCell, time::Duration};

// Do not read or replace the interactive user's clipboard.
thread_local! {static TEXT: RefCell<String> = const {RefCell::new(String::new())};}
pub(super) async fn exchange(
    _: usize,
    text: Option<String>,
    _: Arc<AtomicBool>,
    _: u32,
) -> Result<String> {
    TEXT.with(|slot| {
        if let Some(text) = text {
            slot.replace(text);
        }
        Ok(slot.borrow().clone())
    })
}

async fn wait_for_line(view: &mut View, expected: &str) -> i32 {
    loop {
        let shell = view.shell.as_mut().unwrap();
        let snapshot = session::next(Some(shell)).await.unwrap();
        assert!(!snapshot.stage.terminal());
        shell.through = snapshot.through;
        shell.encoding_revision = snapshot.update.encoding_revision;
        view.refresh().await.unwrap();
        let frame = view.frame.as_ref().unwrap();
        if let Some(index) = frame.rows.iter().position(|row| {
            let text: String = row.cells.iter().map(|c| c.text.as_str()).collect();
            text.trim_end() == expected
        }) {
            return index as i32;
        }
    }
}

async fn command_view(kernel: &Kernel) -> View {
    let size = Size {
        width: 960,
        height: 580,
        dpi: 96,
        ..Default::default()
    };
    let (draw, _) = watch::channel(None);
    let mut view = View::new(Shared::new(Wake(0)), draw);
    view.size = size;
    view.window = 1;
    view.id = 1;
    view.focus = true;
    view.phase = "ready";
    let root = std::env::var_os("SystemRoot").unwrap();
    let program = moke_pty::Program {
        program: std::path::PathBuf::from(root)
            .join("System32")
            .join("cmd.exe"),
        args: ["/d", "/q"].map(Into::into).into(),
        ..Default::default()
    };
    let mut shell = Shell::open(kernel, 1, size.grid(), program, "shell".into())
        .await
        .unwrap();
    loop {
        let snapshot = session::next(Some(&shell)).await.unwrap();
        shell.through = snapshot.through;
        shell.encoding_revision = snapshot.update.encoding_revision;
        assert!(!snapshot.stage.terminal());
        if session::ready(&snapshot) {
            break;
        }
    }
    shell.visibility(true).await.unwrap();
    view.shell = Some(shell);
    view
}

#[test]
fn drag_copy_clears_selection_and_paste_reaches_shell() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut view = command_view(&kernel).await;
            let size = view.size;
            view.write(Input::Bytes(b"echo echo MOKE-^O^K\r".to_vec()))
                .await
                .unwrap();
            let row = wait_for_line(&mut view, "echo MOKE-OK").await;
            let grid = size.grid();
            let pointer = |action, col: i32| Pointer {
                x: size.padding() + col * i32::from(grid.cell_width),
                y: 11 + row * i32::from(grid.cell_height),
                delta: 0,
                action,
                button: 1,
                clicks: 1,
                modifiers: 0,
            };
            // Shared word, shift-extension, logical line and select-all.
            view.pointer(
                Pointer {
                    clicks: 2,
                    ..pointer(1, 1)
                },
                0,
            )
            .await
            .unwrap();
            view.pointer(pointer(2, 1), 0).await.unwrap();
            let text = |view: &View| {
                let session = view.shell.as_ref().unwrap().session.clone();
                let held = view.held.unwrap();
                async move {
                    match moke_kernel::selection::text(&session, 1, held.id, held.revision)
                        .await
                        .unwrap()
                    {
                        moke_kernel::selection::VtCopy::Text { text } => text,
                        _ => panic!("stale selection"),
                    }
                }
            };
            assert_eq!(text(&view).await, "echo");
            view.pointer(
                Pointer {
                    modifiers: input::SHIFT,
                    ..pointer(1, 6)
                },
                0,
            )
            .await
            .unwrap();
            view.pointer(pointer(2, 6), 0).await.unwrap();
            assert_eq!(text(&view).await, "echo MOKE");
            view.shared.auto_copy.store(true, Ordering::Release);
            view.pointer(
                Pointer {
                    clicks: 3,
                    ..pointer(1, 7)
                },
                0,
            )
            .await
            .unwrap();
            view.pointer(pointer(2, 7), 0).await.unwrap();
            let copied = transfer::next(&mut view.transfer).await;
            view.finish_transfer(copied).await;
            assert_eq!(text(&view).await, "echo MOKE-OK");
            assert_eq!(
                exchange(0, None, Default::default(), 1).await.unwrap(),
                "echo MOKE-OK"
            );
            view.shared.auto_copy.store(false, Ordering::Release);
            view.gesture(None).await.unwrap();
            assert!(text(&view).await.contains("echo MOKE-OK"));
            view.pointer(pointer(1, 0), 0).await.unwrap();
            view.pointer(pointer(0, 11), 0).await.unwrap();
            view.pointer(pointer(2, 11), 0).await.unwrap();
            assert!(view.shared.selected.load(Ordering::Acquire));
            let mut keys = input::Keys::default();
            for (vk, scan) in [(67, 46), (86, 47)] {
                let messages: &[u32] = if vk == 67 {
                    &[256, 256, 257]
                } else {
                    &[256, 257]
                };
                for &message in messages {
                    view.key(
                        keys.claim(
                            Key {
                                message,
                                vk,
                                scan_flags: scan << 16 | 1,
                                modifiers: 9,
                            },
                            false,
                        )
                        .unwrap(),
                    )
                    .await
                    .unwrap();
                }
                let result = transfer::next(&mut view.transfer).await;
                assert_eq!(result, Ok(()));
                view.finish_transfer(result).await;
                assert!(!view.shared.selected.load(Ordering::Acquire));
                assert_eq!(
                    exchange(0, None, Default::default(), 1).await.unwrap(),
                    "echo MOKE-OK"
                );
            }
            view.write(Input::Bytes(vec![13])).await.unwrap();
            wait_for_line(&mut view, "MOKE-OK").await;
            // Ctrl+C bypasses deferred keys and withdraws the transfer
            // before the first clipboard result can reach the session.
            view.start_transfer(Action::Paste(1), 0, Default::default())
                .await
                .unwrap();
            view.action(&kernel, Message::Text("queued".into()))
                .await
                .unwrap();
            assert_eq!(view.early.len(), 1);
            let interrupt = keys
                .claim(
                    Key {
                        message: 256,
                        vk: 67,
                        scan_flags: 46 << 16 | 1,
                        modifiers: 9,
                    },
                    false,
                )
                .unwrap();
            view.action(&kernel, Message::Key(interrupt)).await.unwrap();
            assert!(view.transfer.is_none());
            assert!(view.early.is_empty());
            view.close(&kernel).await;
        })
        .await
        .unwrap()
    })
}

// Drive the same task as the hub until it publishes its prompt. No timer
// stands in for the clipboard, the session turn, or the user's decision.
async fn prompt(view: &mut View) -> Value {
    use std::task::Poll;
    std::future::poll_fn(|cx| {
        let t = view.transfer.as_mut().unwrap();
        assert!(t.task.as_mut().poll(cx).is_pending());
        if view.waiting_for_paste() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    crate::tests::drain(&view.shared.events)
        .into_iter()
        .find(|event| event["event"] == "pasteConfirm" && event["value"]["closed"] != true)
        .unwrap()["value"]
        .take()
}

#[test]
fn paste_requires_the_original_decision_and_never_rereads_the_clipboard() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut view = command_view(&kernel).await;
            view.write(Input::Bytes(b"echo ^READY\r".to_vec()))
                .await
                .unwrap();
            wait_for_line(&mut view, "READY").await;
            view.action(&kernel, Message::Text("echo ^SKIPPED\n".into()))
                .await
                .unwrap();
            let previous = prompt(&mut view).await;
            let old = previous["token"].as_u64().unwrap();
            assert_eq!(previous["lines"], 1);
            view.decide_paste(old, false).await.unwrap();
            assert!(!view.pasting());

            TEXT.with(|slot| slot.replace("echo ^FIRST\r\necho ^LAST\r\n".into()));
            let flag = view.shared.events.accept(1).unwrap();
            view.action(
                &kernel,
                Message::Command(1, 1, Op::Paste, flag, json!({"sequence":1})),
            )
            .await
            .unwrap();
            view.action(&kernel, Message::Text("queued".into()))
                .await
                .unwrap();
            let value = prompt(&mut view).await;
            assert_eq!(value["lines"], 2);
            assert_eq!(value["first"], json!(["echo ^FIRST", "echo ^LAST"]));
            let token = value["token"].as_u64().unwrap();
            assert_ne!(old, token);
            assert_eq!(view.decide_paste(old, true).await, Err("stale"));
            TEXT.with(|slot| slot.replace("echo ^REPLACED\r".into()));
            view.decide_paste(token, true).await.unwrap();
            assert!(view.early.is_empty());
            assert_eq!(view.decide_paste(token, true).await, Err("stale"));
            let result = transfer::next(&mut view.transfer).await;
            assert_eq!(result, Ok(()));
            view.finish_transfer(result).await;
            wait_for_line(&mut view, "LAST").await;
            let rows: Vec<_> = view
                .frame
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .map(|row| {
                    let text: String = row.cells.iter().map(|c| c.text.as_str()).collect();
                    text.trim_end().to_owned()
                })
                .collect();
            assert!(rows.iter().any(|s| s == "FIRST"));
            assert!(
                !rows
                    .iter()
                    .any(|s| matches!(s.as_str(), "SKIPPED" | "REPLACED"))
            );
            let events = crate::tests::drain(&view.shared.events);
            assert_eq!(
                events
                    .iter()
                    .filter(|e| e["id"] == 1 && e["status"] == "ok")
                    .count(),
                1
            );

            view.pointer(
                Pointer {
                    action: 1,
                    button: 3,
                    x: 1,
                    y: 1,
                    delta: 0,
                    modifiers: 0,
                    clicks: 1,
                },
                1,
            )
            .await
            .unwrap();
            let token = prompt(&mut view).await["token"].as_u64().unwrap();
            view.action(&kernel, Message::Focus(None)).await.unwrap();
            assert_eq!(view.decide_paste(token, true).await, Err("stale"));
            assert!(!view.pasting());
            assert!(
                crate::tests::drain(&view.shared.events)
                    .iter()
                    .any(|e| e["event"] == "pasteConfirm" && e["value"]["closed"] == true)
            );
            view.close(&kernel).await;
        })
        .await
        .unwrap();
    })
}

#[test]
fn inactive_direct_pastes_and_cancelled_cleanup_do_not_raise_errors() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut view = command_view(&kernel).await;
            view.write(Input::Bytes(b"echo ^READY\r".to_vec()))
                .await
                .unwrap();
            wait_for_line(&mut view, "READY").await;
            let click = Pointer {
                action: 1,
                button: 3,
                x: 1,
                y: 1,
                delta: 0,
                modifiers: 0,
                clicks: 1,
            };
            for (phase, focus) in [("starting", true), ("ended", true), ("ready", false)] {
                view.phase = phase;
                view.focus = focus;
                view.pointer(click, 1).await.unwrap();
                assert!(!view.pasting());
            }
            view.focus = true;
            view.action(&kernel, Message::Text("echo ^UNSENT\n".into()))
                .await
                .unwrap();
            prompt(&mut view).await;
            view.shell.as_ref().unwrap().session.stop();
            view.finish_transfer(Err("cancelled")).await;
            assert!(
                !crate::tests::drain(&view.shared.events)
                    .iter()
                    .any(|e| e["event"] == "error")
            );
            view.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}
