// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use RemoteStatus::*;
use moke_domain::{
    tmux_machine::{TmuxPhase as Phase, TmuxUnknownReason as Reason},
    *,
};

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
        persistent: true,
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
        reason: None,
        previously_attached: inside.is_some(),
        server: Some(server),
        rows: Some(rows(3)),
        can_create: true,
        can_refresh: true,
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

fn section(all: &[RemoteConnection]) -> RemoteSection {
    let mut result = remote_sections(all, Some("a"));
    assert_eq!(result.len(), 1);
    result.pop().unwrap()
}

#[test]
fn every_eligible_terminal_has_content() {
    for mask in 0..1024 {
        let flag = |bit: i32| (mask & (1 << bit)) != 0;
        for phase in [
            Phase::Idle,
            Phase::Checking,
            Phase::Ready,
            Phase::Error,
            Phase::NotInstalled,
        ] {
            let mut a = connection("a", flag(0).then_some(0));
            a.persistent = flag(1);
            a.telnet = flag(2);
            a.alive = flag(3);
            a.ready = flag(4);
            a.target_changed = flag(5);
            a.rows = flag(6).then(|| rows(if flag(7) { 0 } else { 3 }));
            a.phase = phase;
            a.can_create = flag(8);
            let mut all = vec![a];
            if flag(9) {
                all.push(connection("b", Some(1)));
            }
            let result = remote_sections(&all, Some("a"));
            if !flag(2) && (flag(0) || flag(1)) {
                assert_eq!(result.len(), 1, "{mask} {phase:?}");
                let s = &result[0];
                if flag(9) {
                    // A live peer with a verified list must win over any unusable front.
                    assert!(
                        matches!(s.status, List | Empty | AllOpen),
                        "{mask} {phase:?} {s:?}"
                    );
                    let page = remote_sections(&all, None);
                    assert!(
                        matches!(page[0].status, List | Empty | AllOpen),
                        "{mask} {phase:?} {page:?}"
                    );
                }
                assert!(s.status != List || s.unopened.as_ref().is_some_and(|v| !v.is_empty()));
            } else {
                assert!(result.is_empty());
            }
        }
    }
}

#[test]
fn read_states_and_actions() {
    for (phase, count, permit, status, create, retry, unopened) in [
        (Phase::Idle, None, false, Checking, false, false, None),
        (Phase::Checking, None, false, Checking, false, false, None),
        (
            Phase::Checking,
            Some(3),
            true,
            List,
            true,
            false,
            Some(vec![1, 2]),
        ),
        (
            Phase::Ready,
            Some(3),
            true,
            List,
            true,
            false,
            Some(vec![1, 2]),
        ),
        (
            Phase::Ready,
            Some(1),
            true,
            AllOpen,
            true,
            false,
            Some(vec![]),
        ),
        (
            Phase::Ready,
            Some(0),
            true,
            Empty,
            true,
            false,
            Some(vec![]),
        ),
        (Phase::Error, None, false, Failed, false, true, None),
        (
            Phase::Error,
            Some(3),
            false,
            Failed,
            false,
            true,
            Some(vec![1, 2]),
        ),
        (
            Phase::Error,
            Some(3),
            true,
            Failed,
            true,
            true,
            Some(vec![1, 2]),
        ),
        (
            Phase::NotInstalled,
            Some(3),
            true,
            NotInstalled,
            false,
            false,
            None,
        ),
    ] {
        let mut a = connection("a", Some(0));
        a.phase = phase;
        a.rows = count.map(rows);
        a.can_create = permit;
        let s = section(&[a]);
        assert_eq!(
            (s.status, s.can_create, s.can_retry, s.unopened),
            (status, create, retry, unopened)
        );
    }
}

#[test]
fn grouping_only_changes_the_open_list() {
    use SessionGrouping::*;
    for grouping in [Host, Project, Connection, None] {
        for inside in [Option::None, Some(0)] {
            let mut a = connection("a", inside);
            a.rows = Some(rows(15 + usize::from(inside.is_some())));
            let open = SessionListRow {
                display_name: a.host.clone(),
                group: "group".into(),
                target_key: a.scope.target_stamp.clone(),
                path: Some("/work".into()),
                directory_key: Option::None,
                directory_label: Option::None,
                started_at: 1,
                last_activity_at: 1,
            };
            let projection = project_sessions(&[open], grouping, SessionSort::Created, &[]);
            assert_eq!(projection.sections.len(), 1);
            assert_eq!(
                section(&[a]).unopened.unwrap().len(),
                15,
                "{grouping:?} {inside:?}"
            );
        }
    }
}

