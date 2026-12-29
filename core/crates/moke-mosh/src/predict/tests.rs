// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Echo, Glyph, Grid, Link, Position, Screen, Shadow, Source};

mod behavior;
mod random;
mod redraw;
mod sessions;

use super::Predictor;
use behavior::ScreenRow;
use std::time::Duration;

const NOW: Duration = Duration::ZERO;

#[test]
fn local_boundaries_keep_the_stream_position_and_link() {
    for interrupt in [Predictor::clear, Predictor::part] {
        let mut p = Predictor::default();
        let initial = ScreenRow::new("$ ");
        let one = ScreenRow::new("$ a");
        let two = ScreenRow::new("$ ab");
        p.shown(0, 90, NOW, &initial);
        p.typed(b"a", 1, NOW, &initial);
        p.shown(1, 90, NOW, &one);
        interrupt(&mut p);
        assert_eq!(p.sent(), 1);
        p.typed(b"b", 2, NOW, &one);
        assert!(p.waits() && p.shadow(&one).cells.is_empty());
        p.shown(2, 90, NOW, &two);
        p.typed(b"c", 3, NOW, &two);
        assert_eq!(p.shadow(&two).cells[0].text, Some('c'));
    }
}

#[test]
fn a_resize_does_not_end_a_hidden_answer() {
    let mut p = Predictor::default();
    let question = ScreenRow::new("Continue? ");
    p.shown(0, 90, NOW, &question);
    p.typed(b"y", 1, NOW, &question);
    p.clear();
    let prompt = ScreenRow::new("$ ");
    p.shown(1, 90, NOW, &prompt);
    p.typed(b"a", 2, NOW, &prompt);
    let one = ScreenRow::new("$ a");
    p.shown(2, 90, NOW, &one);
    p.typed(b"b", 3, NOW, &one);
    assert!(!p.waits());
    assert!(p.shadow(&one).cells.is_empty());
}

#[test]
fn interval_endpoints_control_evidence_and_deadlines() {
    for (interval, delay) in [
        (0, None),
        (20, None),
        (21, Some(141)),
        (30, Some(159)),
        (31, Some(161)),
        (249, Some(597)),
        (250, Some(700)),
        (u64::MAX, Some(700)),
    ] {
        for enabled in [false, true] {
            let mut p = Predictor::default();
            let initial = ScreenRow::new("$ ");
            let one = ScreenRow::new("$ a");
            if enabled {
                p.shown(0, 31, NOW, &initial);
            }
            p.shown(0, interval, NOW, &initial);
            p.typed(b"a", 1, NOW, &initial);
            p.shown(1, interval, NOW, &one);
            p.typed(b"b", 2, NOW, &one);
            let expected = delay
                .filter(|_| enabled || interval >= 31)
                .map(Duration::from_millis);
            assert_eq!(p.due(), expected, "{interval} {enabled}");
            assert_eq!(p.shadow(&one).cells.is_empty(), expected.is_none());
        }
    }
}

#[test]
fn an_idle_report_needs_no_cells() {
    struct Unread;
    impl Screen for Unread {
        type Style = ();
        fn grid(&self) -> Grid {
            Grid::INITIAL
        }
        fn cursor(&self) -> Position {
            Position { row: 0, col: 0 }
        }
        fn pen(&self) {}
        fn cell(&self, _: Position) -> (Glyph, ()) {
            panic!("idle screen access")
        }
    }
    let mut p = Predictor::default();
    for interval in [20, 90, 250, 20] {
        p.shown(0, interval, NOW, &Unread);
        assert!(!p.waits());
        assert!(p.shadow(&Unread).cells.is_empty());
    }
}
