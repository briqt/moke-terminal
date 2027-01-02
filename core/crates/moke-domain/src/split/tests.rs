// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::Side::*;
use super::*;
use serde_json::{Value, json};

fn bounds(right: i32, bottom: i32) -> Rect {
    Rect {
        right,
        bottom,
        ..Rect::default()
    }
}

fn metrics() -> Metrics {
    Metrics::new(
        1.0,
        Size {
            width: 8,
            height: 20,
        },
        Size::default(),
    )
    .unwrap()
}

fn widths(t: &Layout) -> Vec<u32> {
    t.view(bounds(902, 401), metrics())
        .panes()
        .iter()
        .map(|p| p.1.width())
        .collect()
}

fn row() -> Layout {
    Layout::single(1).split(1, Right, 2).split(2, Right, 3)
}

#[test]
fn closing_returns_space_to_the_donor_even_after_an_intervening_split() {
    let two = Layout::single(1).split(1, Right, 2);
    let three = two.split(1, Right, 3);
    assert_eq!(three.panes(), [1, 3, 2]);
    assert_eq!(widths(&three), [225, 225, 450]);
    assert_eq!(three.close(3).unwrap(), two);
    let four = three.split(3, Right, 4).equalize();
    assert_eq!(widths(&four.close(2).unwrap()), [450, 225, 225]);
    // Swapping occupants leaves the return path attached to the slots.
    let closed = four.swap(1, 3).close(2).unwrap();
    assert_eq!(closed.panes(), [3, 1, 4]);
    assert_eq!(widths(&closed), [450, 225, 225]);
    let missing = four.close(1).unwrap();
    assert_eq!(missing.close(2).unwrap().panes(), [3, 4]);
    assert_eq!(three.close(99).unwrap(), three);
    assert_eq!(Layout::single(1).close(1), None);
    assert_eq!(three.split(2, Left, 1), three);
    assert_eq!(three.swap(1, 9), three);
    assert_eq!(three.move_to(8, 2, Bottom), three);
}

#[test]
fn collapse_and_merge_flatten_parallel_groups_without_losing_their_ratios() {
    let base = Layout::single(1).split(1, Right, 2);
    let nested = base.split(2, Top, 4).split(2, Right, 3);
    let merged = nested.close(4).unwrap();
    assert_eq!(merged.root.depth(), 1);
    assert_eq!(merged, row());
    let part = Layout::single(2).split(2, Right, 3);
    assert_eq!(Layout::single(1).insert(1, Right, &part), row());
    assert_eq!(merged.insert(3, Left, &part), merged);
    let moved = merged.move_to(2, 3, Bottom);
    assert_eq!(moved.panes(), [1, 3, 2]);
    assert_eq!(moved.root.depth(), 2);
    assert_eq!(moved.swap(1, 2).swap(1, 2), moved);
    assert_eq!(
        moved.detach(2),
        Some((merged.close(2).unwrap(), Layout::single(2)))
    );
    assert!(Layout::single(1).detach(1).is_none());
}

#[test]
fn zoom_preserves_hidden_geometry_and_follows_focus() {
    let t = row();
    let rect = bounds(902, 401);
    let zoom = t.zoom(Some(2));
    assert_eq!(zoom.view(rect, metrics()).panes(), &[(2, rect)]);
    assert!(zoom.view(rect, metrics()).dividers().is_empty());
    assert_eq!(zoom.view(rect, metrics()).neighbor(2, Right), Some(3));
    assert_eq!(zoom.zoom(Some(1)).zoomed(), Some(1));
    assert_eq!(zoom.zoom(None), t);
    assert_eq!(zoom.zoom(Some(99)), zoom);
    assert_eq!(zoom.split(1, Top, 9).zoomed(), None);
    assert_eq!(Layout::single(1).zoom(Some(1)).zoomed(), None);
}

