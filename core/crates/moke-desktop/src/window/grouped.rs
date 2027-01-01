// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::layout::{Layout, Side, Workspace};

fn shell(title: &str) -> Pane {
    Pane {
        open: Open::Shell("local".into()),
        title: title.into(),
        dir: "work".into(),
    }
}

fn remote(id: &str) -> Pane {
    let h = Remote::decode(
        &json!({"source":"saved","id":id}),
        &json!({"route":"a".repeat(64),"mode":"shell"}),
    )
    .unwrap();
    Pane {
        open: Open::Host(h),
        title: id.into(),
        dir: String::new(),
    }
}

fn saved(zoom: bool) -> Window {
    let t = Layout::single(92)
        .split(92, Side::Right, 26)
        .zoom(zoom.then_some(26));
    let w = Workspace::restored(vec![
        Layout::single(18),
        t,
        Layout::single(65),
        Layout::single(81),
    ])
    .unwrap();
    let rows = [
        (18, shell("work")),
        (92, remote("first")),
        (26, remote("second")),
        (65, remote("other")),
        (
            81,
            Pane {
                open: Open::Shell("manual:special".into()),
                ..shell("manual")
            },
        ),
    ];
    Window::capture(Some(&w), Some(26), |id| {
        rows.iter()
            .find(|r| r.0 == id)
            .map(|(_, p)| Source::Saved(p))
            .unwrap()
    })
    .unwrap()
    .unwrap()
}

#[test]
fn old_readers_rewrite_only_flat_rows_and_leave_every_destination() {
    let window = saved(true);
    let bytes = window.encode().unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["active"], 2);
    assert_eq!(doc["splits"]["tabs"][1]["zoom"], 2);
    assert_eq!(doc["tabs"].as_array().unwrap().len(), 5);
    assert_eq!(Window::decode(&bytes).unwrap().encode().unwrap(), bytes);
    // The original v1 reader looks only at ordinary rows.
    let old = Window::read_rows(&doc).unwrap();
    assert!(old.tabs == window.tabs);
    assert_eq!(old.active, window.active);
    let old_bytes = old.encode().unwrap();
    let mut flat = doc.clone();
    flat.as_object_mut().unwrap().remove("splits");
    assert_eq!(old_bytes, serde_json::to_vec(&flat).unwrap());
    let back = Window::decode(&old_bytes).unwrap();
    assert!(back.tabs == window.tabs);
    let plan = back.plan(None).unwrap();
    assert_eq!(plan.current, Some(3));
    assert_eq!(plan.workspace.tabs().len(), 5);
    assert!(plan.workspace.tabs().iter().all(|t| t.zoomed().is_none()));
    assert_eq!(plan.rows[1].1.action, Action::OnSelect);
}

#[test]
fn malformed_grouping_falls_back_to_independent_rows() {
    let mut doc: Value = serde_json::from_slice(&saved(false).encode().unwrap()).unwrap();
    let original = doc.clone();
    let read = |v: &Value| Window::decode(&serde_json::to_vec(v).unwrap());
    let mut duplicate = doc["splits"].clone();
    duplicate["tabs"][1]["root"]["split"]["parts"][0]["node"]["pane"] = 0.into();
    let mut wrong_zoom = doc["splits"].clone();
    wrong_zoom["tabs"][1]["zoom"] = 1.into();
    for invalid in [Value::Null, json!(1), json!({"v":1}), duplicate, wrong_zoom] {
        doc["splits"] = invalid;
        let result = read(&doc).unwrap();
        assert_eq!(result.active, 2);
        assert!(result.tabs == saved(false).tabs);
        assert!(result.splits.is_none());
    }
    doc["splits"] = json!({"v":1});
    doc["tabs"][1]["root"]["pane"]["open"]["remote"]["route"] = Value::Null;
    assert_eq!(read(&doc).err(), Some(Invalid::Corrupt));
    let mut extra = original.clone();
    extra["splits"]["tabs"][1]["command"] = "ignored".into();
    assert_eq!(
        read(&extra).unwrap().encode().unwrap(),
        serde_json::to_vec(&original).unwrap()
    );
}