#[test]
fn live_source_and_open_rows_have_distinct_requirements() {
    let mut a = connection("a", None);
    let mut b = connection("b", Some(1));
    b.read_at = 2;
    let c = connection("c", Some(1));
    let s = section(&[a.clone(), b.clone(), c]);
    assert_eq!(s.source.as_deref(), Some("a"));
    assert_eq!(s.unopened, Some(vec![0, 2]));
    a.alive = false;
    let offline = section(&[a.clone()]);
    assert_eq!(offline.status, Disconnected);
    assert_eq!(offline.source, None);
    assert!(!offline.can_create && !offline.can_retry && offline.unopened.is_none());
    assert!(remote_sections(&[a.clone()], None).is_empty());
    let s = section(&[a.clone(), b.clone()]);
    assert_eq!(s.source.as_deref(), Some("b"));
    assert!(s.can_create);
    for change in 0..4 {
        let mut other = b.clone();
        match change {
            0 => other.host = "copy".into(),
            1 => other.scope.target_stamp = "other".into(),
            2 => other.scope.network_epoch += 1,
            _ => other.target_changed = true,
        }
        assert_eq!(section(&[a.clone(), other.clone()]).status, Disconnected);
        let all = [connection("a", None), other];
        assert_eq!(section(&all).unopened, Some(vec![0, 1, 2]));
        assert_eq!(
            remote_sections(&all, None).len(),
            if change == 0 { 2 } else { 1 }
        );
    }
    b.host = "another".into();
    b.scope.target_stamp = "another".into();
    let all = [connection("a", Some(0)), b];
    assert_eq!(remote_sections(&all, None).len(), 2);
    assert_eq!(section(&all).unopened, Some(vec![1, 2]));
}

#[test]
fn only_live_peers_awaiting_their_first_attachment_are_rechecked() {
    let mut a = connection("a", None);
    a.ready = false;
    let pending = section(&[a.clone()]);
    assert_eq!(pending.status, Checking);
    assert!(pending.source.is_none() && !pending.can_create);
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
fn both_entries_prefer_a_usable_source() {
    fn viewer(id: &str, status: RemoteStatus, at: i64) -> RemoteConnection {
        let mut c = connection(id, None);
        c.read_at = at;
        c.verified = status == List;
        c.can_create = c.verified;
        c.phase = match status {
            List | TargetChanged => Phase::Ready,
            Checking => Phase::Checking,
            NotInstalled => Phase::NotInstalled,
            _ => Phase::Error,
        };
        c.reason = match status {
            Unsupported => Some(Reason::Unsupported),
            ReconnectRequired => Some(Reason::ReconnectRequired),
            _ => None,
        };
        if status == Checking {
            c.rows = None;
        }
        c.target_changed = status == TargetChanged;
        c
    }
    // A is in front and has the newer read, including after a failed refresh.
    for (a, b, expected, status) in [
        (Failed, List, "b", List),
        (Unsupported, List, "b", List),
        (ReconnectRequired, Checking, "b", Checking),
        (Checking, List, "b", List),
        (NotInstalled, List, "b", List),
        (Failed, Failed, "a", Failed),
        (TargetChanged, List, "b", List),
        (TargetChanged, Failed, "b", Failed),
        (List, List, "a", List),
    ] {
        let all = [viewer("a", a, 10), viewer("b", b, 1)];
        for front in [Some("a"), None] {
            let result = remote_sections(&all, front);
            assert_eq!(
                result[0].source.as_deref(),
                Some(expected),
                "{a:?} {b:?} {front:?}"
            );
            assert_eq!(result[0].status, status);
        }
    }
    for status in [Unsupported, ReconnectRequired, TargetChanged] {
        let all = [viewer("a", status, 1)];
        for front in [Some("a"), None] {
            let result = remote_sections(&all, front);
            let s = &result[0];
            assert_eq!(s.status, status);
            assert!(!s.can_retry && !s.can_create);
            if status == TargetChanged {
                assert!(s.source.is_none() && s.unopened.is_none());
            }
        }
    }
    let mut stale = viewer("a", List, 20);
    stale.verified = false;
    let mut other = viewer("b", List, 1);
    assert_eq!(
        section(&[stale, other.clone()]).source.as_deref(),
        Some("b")
    );
    other.scope.network_epoch += 1;
    assert_eq!(
        section(&[viewer("a", TargetChanged, 1), other]).status,
        TargetChanged
    );
}

#[test]
fn restoring_reserves_a_name_only_until_the_first_snapshot() {
    let source = connection("a", None);
    for (case, reserved) in [
        ("pending", true),
        ("matching socket", true),
        ("other socket", false),
        ("other name", false),
        ("read", false),
        ("ended", false),
        ("offline", false),
        ("moved", false),
        ("other host", false),
        ("other network", false),
    ] {
        let mut b = connection("b", None);
        b.intent = TmuxIntent::Restore {
            name: if case == "other name" {
                "missing"
            } else {
                "row1"
            }
            .into(),
            socket_path: match case {
                "matching socket" => Some("/socket".into()),
                "other socket" => Some("/elsewhere".into()),
                _ => None,
            },
        };
        if case != "read" {
            b.rows = None;
        }
        b.ended = case == "ended";
        b.alive = case != "offline";
        b.target_changed = case == "moved";
        if case == "other host" {
            b.host = "copy".into();
        }
        if case == "other network" {
            b.scope.network_epoch += 1;
        }
        let all = [source.clone(), b];
        let places = remote_places(&all, "a", None);
        assert_eq!(places[1].here, reserved, "{case}");
        assert_eq!(places[1].elsewhere, 3);
        assert_eq!(
            section(&all).unopened.unwrap(),
            if reserved { vec![0, 2] } else { vec![0, 1, 2] },
            "{case}"
        );
    }
}