#[test]
fn dividers_only_adjust_their_pair_and_stop_at_the_minima() {
    let rect = bounds(902, 401);
    let t = row().equalize();
    let view = t.view(rect, metrics());
    assert_eq!(widths(&t), [300, 300, 300]);
    for x in 295..=304 {
        assert_eq!(
            view.divider_at(Point { x, y: 100 }),
            (296..304).contains(&x).then_some(0)
        );
    }
    assert_eq!(widths(&view.resize(0, i64::MAX)), [440, 160, 300]);
    assert_eq!(widths(&view.resize(0, i64::MIN)), [160, 440, 300]);
    let skew = view.resize(1, -27);
    assert_eq!(widths(&skew), [300, 273, 327]);
    assert_eq!(
        widths(&skew.view(rect, metrics()).equalize_pair(1)),
        [300; 3]
    );
    assert_eq!(
        widths(&row().view(rect, metrics()).equalize_pair(1)),
        [450, 225, 225]
    );
    assert_eq!(widths(&view.adjust(2, Right)), [300, 316, 284]);
    assert_eq!(widths(&view.adjust(1, Left)), [284, 316, 300]);
    assert_eq!(view.adjust(1, Top), t);
    assert_eq!(view.resize(99, 10), t);
}

#[test]
fn arrows_use_the_shared_edge_in_both_directions() {
    let rect = bounds(901, 601);
    let t = Layout::single(1)
        .split(1, Right, 2)
        .split(2, Bottom, 3)
        .split(1, Bottom, 4);
    let view = t.view(rect, metrics());
    assert_eq!(view.neighbor(1, Right), Some(2));
    assert_eq!(view.neighbor(3, Left), Some(4));
    assert_eq!(view.neighbor(4, Top), Some(1));
    assert_eq!(view.neighbor(3, Bottom), None);
    let taller = view.adjust(3, Top);
    assert_eq!(taller.view(rect, metrics()).rect(2).unwrap().height(), 280);
    assert_eq!(taller.view(rect, metrics()).rect(4).unwrap().height(), 300);
    let left = taller.close(4).unwrap();
    assert_eq!(left.view(rect, metrics()).neighbor(1, Right), Some(3));
}

#[test]
fn nested_minimums_and_tiny_windows_do_not_rewrite_proportions() {
    let t = Layout::single(1)
        .split(1, Right, 2)
        .split(1, Bottom, 3)
        .split(3, Left, 4);
    let exact = t.view(bounds(482, 201), metrics());
    assert_eq!(exact.rect(1).unwrap().width(), 321);
    assert_eq!(exact.rect(4).unwrap().width(), 160);
    assert_eq!(exact.rect(3).unwrap().height(), 100);
    let squeezed = t.view(bounds(3, 2), metrics());
    assert_eq!(squeezed.panes().len(), 4);
    assert_eq!(squeezed.resize(0, 10), t);
    for n in [0, 1, 2, 3, 100, 500, 920] {
        check_tiling(&t, bounds(n, n), metrics());
    }
    assert_eq!(t.view(bounds(482, 201), metrics()).panes(), exact.panes());
    let full = Rect {
        left: i32::MIN,
        right: i32::MAX,
        top: -5,
        bottom: 30,
    };
    check_tiling(
        &t,
        full,
        Metrics {
            divider: u32::MAX,
            ..metrics()
        },
    );
}

#[test]
fn scaled_distances_and_gesture_thresholds_are_in_pixels() {
    let m = Metrics::new(
        1.5,
        Size {
            width: 12,
            height: 30,
        },
        Size {
            width: 8,
            height: 39,
        },
    )
    .unwrap();
    assert_eq!(
        m.minimum,
        Size {
            width: 248,
            height: 189
        }
    );
    assert_eq!(
        (m.divider, m.edge, m.hysteresis, m.hit_width),
        (2, 72, 12, 12)
    );
    assert_eq!(
        m.step,
        Size {
            width: 24,
            height: 30
        }
    );
    assert!(Metrics::new(f64::NAN, Size::default(), Size::default()).is_none());
    let start = Point { x: 0, y: 0 };
    assert!(!metrics().drag_started(start, Point { x: 3, y: 4 }));
    assert!(metrics().drag_started(start, Point { x: 4, y: 4 }));
    let t = row();
    for (scale, width) in [(1.0, 902), (1.5, 1354), (2.0, 1804), (1.0, 902)] {
        let scaled = Metrics::new(scale, Size::default(), Size::default()).unwrap();
        assert_eq!(
            t.view(bounds(width, 501), scaled).rect(1).unwrap().width(),
            (450.0 * scale) as u32
        );
    }
}

