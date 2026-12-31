// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_domain::{tmux_machine::TmuxPhase as Phase, *};

fn connection(id: &str, inside: Option<usize>) -> RemoteConnection {
    let server = TmuxWireServer {
        pid: 12,
        started: 34,
        socket_path: "/socket".into(),
        boot_id: "boot".into(),
        started_ticks: 56,
        socket_device: 7,
        socket_inode: 8,
    };
    RemoteConnection {
        scope: TmuxScope {
            target_stamp: "target".into(),
            connection_id: id.into(),
            network_epoch: 1,
        },
        host: "host".into(),
        telnet: false,
        alive: true,
        ready: true,
        read_at: 1,
        phase: Phase::Ready,
        target_changed: false,
        ended: false,
        attached: inside.map(|i| TmuxSessionRef {
            server: server.clone(),
            id: format!("${i}"),
            created: 100,
            name: "old".into(),
        }),
        intent: TmuxIntent::None,
        verified: true,
        previously_attached: inside.is_some(),
        server: Some(server),
        rows: Some(rows(3)),
    }
}

fn rows(n: usize) -> Vec<RemoteRow> {
    (0..n)
        .map(|i| RemoteRow {
            id: format!("${i}"),
            name: format!("row{i}"),
            created: 100,
            clients: 3,
        })
        .collect()
}

#[test]
fn only_live_peers_awaiting_their_first_attachment_are_rechecked() {
    let mut a = connection("a", None);
    a.ready = false;
    a.ready = true;
    let mut b = connection("b", None);
    b.intent = TmuxIntent::Open {
        target: connection("c", Some(0)).attached.unwrap(),
        take_over: false,
    };
    for i in 0..7 {
        let mut other = b.clone();
        match i {
            0 => (),
            1 => other.ready = false,
            2 => other.previously_attached = true,
            3 => other.scope.network_epoch += 1,
            4 => other.ended = true,
            5 => other.target_changed = true,
            _ => other.rows = None,
        }
        let peers = remote_peers_to_refresh(&[a.clone(), other], "a");
        assert_eq!(peers, if i == 0 { vec!["b"] } else { vec![] });
    }
}

#[test]
fn a_name_alone_never_reserves_an_object() {
    let source = connection("a", None);
    let mut b = connection("b", None);
    b.intent = TmuxIntent::Restore {
        name: "row1".into(),
        socket_path: None,
    };
    b.rows = None;
    assert!(!remote_places(&[source.clone(), b], "a", None)[1].here);
    let mut offline = connection("b", Some(1));
    offline.alive = false;
    let rows = remote_places(&[source, offline], "a", None);
    assert!(rows[1].here);
    assert_eq!(rows[1].elsewhere, 3);
}
