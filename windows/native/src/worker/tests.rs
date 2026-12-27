// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{cell::RefCell, time::Duration};

// Do not read or replace the interactive user's clipboard.
thread_local! {static TEXT: RefCell<String> = const {RefCell::new(String::new())};}
pub(super) async fn exchange(_: usize, text: Option<String>, _: Arc<AtomicBool>) -> Result<String> {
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

#[test]
fn drag_copy_clears_selection_and_paste_reaches_shell() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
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
            let root = std::env::var_os("SystemRoot").unwrap();
            let program = moke_pty::Program {
                program: std::path::PathBuf::from(root)
                    .join("System32")
                    .join("cmd.exe"),
                args: ["/d", "/q"].map(Into::into).into(),
                ..Default::default()
            };
            let mut shell = Shell::open(&kernel, 1, size.grid(), program, "shell".into())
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
            view.pointer(Pointer {
                clicks: 2,
                ..pointer(1, 1)
            })
            .await
            .unwrap();
            view.pointer(pointer(2, 1)).await.unwrap();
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
            view.pointer(Pointer {
                modifiers: input::SHIFT,
                ..pointer(1, 6)
            })
            .await
            .unwrap();
            view.pointer(pointer(2, 6)).await.unwrap();
            assert_eq!(text(&view).await, "echo MOKE");
            view.shared.auto_copy.store(true, Ordering::Release);
            view.pointer(Pointer {
                clicks: 3,
                ..pointer(1, 7)
            })
            .await
            .unwrap();
            view.pointer(pointer(2, 7)).await.unwrap();
            let copied = transfer::next(&mut view.transfer).await;
            view.finish_transfer(copied).await;
            assert_eq!(text(&view).await, "echo MOKE-OK");
            assert_eq!(
                exchange(0, None, Default::default()).await.unwrap(),
                "echo MOKE-OK"
            );
            view.shared.auto_copy.store(false, Ordering::Release);
            view.gesture(None).await.unwrap();
            assert!(text(&view).await.contains("echo MOKE-OK"));
            view.pointer(pointer(1, 0)).await.unwrap();
            view.pointer(pointer(0, 11)).await.unwrap();
            view.pointer(pointer(2, 11)).await.unwrap();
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
                    exchange(0, None, Default::default()).await.unwrap(),
                    "echo MOKE-OK"
                );
            }
            view.write(Input::Bytes(vec![13])).await.unwrap();
            wait_for_line(&mut view, "MOKE-OK").await;
            // Ctrl+C bypasses deferred keys and withdraws the transfer
            // before the first clipboard result can reach the session.
            view.start_transfer(false, 0, Default::default())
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