#[test]
fn edges_insert_and_center_swaps_only_panes() {
    let rect = bounds(1201, 400);
    let t = Layout::single(1).split(1, Right, 2);
    let v = t.view(rect, metrics());
    let pane = Drag::Pane(2);
    let center = Point { x: 200, y: 175 };
    let DropResult::Change {
        action,
        highlight,
        layout,
        ..
    } = v.hit(pane, center, None)
    else {
        panic!()
    };
    assert_eq!(action.zone, Zone::Center);
    assert_eq!(highlight, v.rect(1).unwrap());
    assert_eq!(layout.panes(), [2, 1]);
    let tab = Layout::single(3).split(3, Right, 4);
    let drag = Drag::Tab(&tab);
    for (x, y, pane_zone, tab_edge) in [
        (149, 200, Zone::Edge(Left), Left),
        (150, 200, Zone::Center, Left),
        (450, 200, Zone::Edge(Right), Right),
        (250, 99, Zone::Edge(Top), Top),
        (250, 100, Zone::Center, Top),
        (250, 299, Zone::Center, Bottom),
        (250, 300, Zone::Edge(Bottom), Bottom),
    ] {
        let point = Point { x, y };
        let pane_drop = v.hit(pane, point, None);
        if pane_zone == Zone::Edge(Right) {
            assert_eq!(pane_drop, DropResult::Unchanged);
        } else {
            let DropResult::Change { action, .. } = pane_drop else {
                panic!()
            };
            assert_eq!(action.zone, pane_zone);
        }
        let dropped = v.hit(drag, point, None);
        let DropResult::Change {
            action,
            highlight,
            layout,
            ..
        } = dropped
        else {
            panic!("{dropped:?}")
        };
        assert_eq!(action.zone, Zone::Edge(tab_edge));
        let after = layout.view(rect, metrics());
        assert_eq!(
            highlight,
            after.rect(3).unwrap().union(after.rect(4).unwrap())
        );
        assert_eq!(v.rect(1), Some(bounds(600, 400)));
    }
    assert_eq!(
        v.hit(pane, Point { x: 900, y: 200 }, None),
        DropResult::Unchanged
    );
    assert_eq!(
        v.hit(pane, Point { x: 600, y: 200 }, None),
        DropResult::Unchanged
    );
    assert_eq!(v.hit(Drag::Tab(&t), center, None), DropResult::Unchanged);
    let DropResult::Change {
        layout, highlight, ..
    } = v.place(pane, 1, Bottom)
    else {
        panic!()
    };
    assert_eq!(highlight, layout.view(rect, metrics()).rect(2).unwrap());
    assert_eq!(highlight.width(), 1201);
}

#[test]
fn cross_tab_swaps_and_detach_keep_every_pane_once() {
    let a = Layout::single(1);
    let b = Layout::single(2).split(2, Bottom, 3);
    let v = a.view(bounds(700, 400), metrics());
    let drag = Drag::FromTab { tab: &b, pane: 2 };
    let DropResult::Change {
        layout,
        source: Some(source),
        ..
    } = v.hit(drag, Point { x: 350, y: 200 }, None)
    else {
        panic!()
    };
    assert_eq!(layout.panes(), [2]);
    assert_eq!(source.panes(), [1, 3]);
    let DropResult::Change {
        layout,
        source: Some(source),
        ..
    } = v.place(drag, 1, Right)
    else {
        panic!()
    };
    assert_eq!(layout.panes(), [1, 2]);
    assert_eq!(source.panes(), [3]);
}

