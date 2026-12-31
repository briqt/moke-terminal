// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::engine::{reference::request, tests::terminal};

fn draw(t: &mut Terminal) -> FrozenFrame {
    let f = t.freeze_frame(request(0), 64 << 20).unwrap();
    t.confirm_frame(f.stamp()).unwrap();
    f
}

#[test]
fn live_marks_follow_physical_cells_across_a_padded_wrap() {
    let mut t = terminal(8, 5);
    for part in ["$ ", "abcdX", "界😊", "\r\nx界", "😊"] {
        t.feed(part.as_bytes()).unwrap();
    }
    let before = draw(&mut t);
    let query = |t: &mut Terminal, steps| t.find_live(1, 1, "x界😊", false, steps).unwrap();
    let latest = query(&mut t, 0);
    assert_eq!((latest.count, latest.focused), (2, Some(1)));
    let marks = draw(&mut t).find_highlights();
    assert_eq!(&marks[0][6..], &[Some(Highlight::Match), None]);
    assert_eq!(&marks[1][..4], &[Some(Highlight::Match); 4]);
    assert_eq!(&marks[2][..5], &[Some(Highlight::Focus); 5]);
    assert_eq!(query(&mut t, -1).target, Some(Point { row: 0, col: 6 }));
    assert_eq!(query(&mut t, 1).target, latest.target);
    t.find_bound(1, 2, Find::Clear).unwrap();
    let after = draw(&mut t);
    assert!(after.find_highlights().is_empty());
    assert_eq!(after.stamp().text_version, before.stamp().text_version);
    assert_eq!(t.find_live(1, 1, "x", false, 0).err(), Some(Error::Stale));
}

#[test]
fn live_refresh_rechecks_mutable_spans_and_evicts_history() {
    let mut t = Terminal::new(terminal(8, 3).size, 7).unwrap();
    t.feed(b"$ hit\r\nhit\r\nhit").unwrap();
    draw(&mut t);
    let find = |t: &mut Terminal, steps| t.find_live(1, 1, "hit", false, steps).unwrap();
    let old = find(&mut t, -1);
    assert_eq!(old.focused, Some(1));
    t.feed(b"\x1b[1;3H---\x1b[3;4H\r\nhit").unwrap();
    assert!(draw(&mut t).find_highlights().is_empty());
    let next = find(&mut t, 0);
    assert_eq!((next.count, next.focused), (3, Some(0)));
    assert_eq!(next.target.unwrap().row, 0);
    for line in [b"\r\nhit".as_slice(), b"\r\n", b"\r\n", b"\r\n", b"\r\n"] {
        t.feed(line).unwrap();
        let result = find(&mut t, 0);
        let expected = t.search(t.version(), "hit").unwrap();
        assert_eq!(result.count as usize, expected.len());
        assert_eq!(
            result.target.unwrap().row,
            expected[result.focused.unwrap() as usize][0].row
        );
        if t.history().unwrap() < 4 {
            assert_eq!(result.focused, Some(0));
        }
    }
    assert!(find(&mut t, 0).count < 4);
}

#[test]
fn live_scope_changes_drop_hidden_rows_and_restart_in_the_new_grid() {
    let mut t = terminal(12, 4);
    t.feed(b"$ hit\r\n").unwrap();
    for _ in 0..300 {
        t.feed(b"hit\r\n").unwrap();
    }
    draw(&mut t);
    let find = |t: &mut Terminal, window| t.find_live(1, 3, "hit", window, 0).unwrap();
    assert!(!find(&mut t, false).complete);
    assert_eq!(find(&mut t, true).count, 3);
    t.feed(b"\x1b[?1049h\x1b[Hhit").unwrap();
    let alt = find(&mut t, false);
    assert!(alt.basis.alternate);
    assert_eq!(alt.count, 1);
    t.feed(b"\x1b[?1049l").unwrap();
    assert!(!find(&mut t, false).complete);
    t.resize(terminal(10, 32).size, None).unwrap();
    for _ in 0..12 {
        let r = find(&mut t, false);
        if r.complete {
            assert_eq!((r.count, r.focused), (301, Some(300)));
            // A single new line on a page-sized screen does not need
            // a separate history pass or delay the next highlight.
            t.feed(b"hit\r\n").unwrap();
            let fresh = find(&mut t, false);
            assert!(fresh.complete);
            assert_eq!((fresh.count, fresh.focused), (302, Some(300)));
            return;
        }
    }
    panic!("search never completed");
}
