// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::transfer::Delivery;
use std::{cell::RefCell, time::Duration};

// Do not read or replace the interactive user's clipboard.
thread_local! {
    pub(super) static TYPED: RefCell<String> = const { RefCell::new(String::new()) };
    pub(super) static RETURNS: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};
    pub(super) static COPIED: RefCell<String> = const {RefCell::new(String::new())};
    pub(super) static FILES: RefCell<Option<crate::attachment::Attachment>> = const {RefCell::new(None)};
}
pub(super) async fn exchange(
    _: usize,
    text: Option<String>,
    _: Arc<AtomicBool>,
    _: u32,
    target: moke_desktop::paste::Target,
) -> Result<crate::attachment::Prepared> {
    if text.is_none()
        && let Some(data) = FILES.take()
    {
        return data.prepare(&target, || true);
    }
    COPIED.with(|slot| {
        if let Some(text) = text {
            slot.replace(text);
        }
        crate::attachment::Attachment::Text(slot.borrow().clone().into()).prepare(&target, || true)
    })
}

// What a view gives to its session: the button, the cell, whether it is
// pressed and how many times.
type Sent = (u8, i32, i32, bool, usize);
thread_local! {static SENT: RefCell<Vec<Sent>> = const {RefCell::new(vec![])};}
pub(crate) fn record(inputs: &[Input]) {
    for input in inputs {
        match input {
            Input::Bytes(bytes) => {
                TYPED.with_borrow_mut(|s| s.push_str(&String::from_utf8_lossy(bytes)))
            }
            Input::Encode(VtInput::Character { scalar, .. }, _) => {
                TYPED.with_borrow_mut(|s| s.push(char::from_u32(*scalar).unwrap()))
            }
            _ => (),
        }
        if let Input::Keys(keys, _) = input {
            RETURNS.set(
                RETURNS.get()
                    + keys
                        .iter()
                        .filter(|k| k.down && k.virtual_key == 13)
                        .count(),
            );
        }
        if let Input::Encode(
            VtInput::Mouse {
                button,
                x,
                y,
                pressed,
            },
            times,
        ) = input
        {
            SENT.with_borrow_mut(|sent| sent.push((*button, *x, *y, *pressed, *times)));
        }
    }
}