#[test]
fn corner_hysteresis_and_insufficient_space_have_no_false_previews() {
    let t = Layout::single(1);
    let v = t.view(bounds(400, 300), metrics());
    let other = Layout::single(2);
    let drag = Drag::Tab(&other);
    let left = Action {
        target: 1,
        zone: Zone::Edge(Left),
    };
    for (x, side) in [(27, Left), (28, Top)] {
        let DropResult::Change { action, .. } = v.hit(drag, Point { x, y: 20 }, Some(left)) else {
            panic!()
        };
        assert_eq!(action.zone, Zone::Edge(side));
    }
    // Beyond the transition margin, an eligible edge beats an
    // ineligible one even when it is farther away in pixels.
    let wide = t.view(bounds(1200, 200), metrics());
    let top = Action {
        target: 1,
        zone: Zone::Edge(Top),
    };
    assert_eq!(
        wide.hit(drag, Point { x: 150, y: 58 }, Some(top)),
        wide.place(drag, 1, Left)
    );
    let v = t.view(bounds(320, 300), metrics());
    assert_eq!(v.place(drag, 1, Left), DropResult::NoSpace(left));
    assert!(matches!(v.place(drag, 1, Top), DropResult::Change { .. }));
    let tall = other.split(2, Bottom, 3);
    assert!(matches!(
        v.place(Drag::Tab(&tall), 1, Top),
        DropResult::NoSpace(_)
    ));
    let narrow = t.split(1, Right, 2);
    let v = narrow.view(bounds(301, 201), metrics());
    assert!(matches!(
        v.hit(Drag::Pane(2), Point { x: 47, y: 90 }, None),
        DropResult::NoSpace(_)
    ));
    assert!(matches!(
        v.hit(Drag::Pane(2), Point { x: 48, y: 90 }, None),
        DropResult::Change {
            action: Action {
                zone: Zone::Center,
                ..
            },
            ..
        }
    ));
}

#[test]
fn undo_spans_tabs_but_never_creates_or_drops_a_destination() {
    let before = [row().zoom(Some(1)), Layout::single(4)];
    let merged = before[0].insert(2, Top, &before[1]);
    let undo = || Undo::capture(&before).unwrap();
    assert_eq!(undo().apply(std::slice::from_ref(&merged)).unwrap(), before);
    assert!(undo().apply(&[merged.close(1).unwrap()]).is_none());
    assert!(undo().apply(&[merged.split(1, Top, 5)]).is_none());
    assert!(undo().apply(&[merged.clone(), Layout::single(4)]).is_none());
    let (rest, detached) = merged.detach(4).unwrap();
    assert_eq!(
        Undo::capture(std::slice::from_ref(&merged))
            .unwrap()
            .apply(&[rest, detached]),
        Some(vec![merged])
    );
}

fn round_trip(tabs: &[Layout]) {
    let field = save(tabs).unwrap();
    let bytes = serde_json::to_vec(&json!({"v":1,"splits":field})).unwrap();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap();
    let rows: Vec<_> = tabs.iter().flat_map(Layout::panes).map(Some).collect();
    assert_eq!(restore(parsed.get("splits"), &rows).unwrap(), tabs);
}

#[test]
fn restore_rebinds_rows_and_prunes_only_missing_destinations() {
    let t = row().split(2, Top, 7).zoom(Some(2));
    let tabs = [Layout::single(20), t, Layout::single(30)];
    round_trip(&tabs);
    let saved = save(&tabs).unwrap().unwrap();
    let partial = restore(
        Some(&saved),
        &[None, Some(10), None, Some(11), Some(12), Some(13)],
    )
    .unwrap();
    assert_eq!(partial[0].panes(), [10, 11, 12]);
    assert_eq!(partial[0].root.depth(), 1);
    assert_eq!(partial[0].zoomed(), Some(11));
    assert_eq!(partial[1], Layout::single(13));
    assert_eq!(restore(Some(&saved), &[None; 6]).unwrap(), []);
    let legacy = restore(None, &[Some(10), None, Some(12)]).unwrap();
    assert_eq!(legacy, [Layout::single(10), Layout::single(12)]);
    assert_eq!(save(&legacy), Ok(None));
    assert!(restore(Some(&saved), &[Some(1)]).is_err());
    assert!(restore(None, &[Some(1), Some(1)]).is_err());
}