#[test]
fn the_whole_plan_precedes_launch_and_only_visible_remote_hosts_start() {
    for zoom in [false, true] {
        let plan = saved(zoom).plan(None).unwrap();
        let reply = plan.reply();
        assert_eq!(reply["active"], 2);
        assert_eq!(
            reply["tabs"][1]["host"],
            json!({"id":"first","name":"","source":"saved"})
        );
        assert_eq!(reply["tabs"][4]["manual"], true);
        assert_eq!(reply["tabs"][4]["start"], false);
        let start: Vec<_> = plan
            .rows
            .iter()
            .filter(|(_, row)| row.action == Action::Start)
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(start, if zoom { vec![1, 3] } else { vec![1, 2, 3] });
        assert_eq!(plan.workspace.tabs()[1].panes(), [2, 3]);
        let get = |view: u64| &plan.rows[view as usize - 1].1.pane;
        let snapshot = |omit| {
            Window::capture(Some(&plan.workspace), plan.current, |view| match view {
                1 => Source::Session {
                    previous: Some(get(view)),
                    link: None,
                    shell: None,
                    title: "work",
                    directory: None,
                },
                2 => Source::Opening {
                    previous: get(view),
                    title: "first",
                },
                4 if omit => Source::Unwitnessed,
                _ => Source::Saved(get(view)),
            })
            .unwrap()
        };
        assert_eq!(snapshot(true).unwrap().tabs.len(), 4);
        assert!(snapshot(false).unwrap() == saved(zoom));
    }
}

#[test]
fn prune_only_unwitnessed_rows_and_reject_excess_capacity() {
    let w = Workspace::restored(vec![Layout::single(1).split(1, Side::Right, 2)]).unwrap();
    let item = shell("one");
    let skipped = Window::capture(Some(&w), Some(1), |view| {
        if view == 1 {
            Source::Unwitnessed
        } else {
            Source::Saved(&item)
        }
    })
    .unwrap()
    .unwrap();
    assert_eq!(skipped.tabs.len(), 1);
    assert!(skipped.splits.is_none());
    let many = Workspace::restored((1..=257).map(Layout::single).collect()).unwrap();
    assert_eq!(
        Window::capture(Some(&many), Some(1), |_| Source::Saved(&item)).err(),
        Some(Invalid::Unsupported)
    );
    let mut large = saved(false);
    large.tabs[0].dir = "x".repeat(MAX_BYTES);
    assert_eq!(large.encode().unwrap_err(), Invalid::Unsupported);
}

