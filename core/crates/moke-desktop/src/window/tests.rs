// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use moke_domain::{TmuxSessionRef, TmuxWireServer};
use moke_ssh::HostKeys;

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
fn a_restored_tab_is_titled_by_its_session_and_never_by_the_number() {
    let t = TmuxSessionRef {
        id: "$4".into(),
        name: "build box".into(),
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
    let tab = |remote: Value, own: &str| {
        let open = json!({"host":{"source":"saved","id":"a"},"remote":remote});
        let raw = json!({"v":1,"active":0,"tabs":[{"pinned":false,"focus":0,"zoom":null,
            "root":{"pane":{"title":own,"dir":"","open":open}}}]});
        let window = Window::decode(raw.to_string().as_bytes()).unwrap();
        assert!(window == Window::decode(&window.encode().unwrap()).unwrap());
        window.tabs.into_iter().next().unwrap()
    };
    let mut raw = json!({"mode":"attached","targetKey":a.keys.target,
        "id":t.id,"name":t.name,"created":t.created,"server":{"pid":t.server.pid,
        "started":t.server.started,"path":t.server.socket_path,"boot":t.server.boot_id,
        "ticks":t.server.started_ticks,"device":t.server.socket_device,"inode":t.server.socket_inode},
        "route":"a".repeat(64)});
    let card = json!({"name":"Cedar","address":"192.0.2.1"});
    for (name, own, title) in [
        (json!("build box"), "", "build box"),
        (json!("build box"), "Review", "build box · Review"),
        // Written before names were kept, or not a name at all.
        (Value::Null, "", "Cedar"),
        (json!("$4"), "", "Cedar"),
        (json!("a\nb"), "", "Cedar"),
        (json!("a\u{202e}b"), "", "Cedar"),
        (json!("a".repeat(5000)), "", "Cedar"),
        (json!(7), "Review", "Review"),
    ] {
        raw["name"] = name;
        let pane = tab(raw.clone(), own);
        assert_eq!(pane.label(Some(&card)), title, "{raw}");
        let Open::Host(Remote {
            destination: Destination::Attached(saved),
            ..
        }) = pane.open
        else {
            panic!("not attached");
        };
        assert!(moke_domain::tmux_same_object(&saved.session, &t));
    }
    raw.as_object_mut().unwrap().remove("name");
    assert_eq!(tab(raw, "").label(None), "");
    let mut replacement = t.clone();
    replacement.created += 1;
    assert!(!moke_domain::tmux_same_object(&t, &replacement));
}

#[test]
fn shutdown_freezes_in_flight_and_dismantled_windows_until_cancelled() {
    use std::{
        sync::{Arc, Mutex, mpsc},
        time::Duration,
    };
    let kernel = moke_kernel::Kernel::new();
    let gate = Fence::default();
    let (entered, ready) = tokio::sync::oneshot::channel();
    let mut entered = Some(entered);
    let (release, wait) = mpsc::channel();
    let saved = Arc::new(Mutex::new(Vec::new()));
    let writes = saved.clone();
    let window = |n| Window {
        tabs: vec![
            Pane {
                open: Open::Shell("cmd".into()),
                title: "".into(),
                dir: "".into()
            };
            n
        ],
        active: 0,
        ..Window::default()
    };
    kernel.handle().block_on(async {
        let writer = Recorder::new(
            gate.clone(),
            move |bytes, allowed| {
                if let Some(tx) = entered.take() {
                    tx.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                if allowed() {
                    writes
                        .lock()
                        .unwrap()
                        .push(Window::decode(bytes).unwrap().tabs.len());
                }
                Ok(())
            },
            || panic!("write"),
        );
        writer.record(window(5));
        tokio::time::timeout(Duration::from_secs(5), ready)
            .await
            .unwrap()
            .unwrap();
        gate.ending(true);
        writer.record(window(1));
        gate.ending(false);
        writer.record(window(6));
        release.send(()).unwrap();
        writer.finish().await;
    });
    assert_eq!(*saved.lock().unwrap(), [6]);
}

#[test]
fn a_tab_opened_from_an_entry_finds_it_after_an_import() {
    let p = crate::config::tests::Profile::new();
    let text = "Host gate\n HostName 10.0.0.1\nHost far\n HostName 10.0.0.2\n ProxyJump gate\n";
    std::fs::write(p.ssh.join("config"), text).unwrap();
    let d = p.writable();
    d.handle().block_on(async {
        let run = async {
            let catalog = &d.catalog;
            let list = catalog.list().await.unwrap();
            let entries = list["config"].as_array().unwrap();
            let card = entries.iter().find(|c| c["name"] == "far").unwrap();
            let host = catalog.resolve(card).await.unwrap();
            d.port.tmux_start().await.unwrap();
            let link = d.sessions.first(host.clone()).await.unwrap();
            let remote = Remote::capture(&link);
            d.sessions.close(&link).await;
            for imported in [false, true] {
                if imported {
                    let preview = catalog.preview_import(&json!({})).await.unwrap();
                    let choices = json!({"revision":preview["revision"],
                        "choices":[{"row":1,"action":"add"}]});
                    let flag = Default::default();
                    let done = catalog.import(&choices, &flag).await.unwrap();
                    assert_eq!(done["added"], 2);
                    assert_eq!(catalog.list().await.unwrap()["config"], json!([]));
                }
                let again = remote.resolve(catalog).await.unwrap();
                assert_eq!(again.target, host.target);
                let window = Window {
                    active: 0,
                    splits: None,
                    tabs: vec![Pane {
                        open: Open::Host(remote.clone()),
                        title: String::new(),
                        dir: String::new(),
                    }],
                };
                let first = window.startup(catalog).await.remove(0);
                assert_eq!(first.card.unwrap()["name"], "far", "{imported}");
            }
            catalog.finish().await;
        };
        let limit = std::time::Duration::from_secs(20);
        tokio::time::timeout(limit, run).await.unwrap();
    });
}
