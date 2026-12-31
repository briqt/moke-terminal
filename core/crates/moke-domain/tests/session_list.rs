// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use Destination::*;
use ListingState::*;
use moke_domain::*;
use std::collections::HashSet;

fn item(h: usize, kind: usize) -> ListedSession {
    ListedSession {
        host: h.to_string(),
        epoch: 1,
        changed: false,
        row: SessionListRow {
            display_name: "host".into(),
            group: "work".into(),
            target_key: h.to_string(),
            path: None,
            directory_key: None,
            directory_label: None,
            started_at: 0,
            last_activity_at: 0,
        },
        destination: if kind == 0 { Undecided } else { Shell },
        catalog: (kind == 0).then(|| catalog(Connecting, 0)),
    }
}
fn catalog(state: ListingState, count: usize) -> RemoteCatalog {
    RemoteCatalog {
        state,
        read_at: 1,
        keys: (0..count).map(|i| i.to_string()).collect(),
    }
}
fn remote(n: usize) -> Destination {
    Remote { key: n.to_string() }
}
fn screen(rows: &[ListedSession], collapsed: bool) -> String {
    let view = session_list(
        rows,
        SessionGrouping::Host,
        SessionSort::Manual,
        &[],
        &["0".into(), "1".into()],
    );
    let mut lines = vec![];
    for (i, group) in view.list.sections.iter().enumerate() {
        let h = &rows[group.rows[0] as usize].host;
        let line = view
            .remotes
            .iter()
            .find(|r| r.section == Some(i as u32))
            .unwrap();
        let mut labels = vec![h.clone()];
        if collapsed && h == "1" {
            labels.push("closed".into());
        } else {
            for index in &group.rows {
                labels.push(
                    match rows[*index as usize].destination {
                        Undecided => "choose",
                        Shell => "shell",
                        Remote { .. } => "attached",
                    }
                    .into(),
                );
            }
            labels.push(if line.state == Known {
                line.others.len().to_string()
            } else {
                "...".into()
            });
        }
        lines.push(labels.join(" "));
    }
    lines.join(" | ")
}
#[test]
fn two_hosts_and_two_choices() {
    let mut rows = vec![];
    let mut frames = vec![];
    for h in 0..2 {
        rows.push(item(h, 0));
        frames.push(screen(&rows, false));
        rows[h].catalog = Some(catalog(Known, [6, 2][h]));
        frames.push(screen(&rows, false));
    }
    for h in 0..2 {
        assert_eq!(
            landing(&rows, h as u32, Some("0"), None),
            Landing::Undecided { index: h as u32 }
        );
        rows[h].destination = remote(0);
        frames.push(screen(&rows, false));
    }
    frames.push(screen(&rows, true));
    let mut shells = rows.clone();
    for s in &mut shells {
        s.destination = Shell;
    }
    shells.extend(rows);
    frames.push(screen(&shells, false));
    shells.remove(0);
    frames.push(screen(&shells, false));
    frames.push(screen(&shells, true));
    frames.push(screen(&shells, false));
    shells.remove(0);
    frames.push(screen(&shells, false));
    assert_eq!(
        frames.join("\n"),
        "0 choose ...
0 choose 6
0 choose 6 | 1 choose ...
0 choose 6 | 1 choose 2
0 attached 5 | 1 choose 2
0 attached 5 | 1 attached 1
0 attached 5 | 1 closed
0 shell attached 5 | 1 shell attached 1
0 attached 5 | 1 shell attached 1
0 attached 5 | 1 closed
0 attached 5 | 1 shell attached 1
0 attached 5 | 1 attached 1"
    );
}