pub(super) async fn wait_for_line(view: &mut View, expected: &str) -> i32 {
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

pub(super) async fn command_view(kernel: &Kernel) -> View {
    command_view_for(kernel, 1).await
}

pub(super) async fn command_view_for(kernel: &Kernel, id: u64) -> View {
    let root = std::env::var_os("SystemRoot").unwrap();
    let program = moke_pty::Program {
        program: std::path::PathBuf::from(root)
            .join("System32")
            .join("cmd.exe"),
        args: ["/d", "/q"].map(Into::into).into(),
        ..Default::default()
    };
    let mut view =
        shown(async |size| Shell::open(kernel, id, size, program, "shell".into()).await).await;
    view.id = id;
    view
}

pub(super) async fn shown(open: impl AsyncFnOnce(moke_vt::Size) -> Result<Shell>) -> View {
    let size = Size {
        width: 960,
        height: 580,
        dpi: 96,
        ..Default::default()
    };
    let mut view = View::new(Shared::new(Wake(0)), Default::default());
    view.size = size;
    view.window = 1;
    view.id = 1;
    view.focus = true;
    view.departed = Default::default();
    view.phase = "ready";
    let mut shell = open(size.grid()).await.unwrap();
    loop {
        let snapshot = session::next(Some(&shell)).await.unwrap();
        shell.through = snapshot.through;
        shell.encoding_revision = snapshot.update.encoding_revision;
        assert!(!snapshot.stage.terminal());
        if session::ready(&snapshot) {
            break;
        }
    }
    shell.local = Some(moke_desktop::local_shell::PasteShell::Cmd);
    shell.visibility(true).await.unwrap();
    view.shell = Some(shell);
    view
}

#[test]
fn composed_text_counts_as_input_and_its_end_does_not() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut view = command_view(&kernel).await;
            let session = view.shell.as_ref().unwrap().session.clone();
            // Leaving the window ends a composition, or tells of none.
            for (text, counts) in [("", false), ("ni", true), ("nih", true), ("", false)] {
                let place = session.place().await;
                assert!(place.is_some());
                view.action(&kernel, Message::Compose(text.into()))
                    .await
                    .unwrap();
                assert_eq!(session.place().await != place, counts, "{text}");
                assert_eq!(view.place().await.is_some(), text.is_empty());
            }
            view.close(&kernel).await;
        })
        .await
        .unwrap()
    })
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
            view.finish_input(End::Complete(copied)).await;
            assert_eq!(text(&view).await, "echo MOKE-OK");
            assert_eq!(
                exchange(0, None, Default::default(), 1, TEXT)
                    .await
                    .unwrap()
                    .text(),
                "echo MOKE-OK"
            );
            // Nor does a blank that is double-clicked replace it.
            for action in [1, 2] {
                let blank = Pointer {
                    clicks: 2,
                    ..pointer(action, 60)
                };
                view.pointer(blank, 0).await.unwrap();
            }
            assert!(view.end.is_some() && view.transfer.is_none());
            assert_eq!(text(&view).await, "");
            // Asked for, it ends the selection, so that the next Ctrl+C
            // interrupts the program. A command is answered all the same.
            view.shared.events.accept(7).unwrap();
            view.action(
                &kernel,
                Message::Command(view.id, 7, Op::Copy, Default::default(), Value::Null),
            )
            .await
            .unwrap();
            assert!(view.end.is_none() && view.transfer.is_none());
            assert!(!view.surface.selected.load(Ordering::Acquire));
            let answered = json!({"id":7,"status":"ok"});
            assert!(crate::tests::drain(&view.shared.events).contains(&answered));
            assert_eq!(
                exchange(0, None, Default::default(), 1, TEXT)
                    .await
                    .unwrap()
                    .text(),
                "echo MOKE-OK"
            );
            view.shared.auto_copy.store(false, Ordering::Release);
            view.gesture(None).await.unwrap();
            assert!(text(&view).await.contains("echo MOKE-OK"));
            view.pointer(pointer(1, 0), 0).await.unwrap();
            view.pointer(pointer(0, 11), 0).await.unwrap();
            view.pointer(pointer(2, 11), 0).await.unwrap();
            assert!(view.surface.selected.load(Ordering::Acquire));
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
                assert_eq!(result, Ok(Delivery::Inline));
                view.finish_input(End::Complete(result)).await;
                assert!(!view.surface.selected.load(Ordering::Acquire));
                assert_eq!(
                    exchange(0, None, Default::default(), 1, TEXT)
                        .await
                        .unwrap()
                        .text(),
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
            view.action(&kernel, Message::Text("queued".to_owned().into(), 0))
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
            view.action(&kernel, Message::Key(interrupt, 0))
                .await
                .unwrap();
            assert!(view.transfer.is_none());
            assert!(view.early.is_empty());
            view.close(&kernel).await;
        })
        .await
        .unwrap()
    })
}