#[test]
fn malformed_trees_and_non_finite_or_non_positive_shares_are_rejected() {
    let t = row();
    let field = save(&[t]).unwrap().unwrap();
    let rows = [Some(1), Some(2), Some(3)];
    for (path, value) in [
        ("/tabs", json!([])),
        ("/tabs/0/root", json!({})),
        ("/tabs/0/root/split/parts", json!([])),
        ("/tabs/0/root/split/parts/2/node/pane", json!(0)),
        ("/tabs/0/root/split/parts/1/from", json!(1)),
        ("/tabs/0/zoom", json!(8)),
        ("/tabs/0/root/split/parts/0/weight", json!(0)),
        ("/tabs/0/root/split/parts/0/weight", json!(-1)),
        ("/tabs/0/root/split/parts/0/weight", json!(u64::MAX)),
        ("/tabs/0/root/split/parts/0/weight", json!(f64::INFINITY)),
        ("/tabs/0/root/split/parts/0/weight", json!(f64::NAN)),
        ("/tabs/0/root/split/parts/0/weight", json!(1)),
    ] {
        let mut input = field.clone();
        *input.pointer_mut(path).unwrap() = value;
        assert_eq!(
            restore(Some(&input), &rows),
            Err(Invalid::Malformed),
            "{path}"
        );
    }
}

#[test]
fn extreme_splits_remain_readable_and_do_not_erase_tiny_siblings() {
    let mut t = Layout::single(0);
    for id in 1..=80 {
        t = t.split(0, Right, id);
    }
    assert_eq!(t.panes().len(), 81);
    round_trip(&[t]);
    let mut deep = Layout::single(0);
    for id in 1..=80 {
        deep = deep.split(0, if id % 2 == 1 { Right } else { Top }, id);
    }
    assert_eq!(deep.root.depth(), MAX_DEPTH);
    round_trip(&[deep]);
}

fn check_tiling(t: &Layout, rect: Rect, m: Metrics) {
    let v = t.view(rect, m);
    let count = if t.zoomed().is_some() {
        1
    } else {
        t.panes().len()
    };
    assert_eq!(v.panes().len(), count);
    assert_eq!(v.dividers().len(), count - 1);
    let all: Vec<_> = v
        .panes()
        .iter()
        .map(|p| p.1)
        .chain(v.dividers().iter().map(|d| d.rect))
        .collect();
    let area = |r: Rect| u64::from(r.width()) * u64::from(r.height());
    assert_eq!(all.iter().copied().map(area).sum::<u64>(), area(rect));
    for (i, &a) in all.iter().enumerate() {
        assert_eq!(rect.union(a), rect);
        assert!(a.left <= a.right && a.top <= a.bottom);
        for b in &all[..i] {
            assert!(
                a.left.max(b.left) >= a.right.min(b.right)
                    || a.top.max(b.top) >= a.bottom.min(b.bottom)
            );
        }
    }
    if t.root.minimum(Axis::Row, m) <= u64::from(rect.width())
        && t.root.minimum(Axis::Column, m) <= u64::from(rect.height())
    {
        for (_, r) in v.panes() {
            assert!(r.width() >= m.minimum.width && r.height() >= m.minimum.height);
        }
    }
}

// In traversal order, divider i lies between leaves i and i+1. Only
// their two branches at the common split can resize.
fn check_unrelated_panes(v: &View<'_>, i: usize, next: &Layout) {
    if i >= v.dividers().len() {
        assert_eq!(next, v.layout);
        return;
    }
    let a = v.panes()[i].0;
    let b = v.panes()[i + 1].0;
    let after = next.view(v.bounds, v.metrics);
    let mut node = &v.layout.root;
    while let Node::Split { parts, .. } = node {
        let mut common = None;
        for part in parts {
            match (part.node.contains(a), part.node.contains(b)) {
                (true, true) => common = Some(&part.node),
                (false, false) => part
                    .node
                    .visit(&mut |id| assert_eq!(after.rect(id), v.rect(id))),
                _ => {}
            }
        }
        let Some(child) = common else { break };
        node = child;
    }
}