// Equal prefixes with the same remaining length have exactly the same continuations.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Row {
    host: usize,
    phase: u8,
    choice: u8,
}
fn explore(
    kinds: &[usize],
    rows: Vec<Row>,
    order: Vec<String>,
    left: u8,
    seen: &mut HashSet<(Vec<Row>, Vec<String>, u8)>,
) {
    if left == 0 || !seen.insert((rows.clone(), order.clone(), left)) {
        return;
    }
    let mut step = |next: Vec<Row>, user: bool, answer: bool| {
        if !user {
            assert_eq!(rows.len(), next.len());
        }
        if !answer && next.len() == rows.len() {
            for (a, b) in rows.iter().zip(&next) {
                assert_eq!(a.choice, b.choice);
            }
        }
        let items: Vec<_> = next
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let mut x = item(r.host, kinds[r.host]);
                x.row.started_at = i as i64;
                x.destination = match r.choice {
                    0 => Undecided,
                    1 => Shell,
                    n => remote(n as usize - 2),
                };
                if let Some(c) = &mut x.catalog {
                    *c = match r.phase {
                        0 => catalog(Connecting, 0),
                        1 => catalog(Checking, 0),
                        2..=4 => catalog(Known, (r.phase - 2) as usize),
                        5 => catalog(NotInstalled, 0),
                        6 => catalog(Unreadable, 0),
                        _ => catalog(Offline, 0),
                    };
                }
                x
            })
            .collect();
        let mut expected = order.clone();
        expected.retain(|h| items.iter().any(|x| x.host == *h));
        for x in &items {
            if !expected.contains(&x.host) {
                expected.push(x.host.clone());
            }
        }
        let view = session_list(
            &items,
            SessionGrouping::Host,
            SessionSort::Manual,
            &[],
            &expected,
        );
        assert_eq!(view.list.sections.len(), expected.len());
        for (i, h) in expected.iter().enumerate() {
            let members: Vec<_> = items
                .iter()
                .enumerate()
                .filter(|(_, x)| x.host == *h)
                .map(|(j, _)| j as u32)
                .collect();
            assert_eq!(view.list.sections[i].rows, members);
            assert_eq!(
                view.remotes
                    .iter()
                    .filter(|r| r.section == Some(i as u32))
                    .count(),
                usize::from(items[members[0] as usize].catalog.is_some())
            );
        }
        explore(kinds, next, expected, left - 1, seen);
    };
    step(rows.clone(), false, false);
    for (host, kind) in kinds.iter().enumerate() {
        let mut next = rows.clone();
        if !rows.iter().any(|r| r.host == host && r.choice == 0) {
            next.push(Row {
                host,
                phase: 0,
                choice: u8::from(*kind != 0),
            });
        }
        step(next, true, false);
    }
    for (i, r) in rows.iter().enumerate() {
        let mut next = rows.clone();
        next.remove(i);
        step(next, true, false);
        for phase in 0..=7 {
            if match phase {
                0 => r.phase == 7,
                1 => r.phase == 0,
                7 => r.phase != 7,
                _ => kinds[r.host] == 0 && (1..7).contains(&r.phase),
            } {
                let mut next = rows.clone();
                next[i].phase = phase;
                step(next, false, false);
            }
        }
        if r.choice == 0 && (1..7).contains(&r.phase) {
            for choice in 1..=if (2..=4).contains(&r.phase) {
                r.phase + 2
            } else {
                1
            } {
                let mut next = rows.clone();
                if rows
                    .iter()
                    .any(|s| s.host == r.host && s.choice == choice && choice > 1)
                {
                    next.remove(i);
                } else {
                    next[i].choice = choice;
                }
                step(next, true, true);
            }
        }
    }
}
#[test]
fn six_events() {
    for hosts in 1..=3 {
        for config in 0..3usize.pow(hosts) {
            let kinds: Vec<_> = (0..hosts).map(|n| config / 3usize.pow(n) % 3).collect();
            explore(&kinds, vec![], vec![], 6, &mut HashSet::new());
        }
    }
}

#[test]
fn ownership_survives_disconnect_and_changes_of_grouping() {
    let mut rows = vec![item(0, 0), item(0, 0), item(1, 1), item(0, 0)];
    rows[0].destination = remote(0);
    rows[0].catalog = Some(catalog(Offline, 0));
    rows[1].catalog = Some(catalog(Known, 2));
    rows[3].catalog = Some(RemoteCatalog {
        read_at: 2,
        ..catalog(Unreadable, 0)
    });
    assert_eq!(
        landing(&rows, 1, Some("0"), Some(3)),
        Landing::Row { index: 0 }
    );
    assert_eq!(
        landing(&rows, 1, Some("1"), Some(3)),
        Landing::Undecided { index: 3 }
    );
    for g in [
        SessionGrouping::Host,
        SessionGrouping::Project,
        SessionGrouping::Connection,
        SessionGrouping::None,
    ] {
        for sort in [
            SessionSort::Manual,
            SessionSort::Created,
            SessionSort::Updated,
        ] {
            let view = session_list(&rows, g, sort, &[], &["1".into(), "0".into()]);
            let line = &view.remotes[0];
            assert_eq!(line.others, [1]);
            assert_eq!(line.source, Some(1));
            assert_eq!(
                line.section,
                match g {
                    SessionGrouping::Host => Some(1),
                    SessionGrouping::Connection => Some(0),
                    _ => None,
                }
            );
        }
    }
    rows[0].epoch += 1;
    assert_eq!(
        landing(&rows, 1, Some("0"), None),
        Landing::Undecided { index: 1 }
    );
    rows[1].destination = Shell;
    rows[3].changed = true;
    assert_eq!(landing(&rows, 1, Some("0"), None), Landing::New);
}

#[test]
fn an_idle_shell_offers_a_source_without_hiding_a_verified_list() {
    let mut shell = item(0, 1);
    shell.catalog = Some(catalog(Idle, 0));
    let line = |rows: &[ListedSession]| {
        let layout = session_list(rows, SessionGrouping::Host, SessionSort::Manual, &[], &[]);
        layout.remotes.into_iter().next().unwrap()
    };
    let empty = line(std::slice::from_ref(&shell));
    assert_eq!((empty.state, empty.source), (Idle, Some(0)));
    let mut live = item(0, 0);
    live.catalog = Some(catalog(Known, 2));
    live.destination = remote(0);
    let listed = line(&[live, shell]);
    assert_eq!((listed.state, listed.source), (Known, Some(0)));
    assert_eq!(listed.others, [1]);
}