// A multiplexer that asked for the mouse, with one pane or more. What it gets
// is what counts, next to whether something is selected here.
#[test]
fn the_multiplexer_gets_clicks_and_the_wheel_but_no_selection() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let screen = b"\x1b[?1002h\x1b[?1006h\x1b[H\x1b[2Jone two three".to_vec();
            let open = async |size| Shell::sample(&kernel, 1, size, screen).await;
            let mut view = shown(open).await;
            wait_for_line(&mut view, "one two three").await;
            assert!(view.frame.as_ref().unwrap().modes.mouse);
            let size = view.size;
            let grid = size.grid();
            let event = |action, col: i32| Pointer {
                x: size.padding() + col * i32::from(grid.cell_width),
                y: size.px(10) as i32 + 1,
                delta: 0,
                action,
                button: 1,
                clicks: 1,
                modifiers: 0,
            };
            let pane = |wants_mouse, panes| Some(MousePane { wants_mouse, panes });
            let quiet = pane(false, 1);
            let at = |col, pressed| (0, col + 1, 1, pressed, 1);
            let dragged = |col| (32, col + 1, 1, true, 1);
            let whole = vec![at(1, true), dragged(4), at(4, false)];
            for (name, told, clicks, modifiers, cols, sent, selected) in [
                (
                    "click",
                    quiet,
                    1,
                    0,
                    [2, 2],
                    vec![at(2, true), at(2, false)],
                    false,
                ),
                ("drag", quiet, 1, 0, [1, 4], vec![], true),
                ("word", quiet, 2, 0, [1, 1], vec![], true),
                ("line", quiet, 3, 0, [1, 1], vec![], true),
                ("program", pane(true, 1), 1, 0, [1, 4], whole.clone(), false),
                ("panes", pane(false, 2), 1, 0, [1, 4], whole.clone(), false),
                ("unknown", None, 1, 0, [1, 4], whole.clone(), false),
                (
                    "shift",
                    pane(true, 1),
                    1,
                    input::SHIFT,
                    [1, 4],
                    vec![],
                    true,
                ),
            ] {
                view.select(false);
                SENT.take();
                let [from, to] = cols;
                for mut p in [event(1, from), event(0, to), event(2, to)] {
                    p.modifiers = modifiers;
                    p.clicks = if p.action == 1 { clicks } else { 0 };
                    view.point(p, 0, told).await.unwrap();
                }
                assert_eq!(SENT.take(), sent, "{name}");
                assert_eq!(view.end.is_some(), selected, "{name}");
            }
            // One step of the wheel is one event, also while selecting. Never a key.
            view.select(false);
            view.point(event(1, 1), 0, quiet).await.unwrap();
            view.point(event(0, 4), 0, quiet).await.unwrap();
            for (delta, button) in [(120, 64), (-240, 65)] {
                let turn = Pointer {
                    delta,
                    ..event(3, 4)
                };
                view.point(turn, 0, quiet).await.unwrap();
                let times = delta.unsigned_abs() as usize / 120;
                assert_eq!(SENT.take(), [(button, 5, 1, true, times)]);
            }
            view.point(event(4, 4), 0, quiet).await.unwrap();
            // What is under the button may be drawn again meanwhile.
            view.point(event(1, 2), 0, quiet).await.unwrap();
            view.select(false);
            view.point(event(0, 2), 0, quiet).await.unwrap();
            view.point(event(2, 2), 0, quiet).await.unwrap();
            assert_eq!(SENT.take(), [at(2, true), at(2, false)]);
            // Another pane came to the front with the button down.
            view.point(event(1, 2), 0, quiet).await.unwrap();
            view.motion.cancel_click();
            view.point(event(2, 2), 0, None).await.unwrap();
            assert_eq!(SENT.take(), []);
            // The program has gone with its connection: nothing is left to tell.
            view.close(&kernel).await;
            for p in [event(1, 2), event(2, 2), event(3, 2)] {
                view.point(p, 0, None).await.unwrap();
            }
            assert_eq!(SENT.take(), []);
        })
        .await
        .unwrap()
    })
}

