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
                assert_eq!(host.text(next, "printf '中文%s\\n' ok", false), OK);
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
            output |= text.contains("中文ok");
        }
        if !shutdown && stale && output {
            host.shutdown();
            shutdown = true;
        }
        assert!(Instant::now() < deadline);
    }
    assert!(shutdown);
    drop(host);
}
