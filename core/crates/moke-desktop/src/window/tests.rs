// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

#[test]
fn window_round_trip_keeps_order_and_drops_non_layout_fields() {
    let local = json!({"pinned":false,"focus":0,"zoom":null,"root":{"pane":{"title":"editor","dir":"work","open":{"shell":"cmd","command":"ignored"}}}});
    let remote = json!({"pinned":false,"focus":0,"zoom":null,"root":{"pane":{"title":"","dir":"ignored","open":{"host":{"source":"saved","id":"a","password":"ignored"},"remote":{"mode":"shell","route":"a".repeat(64)}}}}});
    let mut raw = json!({"v":1,"active":1,"tabs":[local,remote]});
    let window = Window::decode(raw.to_string().as_bytes()).unwrap();
    let safe = window.encode().unwrap();
    assert!(!String::from_utf8_lossy(&safe).contains("ignored"));
    assert!(window == Window::decode(&safe).unwrap());
    assert_eq!(window.active, 1);
    assert_eq!(window.tabs[0].title, "editor");
    raw["tabs"][0]["root"] = json!({"split":"row"});
    assert_eq!(
        Window::decode(raw.to_string().as_bytes()).err(),
        Some(Invalid::Unsupported)
    );
    assert_eq!(Window::decode(b"{").err(), Some(Invalid::Corrupt));
}

#[test]
fn attached_sessions_round_trip_the_object_but_never_the_name() {
    let t = TmuxSessionRef {
        id: "$4".into(),
        name: "old name".into(),
        created: 10,
        server: TmuxWireServer {
            pid: 40,
            started: 10,
            socket_path: "/tmp/server".into(),
            boot_id: "00000000-0000-0000-0000-000000000001".into(),
            started_ticks: 17,
            socket_device: 3,
            socket_inode: 4,
        },
    };
    let a = Attachment {
        session: t.clone(),
        keys: HostKeys {
            target: "fingerprint".into(),
            jump: None,
        },
    };
    let raw = a.value();
    assert!(!raw.to_string().contains(&t.name));
    let saved = Attachment::decode(&raw).unwrap();
    assert!(moke_domain::tmux_same_object(&saved.session, &t));
    let mut replacement = t;
    replacement.created += 1;
    assert!(!moke_domain::tmux_same_object(&saved.session, &replacement));
}