fn check_highlights(v: &View<'_>, pane: PaneId, side: Side, point: Point) {
    let other = Layout::single(0).split(0, side, u64::MAX);
    for (drag, moving) in [
        (Drag::Pane(pane), vec![pane]),
        (
            Drag::FromTab {
                tab: &other,
                pane: 0,
            },
            vec![0],
        ),
        (Drag::Tab(&other), other.panes()),
    ] {
        if let DropResult::Change {
            layout, highlight, ..
        } = v.hit(drag, point, None)
        {
            let after = layout.view(v.bounds, v.metrics);
            let occupied = moving
                .into_iter()
                .map(|id| after.rect(id).unwrap())
                .reduce(Rect::union);
            assert_eq!(Some(highlight), occupied);
        }
    }
}

#[test]
fn arbitrary_edits_preserve_membership_tiling_and_saved_layout() {
    let mut seed = 0xb427_ae63_9615_dc21u64;
    let mut random = |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize % limit
    };
    let mut t = row();
    for step in 0..3000 {
        let ids = t.panes();
        let pane = ids[random(ids.len())];
        let target = ids[random(ids.len())];
        let side = [Left, Right, Top, Bottom][random(4)];
        let mut expected: BTreeSet<_> = ids.iter().copied().collect();
        let undo = Undo::capture(std::slice::from_ref(&t)).unwrap();
        let rect = bounds(random(1700) as i32, random(1200) as i32);
        let m = Metrics {
            divider: random(5) as u32,
            ..metrics()
        };
        let v = t.view(rect, m);
        let divider = random(v.dividers().len().max(1));
        let point = Point {
            x: random(rect.width().max(1) as usize) as i32,
            y: random(rect.height().max(1) as usize) as i32,
        };
        check_highlights(&v, pane, side, point);
        let next = match random(14) {
            0..=2 if ids.len() < 16 => {
                let new = 10 + step;
                expected.insert(new);
                t.split(pane, side, new)
            }
            3..=4 if ids.len() > 1 => {
                expected.remove(&pane);
                t.close(pane).unwrap()
            }
            5 => t.swap(pane, target),
            6 => t.move_to(pane, target, side),
            action @ (7 | 8) => {
                let changed = if action == 7 {
                    v.resize(divider, random(801) as i64 - 400)
                } else {
                    v.equalize_pair(divider)
                };
                check_unrelated_panes(&v, divider, &changed);
                changed
            }
            9 => t.equalize(),
            10 => t.zoom(Some(pane)),
            11 => t.zoom(None),
            12 if ids.len() > 1 && pane != target => {
                let (rest, detached) = t.detach(pane).unwrap();
                rest.insert(target, side, &detached)
            }
            _ => v.adjust(pane, side),
        };
        assert_eq!(
            members(std::slice::from_ref(&next)),
            Some(expected),
            "step {step}"
        );
        let restored = undo.apply(std::slice::from_ref(&next));
        if ids.len() == next.panes().len() {
            assert_eq!(restored.as_deref(), Some(std::slice::from_ref(&t)));
        } else {
            assert!(restored.is_none());
        }
        round_trip(std::slice::from_ref(&next));
        check_tiling(&next, rect, m);
        t = next;
    }
}

#[test]
fn swapping_while_zoomed_highlights_the_committed_slot() {
    let t = row().zoom(Some(2));
    let rect = bounds(902, 401);
    let v = t.view(rect, metrics());
    let DropResult::Change {
        layout, highlight, ..
    } = v.hit(Drag::Pane(1), Point { x: 450, y: 200 }, None)
    else {
        panic!()
    };
    assert_eq!(highlight, layout.view(rect, metrics()).rect(1).unwrap());
}

#[test]
fn resizing_keeps_the_unrelated_share_when_the_window_grows() {
    let t = row().equalize();
    let changed = t.view(bounds(1002, 301), metrics()).resize(0, 25);
    let large = bounds(4002, 301);
    assert_eq!(
        changed.view(large, metrics()).rect(3),
        t.view(large, metrics()).rect(3)
    );
}

#[test]
fn a_compressed_group_cannot_offer_a_drop_below_minimum() {
    let t = row().split(3, Bottom, 4);
    // The left pane can fit two rows horizontally but the right group is
    // already too short. A flat split must not squeeze any pane below minimum.
    let view = t.view(bounds(1002, 150), metrics());
    let drag = Layout::single(5);
    assert!(matches!(
        view.place(Drag::Tab(&drag), 1, Left),
        DropResult::NoSpace(_)
    ));
}

