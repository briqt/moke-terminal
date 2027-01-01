// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::list::{Member, Sections};
use moke_domain::split::{Action, Rect, Size, Zone};

fn frame(width: i32) -> Frame {
    Frame::new(
        Rect {
            right: width,
            bottom: 602,
            ..Rect::default()
        },
        1.0,
        Size {
            width: 8,
            height: 16,
        },
        Size::default(),
    )
    .unwrap()
}

fn place(view: u64, target: u64, zone: Zone, tab: bool) -> Change {
    Change::Edit(Edit::Place {
        view,
        tab,
        action: Action { target, zone },
        frame: frame(1200),
    })
}

#[test]
fn a_split_follows_the_first_host_but_the_next_tab_uses_the_sidebar() {
    let a = Layout::single(11).split(11, Side::Right, 12);
    let b = Layout::single(20);
    let c = Layout::single(31)
        .split(31, Side::Bottom, 32)
        .zoom(Some(32));
    let mut w = Workspace::restored(vec![a, b, c]).unwrap();
    let mut groups = Sections::default();
    let rows = [(32, "c"), (20, "a"), (12, "b"), (11, "a"), (31, "c")].map(|(view, host)| Member {
        view,
        host: host.into(),
        name: host.into(),
        ..Default::default()
    });
    let (_, event) = groups.arrange_tabs(&w, &rows, 11, false).unwrap();
    assert_eq!(
        event.unwrap(),
        json!([
            {"host":"a","name":"a","views":[11,12,20]},
            {"host":"c","name":"c","views":[31,32]}
        ])
    );
    assert!(
        groups
            .arrange_tabs(&w, &rows, 12, false)
            .unwrap()
            .1
            .is_none()
    );
    assert!(groups.arrange_tabs(&w, &rows[1..], 12, false).is_err());
    let result = w
        .apply(
            0,
            Some(11),
            Change::Close {
                view: 11,
                keep: true,
            },
            &[],
        )
        .unwrap();
    assert!(!result.tab_closed);
    assert_eq!(result.current, Some(12));
    assert_eq!(result.recipients, [12]);
    let sidebar = [(20, "a"), (31, "c"), (12, "b")].map(|(view, host)| Place {
        view,
        host,
        folded: false,
    });
    let result = w.apply(1, Some(20), Change::Remove(20), &sidebar).unwrap();
    assert!(result.tab_closed && !result.last_closed());
    assert_eq!(result.current, Some(32));
    let result = w.apply(2, Some(32), Change::Reopen(11), &[]).unwrap();
    assert_eq!(result.tabs[0].panes(), [11, 12]);
    assert_eq!(result.current, Some(11));
}

#[test]
fn close_undo_never_overwrites_an_edit_or_resurrects_a_removed_sibling() {
    let tree = Layout::single(1)
        .split(1, Side::Right, 2)
        .split(1, Side::Bottom, 3);
    let mut w = Workspace::restored(vec![tree.clone()]).unwrap();
    w.apply(
        0,
        Some(2),
        Change::Close {
            view: 1,
            keep: true,
        },
        &[],
    )
    .unwrap();
    assert_eq!(w.hidden().collect::<Vec<_>>(), [1]);
    assert_eq!(
        w.apply(
            1,
            Some(2),
            Change::Open {
                view: 1,
                after: None
            },
            &[]
        )
        .unwrap_err(),
        Error::Duplicate
    );
    w.apply(1, Some(2), Change::Reopen(1), &[]).unwrap();
    assert_eq!(w.tabs(), [tree]);
    w.apply(
        2,
        Some(1),
        Change::Close {
            view: 1,
            keep: true,
        },
        &[],
    )
    .unwrap();
    w.apply(3, Some(3), Change::Remove(2), &[]).unwrap();
    w.apply(4, Some(3), Change::Reopen(1), &[]).unwrap();
    assert_eq!(w.tabs(), [Layout::single(3), Layout::single(1)]);
    w.apply(
        5,
        Some(3),
        Change::Close {
            view: 1,
            keep: true,
        },
        &[],
    )
    .unwrap();
    let expired = w.apply(6, Some(3), Change::Remove(1), &[]).unwrap();
    assert_eq!(expired.revision, 6);
    assert!(w.event_since(Some(6)).is_none());
    assert_eq!(
        w.apply(6, Some(3), Change::Reopen(1), &[]).unwrap_err(),
        Error::Expired
    );
    assert_eq!(
        w.apply(
            6,
            Some(3),
            Change::Close {
                view: 3,
                keep: true
            },
            &[]
        )
        .unwrap_err(),
        Error::Last
    );
    let last = w.apply(6, Some(3), Change::Remove(3), &[]).unwrap();
    assert!(last.last_closed() && last.current.is_none() && last.tabs.is_empty());
}