#[test]
fn arbitrary_lifetimes_and_moves_round_trip_all_surviving_destinations() {
    use crate::layout::{Action as DropAction, Change, Edit, Frame, Rect, Size, Zone};
    use crate::session::list::Place;
    use std::collections::{BTreeMap, BTreeSet};

    let mut seed = 0xb4e1_95fc_270d_0ab9_u64;
    let mut pick = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed as usize) % n.max(1)
    };
    let frame = Frame::new(
        Rect {
            right: 1600,
            bottom: 900,
            ..Rect::default()
        },
        1.0,
        Size {
            width: 7,
            height: 14,
        },
        Size::default(),
    )
    .unwrap();
    let mut w = Workspace::default();
    let mut current = None;
    let mut live = BTreeMap::new();
    let mut held = BTreeSet::new();
    let mut next = 0;
    let mut restored = 0;
    let mut successful = BTreeSet::new();
    let mut cases = [0; 3];
    for step in 0..3000 {
        let views: Vec<_> = live.keys().copied().filter(|v| !held.contains(v)).collect();
        let view = views.get(pick(views.len())).copied().unwrap_or(0);
        let target = views.get(pick(views.len())).copied().unwrap_or(0);
        let side = [Side::Left, Side::Right, Side::Top, Side::Bottom][pick(4)];
        let hidden = held.iter().nth(pick(held.len())).copied();
        let operation = match pick(17) {
            _ if views.is_empty() => Change::Open {
                view: next + 1,
                after: None,
            },
            0..=1 if live.len() < 22 => Change::Open {
                view: next + 1,
                after: current,
            },
            2..=3 if live.len() < 22 => Change::Split {
                view: next + 1,
                target,
                side,
                frame,
            },
            4 => Change::Close { view, keep: true },
            5 => Change::Close { view, keep: false },
            6 if hidden.is_some() => Change::Reopen(hidden.unwrap()),
            7 if hidden.is_some() => Change::Remove(hidden.unwrap()),
            8..=10 => Change::Edit(Edit::Place {
                view,
                tab: pick(4) == 0,
                action: DropAction {
                    target,
                    zone: if pick(3) == 0 {
                        Zone::Center
                    } else {
                        Zone::Edge(side)
                    },
                },
                frame,
            }),
            11 => Change::Edit(Edit::Detach {
                view,
                at: pick(w.tabs().len() + 1),
            }),
            12 => Change::Edit(Edit::Zoom {
                view,
                enabled: w.tab(view).unwrap().zoomed() != Some(view),
            }),
            13 => Change::Edit(Edit::Undo),
            14 => Change::Edit(Edit::Adjust { view, side, frame }),
            15 => Change::Edit(Edit::Equalize(view)),
            _ => Change::Remove(view),
        };
        let sidebar: Vec<_> = w
            .tabs()
            .iter()
            .flat_map(Layout::panes)
            .map(|view| Place {
                view,
                host: if view % 2 == 0 { "a" } else { "b" },
                folded: view % 3 == 0,
            })
            .collect();
        let before = w.revision();
        let prior = w.event_since(None).unwrap();
        let mut supplied = current;
        let mut shown = &sidebar[..];
        if matches!(operation, Change::Remove(_)) {
            if pick(3) == 0 {
                supplied = Some(next + 50);
                cases[0] += 1;
            }
            if pick(3) == 0 {
                shown = &sidebar[..pick(sidebar.len())];
                cases[1] += 1;
            }
        }
        match w.apply(before, supplied, operation, shown) {
            Ok(result) => {
                current = result.current;
                let expiry = matches!(operation, Change::Remove(id) if held.contains(&id));
                successful.insert(match operation {
                    Change::Open { .. } => "open",
                    Change::Split { .. } => "split",
                    Change::Close { .. } => "close",
                    Change::Remove(_) if expiry => "expire",
                    Change::Remove(_) => "exit",
                    Change::Reopen(_) => "reopen",
                    Change::Edit(Edit::Undo) => "undo",
                    Change::Edit(Edit::Place { .. }) => "move",
                    Change::Edit(_) => "edit",
                });
                assert_eq!(result.revision, before + u64::from(!expiry));
                match operation {
                    Change::Open { view, .. } | Change::Split { view, .. } => {
                        next = view;
                        assert!(
                            live.insert(view, shell(&format!("session-{view}")))
                                .is_none()
                        );
                    }
                    Change::Close { view, keep: true } => assert!(held.insert(view)),
                    Change::Remove(view) | Change::Close { view, keep: false } => {
                        held.remove(&view);
                        assert!(live.remove(&view).is_some());
                    }
                    Change::Reopen(view) => assert!(held.remove(&view)),
                    Change::Edit(_) => {}
                }
            }
            Err(reason) => {
                assert!(
                    matches!(
                        operation,
                        Change::Edit(_) | Change::Split { .. } | Change::Close { keep: true, .. }
                    ),
                    "{operation:?}: {reason:?}"
                );
                assert_eq!(w.event_since(None).unwrap(), prior);
            }
        }
        let members = w.tabs().iter().flat_map(Layout::panes).collect::<Vec<_>>();
        assert!(w.tabs().iter().all(|t| !t.panes().is_empty()));
        assert_eq!(w.hidden().collect::<BTreeSet<_>>(), held);
        assert_eq!(members.len() + held.len(), live.len());
        assert_eq!(
            members.iter().copied().collect::<BTreeSet<_>>(),
            live.keys().copied().filter(|v| !held.contains(v)).collect()
        );
        assert_eq!(current.is_none(), members.is_empty());
        if let Some(id) = current {
            assert!(w.tab(id).unwrap().zoomed().is_none_or(|zoom| zoom == id));
        }
        let omit = if !members.is_empty() && pick(4) == 0 {
            cases[2] += 1;
            Some(members[pick(members.len())])
        } else {
            None
        };
        let snapshot = Window::capture(
            Some(&w),
            supplied.filter(|_| pick(4) == 0).or(current),
            |id| {
                if Some(id) == omit {
                    Source::Unwitnessed
                } else {
                    Source::Saved(&live[&id])
                }
            },
        )
        .unwrap()
        .unwrap();
        let expected = members
            .iter()
            .filter(|&&id| Some(id) != omit)
            .map(|id| &live[id]);
        assert!(snapshot.tabs.iter().eq(expected));
        let bytes = snapshot.encode().unwrap();
        let decoded = Window::decode(&bytes).unwrap();
        assert!(decoded == snapshot, "step {step} {operation:?}");
        let plan = decoded.plan(None).unwrap();
        let again = Window::capture(Some(&plan.workspace), plan.current, |id| {
            Source::Saved(&plan.rows[id as usize - 1].1.pane)
        })
        .unwrap()
        .unwrap();
        assert_eq!(again.encode().unwrap(), bytes);
        // A restart creates a fresh host with fresh IDs and no old deadlines.
        if pick(47) == 0 {
            restored += 1;
            current = plan.current;
            w = plan.workspace;
            live = plan
                .rows
                .into_iter()
                .map(|(id, row)| (id, row.pane))
                .collect();
            held.clear();
        }
    }
    assert!(restored > 0);
    assert_eq!(successful.len(), 9, "{successful:?}");
    assert!(cases.into_iter().all(|n| n > 0));
}