#[test]
fn title_actions_collapse_at_logical_widths() {
    assert_eq!(PaneButtons::for_width(700, false), PaneButtons::Hidden);
    for (width, buttons) in [
        (199, PaneButtons::Hidden),
        (200, PaneButtons::More),
        (319, PaneButtons::More),
        (320, PaneButtons::All),
    ] {
        assert_eq!(PaneButtons::for_width(width, true), buttons);
    }
    for (width, corner) in [
        (289, Corner::SeparateTitle),
        (290, Corner::More),
        (339, Corner::More),
        (340, Corner::Files),
        (360, Corner::Files),
        (361, Corner::All),
    ] {
        assert_eq!(Corner::for_width(width), corner);
    }
}

#[test]
fn a_clamped_or_unmoved_divider_keeps_subpixel_shares() {
    let mut t = Layout::single(1).split(1, Right, 2);
    for id in 3..=6 {
        t = t.split(1, Left, id);
    }
    let m = Metrics {
        minimum: Size::default(),
        ..metrics()
    };
    let v = t.view(bounds(15, 200), m);
    assert_eq!(v.rect(1).unwrap().width(), 0);
    assert_eq!(v.resize(4, 0), t);
    assert_eq!(v.resize(4, -1), t);
    assert_eq!(
        v.resize(4, 1)
            .view(bounds(15, 200), m)
            .rect(1)
            .unwrap()
            .width(),
        1
    );
}

#[test]
fn a_null_extension_is_the_same_as_no_groups() {
    let rows = [Some(1), None, Some(2)];
    assert_eq!(
        restore(Some(&Value::Null), &rows),
        Ok(vec![Layout::single(1), Layout::single(2)])
    );
}

#[test]
fn only_a_valid_different_version_is_unsupported() {
    let rows = [Some(1), Some(2)];
    for version in [0, 2, -1, i64::MAX] {
        assert_eq!(
            restore(Some(&json!({"v":version})), &rows),
            Err(Invalid::Unsupported)
        );
    }
    for saved in [
        json!(123),
        json!("corrupt"),
        json!([]),
        json!({}),
        json!({"v":null}),
        json!({"v":"1"}),
        json!({"v":1.0}),
        json!({"v":true}),
        json!({"v":u64::MAX}),
        json!({"v":1}),
        json!({"v":1,"tabs":false}),
    ] {
        assert_eq!(
            restore(Some(&saved), &rows),
            Err(Invalid::Malformed),
            "{saved}"
        );
    }
}

#[test]
fn tab_midlines_respect_bands_before_falling_back_to_the_nearest_edge() {
    let t = Layout::single(1);
    let other = Layout::single(2);
    for (rect, start, middle, end, n) in [
        (bounds(300, 900), Top, Right, Bottom, 900),
        (bounds(1200, 200), Left, Bottom, Right, 1200),
    ] {
        let view = t.view(rect, metrics());
        let drag = Drag::Tab(&other);
        let previous = Action {
            target: 1,
            zone: Zone::Edge(middle),
        };
        // Check every pixel of the three runs, including both transitions.
        for i in 0..n {
            let point = if start == Left {
                Point { x: i, y: 100 }
            } else {
                Point { x: 150, y: i }
            };
            let edge = if i < n / 4 {
                start
            } else if i < 3 * n / 4 {
                middle
            } else {
                end
            };
            let expected = view.place(drag, 1, edge);
            assert_eq!(matches!(expected, DropResult::NoSpace(_)), edge == middle);
            assert_eq!(view.hit(drag, point, None), expected, "{point:?}");
            let kept = if i >= n / 4 - 8 && i < 3 * n / 4 + 8 {
                middle
            } else {
                edge
            };
            assert_eq!(
                view.hit(drag, point, Some(previous)),
                view.place(drag, 1, kept),
                "{point:?}"
            );
        }
    }
}