// Drive the same task as the hub until it publishes its prompt. No timer
// stands in for the clipboard, the session turn, or the user's decision.
pub(super) async fn prompt(view: &mut View) -> Value {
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
            view.action(
                &kernel,
                Message::Text("echo ^SKIPPED\n".to_owned().into(), 0),
            )
            .await
            .unwrap();
            let previous = prompt(&mut view).await;
            let old = previous["token"].as_u64().unwrap();
            assert_eq!(previous["lines"], 1);
            view.decide_paste(old, false).await.unwrap();
            assert!(!view.pasting());

            COPIED.with(|slot| slot.replace("echo ^FIRST\r\necho ^LAST\r\n".into()));
            let flag = view.shared.events.accept(1).unwrap();
            view.action(
                &kernel,
                Message::Command(1, 1, Op::Paste, flag, json!({"sequence":1})),
            )
            .await
            .unwrap();
            view.action(&kernel, Message::Text("queued".to_owned().into(), 0))
                .await
                .unwrap();
            let value = prompt(&mut view).await;
            assert_eq!(value["lines"], 2);
            assert_eq!(value["first"], json!(["echo ^FIRST", "echo ^LAST"]));
            let token = value["token"].as_u64().unwrap();
            assert_ne!(old, token);
            // Minimize while a paste waits for the user, then restore the
            // same surface with a new graphics generation and keyboard lease.
            let size = view.size;
            let place = view.place().await.unwrap();
            view.shared.renew_window(Some(false));
            view.action(&kernel, Message::Focus(None)).await.unwrap();
            view.action(&kernel, Message::Size(Size::default(), 2))
                .await
                .unwrap();
            assert!(view.waiting_for_paste());
            view.shared.renew_window(Some(true));
            view.action(&kernel, Message::Size(size, 3)).await.unwrap();
            view.action(&kernel, Message::Focus(Some(Default::default())))
                .await
                .unwrap();
            assert_eq!(view.place().await, Some(place));
            assert!(view.waiting_for_paste());
            assert_eq!(view.decide_paste(old, true).await, Err("stale"));
            COPIED.with(|slot| slot.replace("echo ^REPLACED\r".into()));
            view.decide_paste(token, true).await.unwrap();
            assert!(view.early.is_empty());
            assert_eq!(view.decide_paste(token, true).await, Err("stale"));
            let result = transfer::next(&mut view.transfer).await;
            assert_eq!(result, Ok(Delivery::Inline));
            view.finish_input(End::Complete(result)).await;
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
fn clipboard_failure_preserves_the_next_paste_but_not_an_orphaned_enter() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut view = command_view(&kernel).await;
            let clock = view.shared.input_epoch.clone();
            let stroke = |vk, scan: u32, modifiers| {
                let key = Key {
                    message: 256,
                    vk,
                    scan_flags: scan << 16 | 1,
                    modifiers,
                };
                Message::Key(
                    input::Keys::default().claim(key, false).unwrap(),
                    clock.stamp(),
                )
            };
            for error in ["no_text", "clipboard", "cancelled"] {
                view.start_transfer(Action::Paste(1), 0, Default::default())
                    .await
                    .unwrap();
                view.action(&kernel, stroke(13, 28, 0)).await.unwrap();
                view.action(&kernel, stroke(86, 47, 9)).await.unwrap();
                view.action(
                    &kernel,
                    Message::Text("tail".to_owned().into(), clock.stamp()),
                )
                .await
                .unwrap();
                view.resume_input(&kernel, End::Complete(Err(error))).await;
                assert!(view.pasting(), "{error}");
                assert!(matches!(&view.early[..], [Message::Text(s, _)] if s.as_str() == "tail"));
                view.finish_input(End::Complete(Err("closed"))).await;
            }
            view.start_transfer(Action::Paste(1), 0, Default::default())
                .await
                .unwrap();
            view.action(&kernel, stroke(86, 47, 9)).await.unwrap();
            view.action(&kernel, Message::Focus(None)).await.unwrap();
            view.action(&kernel, Message::Focus(Some(Default::default())))
                .await
                .unwrap();
            view.resume_input(&kernel, End::Complete(Err("cancelled")))
                .await;
            assert!(!view.pasting() && view.early.is_empty());
            view.close(&kernel).await;
        })
        .await
        .unwrap();
    });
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
            view.action(
                &kernel,
                Message::Text("echo ^UNSENT\n".to_owned().into(), 0),
            )
            .await
            .unwrap();
            prompt(&mut view).await;
            view.shell.as_ref().unwrap().session.stop();
            view.finish_input(End::Complete(Err("cancelled"))).await;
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

mod find;

#[test]
fn releasing_enter_after_a_question_ends_is_not_another_answer() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            let open = async |size| Shell::sample(&kernel, 1, size, b"ready".to_vec()).await;
            let mut view = shown(open).await;
            // The kernel has completed the question but its next snapshot
            // has not reached the view yet.
            view.shell.as_mut().unwrap().question = 1;
            let mut keys = input::Keys::default();
            let enter = Key {
                message: 0x100,
                vk: 13,
                scan_flags: 1,
                modifiers: 0,
            };
            let down = keys.claim(enter, false).unwrap();
            let up = keys
                .claim(
                    Key {
                        message: 0x101,
                        ..enter
                    },
                    false,
                )
                .unwrap();
            assert_eq!(view.key(up).await, Ok(()));
            assert_eq!(view.key(down).await, Err("input"));
            view.close(&kernel).await;
        })
        .await
        .unwrap()
    })
}

mod answer;