#[test]
fn pruning_an_unresolved_default_never_starts_a_hidden_remote() {
    let tree = Layout::single(9)
        .split(9, Side::Right, 8)
        .split(8, Side::Bottom, 7)
        .zoom(Some(8));
    let w = Workspace::restored(vec![tree]).unwrap();
    let hidden = remote("later");
    let selected = remote("front");
    let window = Window::capture(Some(&w), Some(8), |id| match id {
        7 => Source::Unwitnessed,
        8 => Source::Saved(&selected),
        _ => Source::Saved(&hidden),
    })
    .unwrap()
    .unwrap();
    let plan = Window::decode(&window.encode().unwrap())
        .unwrap()
        .plan(None)
        .unwrap();
    assert_eq!(plan.workspace.tabs()[0].zoomed(), Some(2));
    assert_eq!(plan.rows[0].1.action, Action::OnSelect);
    assert_eq!(plan.rows[1].1.action, Action::Start);
}

#[test]
fn unknown_group_versions_preserve_all_rows_but_not_unknown_windows() {
    let original = saved(false);
    let mut doc: Value = serde_json::from_slice(&original.encode().unwrap()).unwrap();
    for v in [0, 2, -1, i64::MIN, i64::MAX] {
        doc["splits"]["v"] = v.into();
        let result = Window::decode(doc.to_string().as_bytes()).unwrap();
        assert!(result.tabs == original.tabs && result.splits.is_none());
        let plan = result.plan(None).unwrap();
        assert_eq!(plan.workspace.tabs().len(), 5);
        assert_eq!(plan.current, Some(3));
        assert_eq!(plan.rows[1].1.action, Action::OnSelect);
        assert_eq!(plan.rows[2].1.action, Action::Start);
        assert_eq!(plan.rows[4].1.action, Action::Manual);
    }
    doc["v"] = 2.into();
    assert_eq!(
        Window::decode(doc.to_string().as_bytes()).err(),
        Some(Invalid::Unsupported)
    );
}

#[test]
fn an_unwitnessed_session_cannot_freeze_later_saves() {
    let w = Workspace::restored(vec![
        Layout::single(1),
        Layout::single(2).split(2, Side::Right, 3),
        Layout::single(4),
    ])
    .unwrap();
    let item = shell("later");
    let saved = Window::capture(Some(&w), Some(2), |id| {
        if id == 2 {
            Source::Session {
                previous: None,
                link: None,
                shell: None,
                title: "failed",
                directory: None,
            }
        } else {
            Source::Saved(&item)
        }
    })
    .unwrap()
    .unwrap();
    assert_eq!(saved.tabs.len(), 3);
    assert_eq!(saved.active, 1);
}

#[test]
fn saving_uses_a_visible_selection_even_when_focus_lags() {
    let w = Workspace::restored(vec![
        Layout::single(1),
        Layout::single(2).split(2, Side::Right, 3).zoom(Some(3)),
    ])
    .unwrap();
    let item = shell("live");
    for (current, expected) in [(None, 0), (Some(55), 0), (Some(2), 2), (Some(3), 2)] {
        let saved = Window::capture(Some(&w), current, |_| Source::Saved(&item))
            .unwrap()
            .unwrap();
        assert_eq!(saved.active, expected);
        assert_eq!(saved.tabs.len(), 3);
    }
}

#[test]
fn a_restore_barrier_prevents_an_empty_or_partial_overwrite() {
    let original = saved(false);
    let mut file = original.encode().unwrap();
    if let Some(early) = Window::capture(None, None, |_| unreachable!()).unwrap() {
        file = early.encode().unwrap();
    }
    assert_eq!(file, original.encode().unwrap());
    let plan = original.plan(None).unwrap();
    let stable = Window::capture(Some(&plan.workspace), Some(2), |id| {
        if id == 2 {
            Source::Unwitnessed
        } else {
            Source::Saved(&plan.rows[id as usize - 1].1.pane)
        }
    })
    .unwrap()
    .unwrap();
    assert_eq!(stable.tabs.len(), 4);
    assert_eq!(stable.tabs[stable.active].title, "second");
}