#[test]
fn a_single_pane_from_another_tab_never_swaps_at_the_center() {
    let t = Layout::single(1);
    let other = Layout::single(2);
    let v = t.view(bounds(700, 400), metrics());
    let point = Point { x: 350, y: 200 };
    let drag = Drag::FromTab {
        tab: &other,
        pane: 2,
    };
    assert_eq!(
        v.hit(drag, point, None),
        v.hit(Drag::Tab(&other), point, None)
    );
    assert_eq!(
        v.hit(
            Drag::FromTab {
                tab: &other,
                pane: 4
            },
            point,
            None
        ),
        DropResult::Unchanged
    );
}

#[test]
fn placing_next_to_a_hidden_pane_uses_its_unzoomed_slot() {
    let t = Layout::single(1).split(1, Right, 2);
    let zoom = t.zoom(Some(1));
    let new = Layout::single(3);
    for width in [1201, 641] {
        let rect = bounds(width, 401);
        let place = |layout: &Layout| {
            layout
                .view(rect, metrics())
                .place(Drag::Tab(&new), 2, Right)
        };
        assert_eq!(place(&zoom), place(&t));
    }
}

#[test]
fn compressed_dividers_never_jump_to_the_full_size_minimum() {
    let rect = bounds(452, 400);
    let m = metrics();
    let t = row();
    let sized = t.view(bounds(1352, 400), m).resize(0, 123);
    let v = sized.view(rect, m);
    let widths = |layout: &Layout| {
        layout
            .view(rect, m)
            .panes()
            .iter()
            .map(|p| p.1.width())
            .collect::<Vec<_>>()
    };
    assert_eq!(widths(&sized), [266, 72, 112]);
    assert_eq!(widths(&v.resize(0, -1)), [265, 73, 112]);
    assert_eq!(v.resize(0, 1), sized);
    assert_eq!(widths(&v.adjust(2, Left)), [250, 88, 112]);
}

#[test]
fn removal_returns_the_entire_donor_slot_before_flattening() {
    let tree = Layout::single(12)
        .split(12, Side::Right, 25)
        .split(12, Side::Bottom, 37)
        .split(12, Side::Right, 46);
    let (rest, recipients) = tree.close_with_recipients(25);
    assert_eq!(recipients, [12, 46, 37]);
    assert_eq!(rest.unwrap().panes(), recipients);
    assert_eq!(tree.swap(12, 46).close_with_recipients(25).1, [46, 12, 37]);
    let value = serde_json::json!(tree.zoom(Some(37)));
    assert_eq!(Layout::from_value(&value).unwrap(), tree.zoom(Some(37)));
    let mut duplicate = serde_json::json!(Layout::single(10).split(10, Side::Left, 15));
    duplicate["root"]["split"]["parts"][0]["node"]["pane"] = 10.into();
    assert!(Layout::from_value(&duplicate).is_err());
}

#[test]
fn leaving_a_band_retains_the_edge_through_the_scaled_margin() {
    let target = Layout::single(1);
    let source = Layout::single(2).split(2, Right, 3);
    for scale in [1., 1.25, 1.5, 2.] {
        let m = Metrics::new(
            scale,
            Size {
                width: 5,
                height: 10,
            },
            Size::default(),
        )
        .unwrap();
        let px = |n: f64| (n * scale).round() as i32;
        let h = m.hysteresis as i32;
        for (width, height, x, y, old, next, drag) in [
            (
                600.,
                400.,
                140.,
                100.,
                Top,
                Left,
                Drag::FromTab {
                    tab: &source,
                    pane: 2,
                },
            ),
            (600., 400., 150., 105., Left, Top, Drag::Tab(&source)),
            (1200., 200., 300., 100., Left, Bottom, Drag::Tab(&source)),
        ] {
            let v = target.view(bounds(px(width), px(height)), m);
            let side = |edge| {
                Some(Action {
                    target: 1,
                    zone: Zone::Edge(edge),
                })
            };
            let point = |i| Point {
                x: px(x) + if old == Left { i } else { 0 },
                y: px(y) + if old == Top { i } else { 0 },
            };
            for i in [-1, 0, -1, 0, h - 1, h] {
                let expected = if i < h { old } else { next };
                assert_eq!(
                    v.hit(drag, point(i), side(old)),
                    v.place(drag, 1, expected),
                    "{scale} {old:?} {i}"
                );
            }
        }
    }
}