#[test]
fn only_the_most_recent_edit_can_be_undone_and_rejection_is_atomic() {
    let mut w = Workspace::default();
    w.apply(
        0,
        None,
        Change::Open {
            view: 1,
            after: None,
        },
        &[],
    )
    .unwrap();
    let split = |width| Change::Split {
        view: 2,
        target: 1,
        side: Side::Bottom,
        frame: frame(width),
    };
    assert_eq!(
        w.apply(1, Some(1), split(20), &[]).unwrap_err(),
        Error::NoSpace
    );
    w.apply(1, Some(1), split(900), &[]).unwrap();
    w.apply(
        2,
        Some(2),
        Change::Open {
            view: 3,
            after: Some(1),
        },
        &[],
    )
    .unwrap();
    w.apply(3, Some(3), place(1, 3, Zone::Center, false), &[])
        .unwrap();
    assert_eq!(w.tabs()[0].panes(), [3, 2]);
    w.apply(4, Some(1), place(3, 1, Zone::Edge(Side::Left), true), &[])
        .unwrap();
    assert_eq!(w.tabs().len(), 1);
    let event = w.event_since(None).unwrap();
    assert_eq!(event["undo"]["kind"], "merge");
    let undo = Change::Edit(Edit::Undo);
    assert_eq!(
        w.apply(4, Some(1), undo, &[]).unwrap_err(),
        Error::Stale { revision: 5 }
    );
    assert_eq!(
        w.apply(
            5,
            Some(1),
            Change::Edit(Edit::Detach { view: 3, at: 2 }),
            &[]
        )
        .unwrap_err(),
        Error::Invalid
    );
    assert_eq!(w.event_since(None).unwrap(), event);
    let result = w.apply(5, Some(3), undo, &[]).unwrap();
    assert_eq!(result.current, Some(1));
    assert_eq!(result.tabs[0].panes(), [3, 2]);
    assert_eq!(result.tabs[1].panes(), [1]);
    assert_eq!(w.apply(6, Some(1), undo, &[]).unwrap_err(), Error::Expired);
}

#[test]
fn an_exit_during_zoom_does_not_require_focus_acknowledgement() {
    let mut w = Workspace::restored(vec![
        Layout::single(1).split(1, Side::Right, 2),
        Layout::single(3),
    ])
    .unwrap();
    w.apply(
        0,
        Some(1),
        Change::Edit(Edit::Zoom {
            view: 2,
            enabled: true,
        }),
        &[],
    )
    .unwrap();
    assert_eq!(
        w.apply(
            1,
            Some(1),
            Change::Close {
                view: 3,
                keep: false
            },
            &[]
        )
        .unwrap_err(),
        Error::Invalid
    );
    let removed = w.apply(1, Some(1), Change::Remove(3), &[]).unwrap();
    assert!(removed.tab_closed);
    assert_eq!(removed.current, Some(2));
    assert_eq!(removed.tabs.len(), 1);
}

#[test]
fn an_exit_without_complete_sections_prefers_the_next_visible_tab() {
    for complete in [false, true] {
        let mut w = Workspace::restored(vec![
            Layout::single(1),
            Layout::single(2).split(2, Side::Right, 3).zoom(Some(3)),
            Layout::single(4),
        ])
        .unwrap();
        let places = [Place {
            view: 1,
            host: "local",
            folded: false,
        }];
        let sidebar = if complete { &places[..] } else { &[] };
        assert_eq!(
            w.apply(
                0,
                Some(1),
                Change::Close {
                    view: 1,
                    keep: false
                },
                sidebar
            )
            .unwrap_err(),
            Error::Missing
        );
        let removed = w.apply(0, Some(1), Change::Remove(1), sidebar).unwrap();
        assert_eq!(removed.current, Some(3));
        assert!(removed.tab_closed && !removed.last_closed());
        assert_eq!(
            w.apply(1, Some(4), Change::Remove(4), &[]).unwrap().current,
            Some(3)
        );
    }
}

#[test]
fn batch_eviction_can_remove_the_selected_and_hidden_views_first() {
    let mut w = Workspace::restored((1..=4).map(Layout::single).collect()).unwrap();
    w.apply(
        0,
        Some(1),
        Change::Close {
            view: 2,
            keep: true,
        },
        &[],
    )
    .unwrap();
    let sidebar = (1..=4)
        .map(|view| Place {
            view,
            host: "",
            folded: false,
        })
        .collect::<Vec<_>>();
    w.apply(1, Some(1), Change::Remove(1), &sidebar).unwrap();
    assert_eq!(
        w.apply(2, Some(1), Change::Remove(2), &[]).unwrap().current,
        Some(3)
    );
    assert_eq!(
        w.apply(2, Some(1), Change::Remove(3), &[]).unwrap().current,
        Some(4)
    );
    let last = w.apply(3, Some(1), Change::Remove(4), &[]).unwrap();
    assert!(last.last_closed() && last.current.is_none());
    assert_eq!(w.hidden().count(), 0);
}