#[test]
fn ctrl_click_owns_only_the_link_and_its_release() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut v = command_view(&kernel).await;
            let url = "https://example.org/?a=1&b=2#frag";
            v.write(Input::Bytes(
                format!("echo go {}\r", url.replace('&', "^&")).into_bytes(),
            ))
            .await
            .unwrap();
            let row = wait_for_line(&mut v, &format!("go {url}")).await;
            let drawn = graphics::Presented::from(v.surface.scene().as_ref());
            let grid = v.size.grid();
            let event = |action, col| Pointer {
                x: v.size.padding() + col * i32::from(grid.cell_width),
                y: 11 + row * i32::from(grid.cell_height),
                action,
                modifiers: 8,
                button: u32::from(action != 5),
                clicks: 1,
                delta: 0,
            };
            let hover = event(5, 8);
            let press = event(1, 8);
            let up = event(2, 8);
            let miss = event(1, 0);
            v.panel_pointer(hover, 0, Default::default()).await.unwrap();
            assert_eq!(v.hover.spans[0].start, 3);
            v.panel_pointer(press, 0, drawn.clone()).await.unwrap();
            v.panel_pointer(up, 0, Default::default()).await.unwrap();
            let event = crate::tests::drain(&v.shared.events)
                .into_iter()
                .find(|e| e["event"] == "openLink")
                .unwrap();
            assert_eq!(event, json!({"view":1,"event":"openLink","value":url}));
            assert!(!v.motion.dragging() && v.held.is_none());
            v.panel_pointer(
                Pointer {
                    modifiers: 0,
                    ..hover
                },
                0,
                Default::default(),
            )
            .await
            .unwrap();
            assert!(v.hover.spans.is_empty());
            v.panel_pointer(miss, 0, drawn).await.unwrap();
            assert!(v.motion.dragging());
            v.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn osc52_writes_once_only_in_the_receiving_visibility_epoch() {
    use moke_vt::engine::Mutation;
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut v = command_view(&kernel).await;
            v.sync_visibility().await.unwrap();
            let session = v.shell.as_ref().unwrap().session.clone();
            let output = |bytes, visible, visibility_epoch| {
                let session = session.clone();
                async move {
                    session
                        .turn(move |d| {
                            d.terminal().apply_mutation(
                                "local-1".into(),
                                Mutation::Feed {
                                    bytes,
                                    visible,
                                    visibility_epoch,
                                },
                            )
                        })
                        .await
                        .unwrap()
                        .unwrap()
                        .events
                }
            };
            COPIED.with(|t| t.replace("old".into()));
            for payload in ["?".into(), "A".repeat(1 << 20)] {
                let events = output(format!("\x1b]52;c;{payload}\x07").into_bytes(), true, 1).await;
                assert!(events.is_empty());
            }
            let request = b"\x1b]52;c;bmV3\x07";
            let events = output(request.to_vec(), true, 1).await;
            v.program_copy(osc52::sample(&events)).await;
            COPIED.with(|t| assert_eq!(t.replace("later".into()), "new"));
            let old = Arc::downgrade(&v.shell.as_ref().unwrap().visibility_owner);
            v.shell.as_mut().unwrap().visibility(false).await.unwrap();
            assert!(output(request.to_vec(), false, 2).await.is_empty());
            v.shell.as_mut().unwrap().visibility(true).await.unwrap();
            assert!(old.upgrade().is_none());
            v.program_copy(osc52::sample(&events)).await;
            COPIED.with(|t| assert_eq!(t.borrow().as_str(), "later"));
            v.close(&kernel).await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn dropped_files_and_clipboard_files_share_the_local_paste_path() {
    use crate::attachment::Attachment;
    use crate::image::Image;
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut v = command_view(&kernel).await;
            let paths = vec![r"C:\a b&1".to_owned()];
            v.write(Input::Bytes(b"echo ^FILES ".to_vec()))
                .await
                .unwrap();
            for action in [Action::Files(paths.clone()), Action::Paste(1)] {
                if matches!(action, Action::Paste(_)) {
                    FILES.set(Some(Attachment::Files(paths.clone())));
                }
                v.start_transfer(action, 0, Default::default())
                    .await
                    .unwrap();
                let result = transfer::next(&mut v.transfer).await;
                assert_eq!(result, Ok(Delivery::Inline));
                v.finish_input(End::Complete(result)).await;
            }
            // Only this explicit return should submit the whole line.
            v.write(Input::Bytes(b"done\r".to_vec())).await.unwrap();
            wait_for_line(&mut v, r#"FILES "C:\a b&1" "C:\a b&1" done"#).await;
            assert_eq!(
                Attachment::Image(Image::Png(vec![1]))
                    .prepare(&TEXT, || true)
                    .err(),
                Some("no_text")
            );
            v.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn a_link_click_cannot_follow_a_pending_fractional_scroll_or_steal_shift() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let open = async |size: moke_vt::Size| {
                let rows = "\r\n".repeat(usize::from(size.rows) - 2);
                let text = format!(
                    "\x1b[?1002h\x1b[?1006h\x1b[H\x1b[2J\
                    https://example.org/one\r\nhttps://example.org/two\r\n{rows}ready"
                );
                Shell::sample(&kernel, 1, size, text.into_bytes()).await
            };
            let mut v = shown(open).await;
            wait_for_line(&mut v, "ready").await;
            v.scroll(1).await.unwrap();
            let draw = graphics::Presented::from(v.surface.scene().as_ref());
            let mut p = Pointer {
                x: v.size.padding() + 4,
                y: v.size.px(10) as i32 + i32::from(v.size.grid().cell_height) - 1,
                action: 1,
                modifiers: 8,
                button: 1,
                clicks: 1,
                delta: 0,
            };
            let opened = |v: &View| {
                crate::tests::drain(&v.shared.events)
                    .iter()
                    .any(|e| e["event"] == "openLink")
            };
            v.cropped = 60;
            SENT.take();
            v.panel_pointer(p, 0, draw.clone()).await.unwrap();
            v.panel_pointer(Pointer { action: 2, ..p }, 0, Default::default())
                .await
                .unwrap();
            assert!(!opened(&v));
            assert_eq!(SENT.take().len(), 2);
            v.cropped = 0;
            p.modifiers |= input::SHIFT;
            v.panel_pointer(p, 0, draw.clone()).await.unwrap();
            assert!(!opened(&v) && v.motion.dragging());
            v.panel_pointer(Pointer { action: 2, ..p }, 0, Default::default())
                .await
                .unwrap();
            p.modifiers = 8;
            v.panel_pointer(p, 0, draw).await.unwrap();
            v.panel_pointer(Pointer { action: 2, ..p }, 0, Default::default())
                .await
                .unwrap();
            assert!(opened(&v));
            assert!(SENT.take().is_empty());
            v.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn the_shown_picture_tells_which_rows_somebody_follows() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            // An editor, with its status in the last row and the cursor above.
            let open = async |size: moke_vt::Size| {
                let text = format!("\x1b[{}Hstatus\x1b[3;5H", size.rows);
                Shell::sample(&kernel, 1, size, text.into_bytes()).await
            };
            let mut v = shown(open).await;
            let last = wait_for_line(&mut v, "status").await as u16;
            // A tab that never started has no frame to wait for. A tab
            // returning to its saved picture must wait for presentation.
            let mut empty = View::new(v.shared.clone(), Default::default());
            empty.window = 1;
            empty.size = v.size;
            empty.generation = 10;
            empty.surface = Surface::new(10);
            v.generation = 11;
            v.surface = Surface::new(11);
            let strip = |generation, ended| {
                let panel = if generation == 10 {
                    &empty.surface
                } else {
                    &v.surface
                };
                panel.strip(v.size, generation, 48, -1, ended)
            };
            assert_eq!(strip(10, true), BUSY);
            empty.paint();
            assert_eq!(strip(10, true), 1);
            assert_eq!(strip(10, false), BUSY);
            assert_eq!(strip(11, true), BUSY);
            v.paint();
            assert_eq!(strip(11, true), BUSY);
            let mut scene = (*v.surface.scene()).clone();
            v.surface.show(&v.shared);
            assert_eq!(strip(11, true), 0);
            let watched = v.surface.presented().watched;
            assert_eq!((watched.cursor, watched.last), (Some(2), Some(last)));
            let anchor = |scene: &graphics::Scene| {
                graphics::Presented::from(scene).menu_point(v.size, v.generation)
            };
            assert_eq!(anchor(&scene), Some((14 + 4 * 8, 10 + 3 * 18)));
            scene.crop = 7;
            assert_eq!(v.surface.presented().crop, 0);
            v.surface
                .submit(&v.shared, v.generation, v.size, Some(scene.clone()));
            v.surface.show(&v.shared);
            assert_eq!(v.surface.presented().crop, 7);
            assert_eq!(anchor(&scene), Some((46, 57)));
            scene.generation += 1;
            assert_eq!(anchor(&scene), None);
            v.close(&kernel).await;

            let mut hidden = shown(async |size| {
                Shell::sample(&kernel, 2, size, b"\x1b[?25lhidden".to_vec()).await
            })
            .await;
            wait_for_line(&mut hidden, "hidden").await;
            let scene = hidden.surface.scene();
            let drawn = graphics::Presented::from(scene.as_ref());
            assert_eq!(drawn.menu_point(hidden.size, hidden.generation), None);
            hidden.close(&kernel).await;

            let mut top =
                shown(async |size| Shell::sample(&kernel, 3, size, b"top".to_vec()).await).await;
            wait_for_line(&mut top, "top").await;
            let mut scene = (*top.surface.scene()).clone();
            // Fractional scrolling moves the first row into the top margin.
            scene.crop = 7;
            for (height, expected) in [(9, None), (10, None), (11, Some((38, 10)))] {
                scene.size.height = height;
                let drawn = graphics::Presented::from(&scene);
                assert_eq!(drawn.menu_point(scene.size, scene.generation), expected);
            }
            top.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn fractional_wheel_and_repeated_edge_drag_follow_the_rendered_rows() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut v = shown(async |size| {
                let mut rows = String::new();
                for line in 0..85 {
                    rows.push_str(&format!(
                        "line {line:02}  terminal content  https://example.org/{line}\r\n"
                    ));
                }
                rows.push_str("complete");
                Shell::sample(&kernel, 1, size, rows.into_bytes()).await
            })
            .await;
            wait_for_line(&mut v, "complete").await;
            let event = |action, button, delta, y| Pointer {
                x: 146,
                y,
                delta,
                action,
                button,
                clicks: 1,
                modifiers: 0,
            };
            let factor = input::wheel_lines(v.size.grid().rows);
            if factor > 0 {
                for delta in [120, -120, 8, 7, -5] {
                    let frame = v.frame.as_ref().unwrap();
                    let (lines, crop) =
                        pointer::advance(frame.first, frame.history, v.cropped, delta * factor);
                    let first = frame.first - lines;
                    v.pointer(event(3, 0, delta, 73), 0).await.unwrap();
                    assert_eq!((v.frame.as_ref().unwrap().first, v.cropped), (first, crop));
                }
            }
            v.pointer(event(1, 1, 0, 160), 0).await.unwrap();
            let start = v.frame.as_ref().unwrap().first;
            for n in 1..=4 {
                v.pointer(event(0, 1, 0, -12), 0).await.unwrap();
                assert_eq!(v.frame.as_ref().unwrap().first, start - n);
            }
            assert!(v.end.is_some());
            v.pointer(event(2, 1, 0, -12), 0).await.unwrap();
            assert!(!v.motion.dragging());
            v.close(&kernel).await;
        })
        .await
        .unwrap();
    })
}

pub(super) async fn begin_copy(view: &mut View) {
    wait_for_line(view, "ready").await;
    view.gesture(None).await.unwrap();
    COPIED.take();
    view.start_transfer(Action::Copy { automatic: false }, 0, Default::default())
        .await
        .unwrap();
    assert!(view.transfer.is_some() && !view.pasting());
}

pub(super) async fn finish_copy(view: &mut View) {
    assert!(
        view.transfer.is_some(),
        "copy lost while its destination was still available"
    );
    let result = transfer::next(&mut view.transfer).await;
    assert_eq!(result, Ok(Delivery::Inline));
    view.finish_input(End::Complete(result)).await;
    assert_eq!(COPIED.take().trim(), "ready");
}