#[test]
fn undo_rejection_preserves_the_pending_edit() {
    let mut w = Workspace::restored(vec![Layout::single(1).split(1, Side::Right, 2)]).unwrap();
    w.apply(
        0,
        Some(1),
        Change::Edit(Edit::Zoom {
            view: 2,
            enabled: true,
        }),
        &[],
    )
    .unwrap();
    // Exercise the snapshot's membership check independently of invalidation.
    w.tabs.push(Layout::single(3));
    let before = w.event_since(None);
    assert_eq!(
        w.apply(1, Some(2), Change::Edit(Edit::Undo), &[])
            .unwrap_err(),
        Error::Expired
    );
    assert_eq!(w.event_since(None), before);
}

#[test]
fn out_of_order_reopening_preserves_the_next_tab_anchor() {
    let mut w = Workspace::restored(vec![
        Layout::single(1)
            .split(1, Side::Right, 2)
            .split(2, Side::Right, 3),
        Layout::single(4),
    ])
    .unwrap();
    for view in [3, 2] {
        w.apply(
            w.revision(),
            Some(1),
            Change::Close { view, keep: true },
            &[],
        )
        .unwrap();
    }
    for view in [3, 2] {
        w.apply(w.revision(), Some(1), Change::Reopen(view), &[])
            .unwrap();
    }
    assert_eq!(
        w.tabs().iter().map(Layout::panes).collect::<Vec<_>>(),
        [vec![1, 2], vec![3], vec![4]]
    );
}

#[test]
fn opening_after_an_exited_anchor_appends_but_a_split_needs_its_target() {
    let mut w = Workspace::restored(vec![Layout::single(10)]).unwrap();
    assert_eq!(
        w.apply(
            0,
            Some(10),
            Change::Split {
                view: 20,
                target: 11,
                side: Side::Left,
                frame: frame(850)
            },
            &[]
        )
        .unwrap_err(),
        Error::Missing
    );
    let result = w
        .apply(
            0,
            Some(11),
            Change::Open {
                view: 20,
                after: Some(11),
            },
            &[],
        )
        .unwrap();
    assert_eq!(result.tabs, [Layout::single(10), Layout::single(20)]);
}

#[test]
fn remote_actions_keep_the_first_appearance_order_without_a_tab_of_their_own() {
    use crate::catalog::sessions::projection::Projection;
    use moke_domain::{
        Destination, RemoteConnection, TmuxIntent, TmuxScope, tmux_machine::TmuxPhase,
    };
    let remote = |view, host: &str| Member {
        view,
        host: host.into(),
        name: host.into(),
        projection: Some(Projection {
            connection: RemoteConnection {
                host: host.into(),
                scope: TmuxScope {
                    target_stamp: host.into(),
                    connection_id: host.into(),
                    network_epoch: 1,
                },
                telnet: false,
                alive: true,
                ready: true,
                read_at: 0,
                phase: TmuxPhase::Idle,
                target_changed: false,
                ended: false,
                attached: None,
                intent: TmuxIntent::None,
                verified: false,
                previously_attached: false,
                server: None,
                rows: None,
            },
            destination: Destination::Shell,
            generation: 1,
            name: String::new(),
            pane: None,
            busy: false,
            shell: true,
            unsupported: false,
            ended: false,
            rows: vec![],
            can_create: false,
            can_manage: false,
            own_token: None,
            remembered: None,
        }),
        ..Default::default()
    };
    let rows = [
        remote(3, "a"),
        remote(2, "z"),
        Member {
            view: 1,
            ..Default::default()
        },
    ];
    let mut sections = Sections::default();
    for (v, next) in [(2, 3), (3, 2)] {
        let ws = Workspace::restored(vec![Layout::single(1).split(1, Side::Right, v).split(
            v,
            Side::Bottom,
            next,
        )])
        .unwrap();
        sections.arrange_tabs(&ws, &rows, 1, false).unwrap();
        let lines = sections.last();
        assert_eq!(lines[0]["views"], json!([1, v, next]));
        assert_eq!(lines[1]["host"], "z");
        assert_eq!(lines[2]["host"], "a");
        assert_eq!(lines[1]["views"], json!([]));
        assert_eq!(lines[1]["remote"]["view"], 2);
    }
}

#[test]
fn an_undo_slot_is_not_a_live_sibling_but_a_zoomed_out_pane_is() {
    let tab = Layout::single(7).split(7, Side::Right, 9).zoom(Some(7));
    let mut w = Workspace::restored(vec![tab]).unwrap();
    assert!(w.has_other(7));
    w.apply(
        0,
        Some(7),
        Change::Close {
            view: 9,
            keep: true,
        },
        &[],
    )
    .unwrap();
    assert!(!w.has_other(7));
    w.apply(
        1,
        Some(7),
        Change::Open {
            view: 11,
            after: Some(7),
        },
        &[],
    )
    .unwrap();
    assert!(w.has_other(7));
}
