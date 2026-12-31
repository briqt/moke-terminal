// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Press, act and evidence rules with real classification. The terminal
//! sits behind a lock standing in for the session, with optional steps
//! injected before numbered calls.
use super::*;
use moke_text::{DirectoryEvidence, TextAction};
use moke_vt::Size;
use moke_vt::engine::VtFrameRequest;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::task::{Context as Task, Poll, Waker};

type Step = Box<dyn FnOnce(&mut Terminal) + Send>;
struct Local {
    term: Mutex<Terminal>,
    steps: Mutex<VecDeque<Option<Step>>>,
}
impl Local {
    fn new(cols: u16, rows: u16, bytes: &[u8]) -> Self {
        let size = Size {
            cols,
            rows,
            cell_width: 8,
            cell_height: 16,
        };
        let mut term = Terminal::new(size, 2000).unwrap();
        term.feed(bytes).unwrap();
        Self {
            term: Mutex::new(term),
            steps: Mutex::new(VecDeque::new()),
        }
    }
    fn feed(&self, bytes: &[u8]) {
        self.term.lock().unwrap().feed(bytes).unwrap();
    }
    /// Freeze and confirm a frame of binding 1, returning its ID.
    fn shot(&self) -> i64 {
        let mut t = self.term.lock().unwrap();
        let q = VtFrameRequest {
            session_id: "demo".into(),
            binding: 1,
            window_id: 1,
            first_row: 0,
            shift: None,
            extra_rows: 0,
            base_id: 0,
            pending_id: 0,
            part: 0,
            high_contrast: false,
        };
        let frame = t.freeze_frame(q, 64 << 20).unwrap();
        t.confirm_frame(frame.stamp()).unwrap();
        frame.stamp().frame_id
    }
    fn basis(&self) -> VtBasis {
        self.term.lock().unwrap().cursor_anchor().unwrap().basis
    }
    /// Run each step, if any, before the call of the same position.
    fn before(&self, steps: Vec<Option<Step>>) {
        *self.steps.lock().unwrap() = steps.into();
    }
}
impl Access for Local {
    fn with<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Terminal) -> T + Send + 'static,
    ) -> impl Future<Output = Result<T, VtError>> + Send {
        let mut term = self.term.lock().unwrap();
        if let Some(Some(step)) = self.steps.lock().unwrap().pop_front() {
            step(&mut term);
        }
        std::future::ready(Ok(f(&mut term)))
    }
}
fn run<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut Task::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("a local access never waits"),
    }
}

const CAPS: SelectionCaps = SelectionCaps {
    can_open: true,
    can_forward: true,
    can_sftp: true,
};
fn at(frame: i64, row: i32, col: i32) -> VtFrameCell {
    VtFrameCell {
        binding: 1,
        frame_id: frame,
        row,
        col,
        first_row: 0,
        rows: 4,
    }
}
fn evidence(directories: Vec<DirectoryEvidence>, basis: Option<VtBasis>) -> VtEvidence {
    VtEvidence {
        directories,
        pane_lines: None,
        basis,
    }
}
fn none() -> VtEvidence {
    evidence(vec![], None)
}
fn dir(from_row: i32, until_row: i32, single_pane: bool) -> DirectoryEvidence {
    DirectoryEvidence {
        path: "/srv".into(),
        from_row,
        until_row,
        single_pane,
    }
}
fn selected(press: Result<VtPress, VtError>) -> (VtHeld, Option<TextHit>) {
    match press.unwrap() {
        VtPress::Selected { held, hit, .. } => (held, hit),
        VtPress::Missed => panic!("missed"),
        VtPress::Rejected { reason } => panic!("rejected: {reason:?}"),
    }
}
fn actions(l: &Local, serial: u64, cell: VtFrameCell, evidence: VtEvidence) -> Vec<TextAction> {
    let (_, hit) = selected(run(press(l, serial, cell, true, CAPS, evidence)));
    hit.expect("a hit").actions
}
fn acted(l: &Local, held: VtHeld, evidence: VtEvidence) -> TextHit {
    match run(act(l, 1, held.id, held.revision, CAPS, evidence)).unwrap() {
        VtAct::Hit { hit, .. } => hit,
        VtAct::Rejected { reason } => panic!("rejected: {reason:?}"),
    }
}

#[test]
fn hits_next_to_unproven_rows_only_copy() {
    // The continuation of a wrapped address changed after drawing.
    let url = format!("https://example.org/{}", "a".repeat(21));
    let l = Local::new(32, 4, url.as_bytes());
    let frame = l.shot();
    l.feed(b"\x1b[2;1Hbbbbbbbb");
    let (held, hit) = selected(run(press(&l, 1, at(frame, 0, 3), true, CAPS, none())));
    let hit = hit.expect("a hit");
    assert!(!hit.url.as_deref().unwrap_or_default().contains('b'));
    assert!(!hit.copy_text.contains('b'));
    assert!(!hit.actions.contains(&TextAction::Open));
    // Acting stays within the rows the press proved: it never reaches the new continuation.
    let again = acted(&l, held, none());
    assert_eq!((again.copy_text, again.url), (hit.copy_text, hit.url));
    assert!(!again.actions.contains(&TextAction::Open));

    // Only a hit on the row next to the cut loses its actions, and keeps them when acting.
    for (changed, open) in [(2, false), (3, true)] {
        let l = Local::new(32, 4, b"https://example.org/x\r\nnext\r\nmore");
        let frame = l.shot();
        l.feed(format!("\x1b[{changed};1HXXXX").as_bytes());
        let (held, hit) = selected(run(press(&l, 1, at(frame, 0, 3), true, CAPS, none())));
        let found = hit.expect("a hit").actions;
        assert_eq!(found.contains(&TextAction::Open), open, "row {changed}");
        assert!(found.contains(&TextAction::CopyLink), "{found:?}");
        let again = acted(&l, held, none());
        assert_eq!(again.url.as_deref(), Some("https://example.org/x"));
        assert_eq!(again.actions, found, "row {changed}");
    }
    // The same above the touch.
    let l = Local::new(32, 4, b"prev\r\nhttps://example.org/x\r\nnext");
    let frame = l.shot();
    l.feed(b"\x1b[1;1HXXXX");
    let (held, hit) = selected(run(press(&l, 1, at(frame, 1, 3), true, CAPS, none())));
    let found = hit.expect("a hit").actions;
    assert!(!found.contains(&TextAction::Open), "{found:?}");
    assert_eq!(acted(&l, held, none()).actions, found);
}

#[test]
fn a_cut_window_cannot_show_a_single_pane() {
    // A rule of box drawing below the path may be a pane border.
    let screen = "src/main.rs\r\nplain text\r\n\u{2500}\u{2500}\u{2500}\u{2500}";
    let pane = |l: &Local| evidence(vec![dir(0, 1, true)], Some(l.basis()));
    let l = Local::new(32, 4, screen.as_bytes());
    let frame = l.shot();
    assert!(!actions(&l, 1, at(frame, 0, 2), pane(&l)).contains(&TextAction::Preview));
    // Erased after drawing, the rule row is unproven and cuts the window above it.
    l.feed(b"\x1b[3;1H\x1b[2K");
    let (held, hit) = selected(run(press(&l, 2, at(frame, 0, 2), true, CAPS, pane(&l))));
    assert!(!hit.expect("a hit").actions.contains(&TextAction::Preview));
    assert!(
        !acted(&l, held, pane(&l))
            .actions
            .contains(&TextAction::Preview)
    );
    // A closed interval of reported directories does not depend on panes.
    let closed = evidence(vec![dir(0, 1, false)], Some(l.basis()));
    let (held, hit) = selected(run(press(
        &l,
        3,
        at(frame, 0, 2),
        true,
        CAPS,
        closed.clone(),
    )));
    assert!(hit.expect("a hit").actions.contains(&TextAction::Preview));
    assert!(
        acted(&l, held, closed)
            .actions
            .contains(&TextAction::Preview)
    );
}

#[test]
fn a_missed_tap_selects_nothing_but_revokes_the_last_highlight() {
    let l = Local::new(32, 4, b"https://example.org/x hello");
    let frame = l.shot();
    let (tap, _) = selected(run(press(&l, 1, at(frame, 0, 3), false, CAPS, none())));
    assert_eq!(tap.kind, VtSelectionKind::Tap);
    let missed = run(press(&l, 2, at(frame, 0, 24), false, CAPS, none()));
    assert!(matches!(missed, Ok(VtPress::Missed)));
    let copy = run(text(&l, 1, tap.id, tap.revision)).unwrap();
    assert!(matches!(
        copy,
        VtCopy::Rejected {
            reason: VtReject::Superseded
        }
    ));
    // A long press on blank space still selects the touched cell.
    let (held, hit) = selected(run(press(&l, 3, at(frame, 1, 4), true, CAPS, none())));
    let spans = hit.map(|h| h.spans);
    assert_eq!(held.kind, VtSelectionKind::Entity);
    assert_eq!(
        spans,
        Some(vec![GridSpan {
            row: 1,
            start_col: 4,
            end_col: 5
        }])
    );
}

#[test]
fn a_press_resamples_once_after_changed_content() {
    // Steps run before the first and second commits.
    let change = |row: u16| -> Option<Step> {
        Some(Box::new(move |t: &mut Terminal| {
            t.feed(format!("\x1b[{row};1HXXXX").as_bytes()).unwrap();
        }))
    };
    let bytes = b"https://example.org/x\r\nrow1\r\nrow2\r\nrow3";
    let l = Local::new(32, 4, bytes);
    let frame = l.shot();
    l.before(vec![None, change(4)]);
    let (held, hit) = selected(run(press(&l, 1, at(frame, 0, 3), true, CAPS, none())));
    assert_eq!(held.kind, VtSelectionKind::Entity);
    assert!(hit.unwrap().actions.contains(&TextAction::Open));
    let l = Local::new(32, 4, bytes);
    let frame = l.shot();
    l.before(vec![None, change(4), None, change(3)]);
    let twice = run(press(&l, 1, at(frame, 0, 3), true, CAPS, none())).unwrap();
    assert!(matches!(
        twice,
        VtPress::Rejected {
            reason: VtReject::Changed
        }
    ));
}

#[test]
fn evidence_moves_onto_the_sampled_grid_or_is_dropped() {
    let sample = Basis {
        alternate: false,
        screen_epoch: 3,
        history_generation: 2,
        shift: 10,
    };
    let from = |alternate, screen_epoch, history_generation, shift| {
        Some(VtBasis {
            alternate,
            screen_epoch,
            history_generation,
            shift,
        })
    };
    let rows = |basis| {
        let e = evidence(vec![dir(2, 5, false), dir(4, i32::MAX, false)], basis);
        let aligned = align(e, sample, 50, 4);
        aligned
            .directories
            .iter()
            .map(|d| (d.from_row, d.until_row))
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(from(false, 3, 2, 7)), [(-1, 2), (1, i32::MAX)]);
    assert_eq!(rows(from(false, 3, 2, 10)), [(2, 5), (4, i32::MAX)]);
    for basis in [
        None,
        from(true, 3, 2, 7),
        from(false, 4, 2, 7),
        from(false, 3, 3, 7),
        from(false, 3, 2, 11),
    ] {
        assert!(rows(basis).is_empty(), "{basis:?}");
    }

    // A path that scrolled from an unvouched row onto a vouched one.
    let l = Local::new(32, 4, b"line0\r\nline1\r\nline2\r\nsrc/main.rs");
    let before = l.basis();
    l.feed(b"\r\nnext");
    let frame = l.shot();
    let old = evidence(vec![dir(2, 3, false)], Some(before));
    assert!(!actions(&l, 1, at(frame, 2, 2), old).contains(&TextAction::Preview));
    let current = evidence(vec![dir(2, 3, false)], Some(l.basis()));
    assert!(actions(&l, 2, at(frame, 2, 2), current).contains(&TextAction::Preview));
}

#[test]
fn a_pane_anchor_vouches_only_for_output_after_its_sample() {
    // The anchor and its basis come from one sample.
    let l = Local::new(32, 6, b"old/a.txt\r\n");
    let anchor = l.term.lock().unwrap().cursor_anchor().unwrap();
    l.feed(b"new/b.txt\r\n");
    let frame = l.shot();
    let vouched = || evidence(vec![dir(anchor.row, i32::MAX, true)], Some(anchor.basis));
    let at = |row, col| VtFrameCell {
        rows: 6,
        ..at(frame, row, col)
    };
    assert!(!actions(&l, 1, at(0, 1), vouched()).contains(&TextAction::Preview));
    assert!(actions(&l, 2, at(1, 1), vouched()).contains(&TextAction::Preview));
}

#[test]
fn acting_recognizes_the_same_hit_again() {
    // An address continued in place is a different hit.
    let l = Local::new(40, 4, b"https://example.org/x");
    let frame = l.shot();
    let (held, _) = selected(run(press(&l, 1, at(frame, 0, 3), true, CAPS, none())));
    let act_now = |l: &Local, held: VtHeld, e| run(act(l, 1, held.id, held.revision, CAPS, e));
    assert!(
        matches!(act_now(&l, held, none()), Ok(VtAct::Hit { hit, .. }) if hit.url.as_deref() == Some("https://example.org/x"))
    );
    l.feed(b"yz");
    let rejected = act_now(&l, held, none()).unwrap();
    assert!(matches!(
        rejected,
        VtAct::Rejected {
            reason: VtReject::Changed
        }
    ));

    // Cleared first: the identity is gone.
    let frame = l.shot();
    let (held, _) = selected(run(press(&l, 2, at(frame, 0, 3), true, CAPS, none())));
    assert_eq!(run(clear(&l, 1, 3)).unwrap(), None);
    let gone = act_now(&l, held, none()).unwrap();
    assert!(matches!(
        gone,
        VtAct::Rejected {
            reason: VtReject::Superseded
        }
    ));

    // Evidence that no longer fits at act time removes Preview, so the hit differs.
    let l = Local::new(32, 4, b"src/main.rs");
    let frame = l.shot();
    let fits = evidence(vec![dir(0, 1, false)], Some(l.basis()));
    let (held, hit) = selected(run(press(&l, 1, at(frame, 0, 2), true, CAPS, fits.clone())));
    assert!(hit.unwrap().actions.contains(&TextAction::Preview));
    assert!(matches!(
        act_now(&l, held, fits.clone()),
        Ok(VtAct::Hit { .. })
    ));
    let stale = VtEvidence {
        basis: fits.basis.map(|b| VtBasis {
            history_generation: b.history_generation + 1,
            ..b
        }),
        ..fits
    };
    let refused = act_now(&l, held, stale).unwrap();
    assert!(matches!(
        refused,
        VtAct::Rejected {
            reason: VtReject::Changed
        }
    ));
}

#[test]
fn a_link_rewrapped_by_a_resize_stays_whole_from_either_row() {
    let url = "https://example.org/a/long/path";
    let l = Local::new(64, 6, format!("中文 {url} ").as_bytes());
    l.term
        .lock()
        .unwrap()
        .resize(
            Size {
                cols: 16,
                rows: 6,
                cell_width: 8,
                cell_height: 16,
            },
            None,
        )
        .unwrap();
    let frame = l.shot();
    let serial = std::cell::Cell::new(0);
    let link = |row, col| {
        serial.set(serial.get() + 1);
        let (_, hit) = selected(run(press(
            &l,
            serial.get(),
            at(frame, row, col),
            true,
            CAPS,
            none(),
        )));
        hit.and_then(|h| h.url)
    };
    // The wide prefix keeps its two cells each: the link starts after it and the space.
    assert_eq!(link(0, 4), None);
    assert_eq!(link(0, 5).as_deref(), Some(url));
    assert_eq!(link(1, 0).as_deref(), Some(url));

    let url = "https://github.com/briqt/moke/releases/tag/v0.1.21-rc.5";
    let l = Local::new(80, 8, format!("see {url} done\r\n").as_bytes());
    l.term
        .lock()
        .unwrap()
        .resize(
            Size {
                cols: 36,
                rows: 10,
                cell_width: 8,
                cell_height: 16,
            },
            None,
        )
        .unwrap();
    let frame = l.shot();
    let serial = std::cell::Cell::new(0);
    let link = |row, col| {
        serial.set(serial.get() + 1);
        let (_, hit) = selected(run(press(
            &l,
            serial.get(),
            at(frame, row, col),
            true,
            CAPS,
            none(),
        )));
        hit.and_then(|h| h.url)
    };
    assert_eq!(link(0, 4).as_deref(), Some(url));
    assert_eq!(link(1, 0).as_deref(), Some(url));
}

fn point(l: &Local, n: u64, at: VtFrameCell, action: Pointer) -> VtHeld {
    selected(run(pointer(l, n, at, action, CAPS, none()))).0
}
fn copied(l: &Local, h: VtHeld) -> String {
    match run(text(l, 1, h.id, h.revision)).unwrap() {
        VtCopy::Text { text } => text,
        VtCopy::Rejected { reason } => panic!("{reason:?}"),
    }
}

#[test]
fn word_boundaries_use_clusters_and_prefer_the_same_entities_as_hold() {
    use Granularity::Word;
    for (bytes, col, expected) in [
        ("foo_bar-baz.txt", 4, "foo_bar"),
        ("foo_bar-baz.txt", 7, "-"),
        ("foo_bar-baz.txt", 9, "baz"),
        ("a│b", 2, "b"),
        ("e\u{301}lan=ok", 0, "e\u{301}lan"),
        ("語한字テスト end", 3, "語한字テスト"),
        ("x   ", 2, ""),
        (
            "\x1b]8;;https://example.org/\x07two words\x1b]8;;\x07",
            4,
            "two words",
        ),
        (
            "go https://example.org/a-b?q=1 now",
            18,
            "https://example.org/a-b?q=1",
        ),
        ("src/main.rs:42:7", 6, "src/main.rs:42:7"),
    ] {
        let l = Local::new(40, 4, bytes.as_bytes());
        let at = at(l.shot(), 0, col);
        let (_, old) = selected(run(press(&l, 1, at, true, CAPS, none())));
        let (held, hit) = selected(run(pointer(&l, 2, at, Pointer::Start(Word), CAPS, none())));
        assert_eq!(copied(&l, held), expected, "{bytes}");
        if bytes.contains('/') {
            assert_eq!(hit, old);
            assert_eq!(held.kind, Kind::Entity);
            assert_eq!(acted(&l, held, none()).copy_text, expected);
        } else {
            assert_eq!(held.kind, Kind::Range);
        }
    }
}

#[test]
fn word_drag_and_shift_reverse_about_the_original_word() {
    let l = Local::new(40, 4, b"first two three src/file.rs:3");
    let frame = l.shot();
    let first = point(&l, 1, at(frame, 0, 8), Pointer::Start(Granularity::Word));
    let id = first.id;
    assert_eq!(copied(&l, first), "two");
    let right = point(&l, 2, at(frame, 0, 22), Pointer::Drag { id });
    assert_eq!(copied(&l, right), "two three src/file.rs:3");
    assert_eq!(right.revision, first.revision + 1);
    let left = point(&l, 3, at(frame, 0, 3), Pointer::Drag { id });
    assert_eq!(copied(&l, left), "first two");
    let both = point(&l, 4, at(frame, 0, 12), Pointer::Shift { id });
    assert_eq!(copied(&l, both), "two three");
    let reversed = point(&l, 5, at(frame, 0, 8), Pointer::Drag { id });
    assert_eq!(copied(&l, reversed), "two");
}

#[test]
fn character_and_shift_include_both_halves_of_a_wide_anchor() {
    let l = Local::new(20, 4, "abc中文xyz".as_bytes());
    let frame = l.shot();
    let h = point(
        &l,
        1,
        at(frame, 0, 4),
        Pointer::Start(Granularity::Character),
    );
    assert_eq!(copied(&l, h), "中");
    let id = h.id;
    let h = point(&l, 2, at(frame, 0, 1), Pointer::Shift { id });
    assert_eq!(copied(&l, h), "bc中");
    let h = point(&l, 3, at(frame, 0, 5), Pointer::Shift { id });
    assert_eq!(copied(&l, h), "中文");
    let h = point(&l, 4, at(frame, 0, 0), Pointer::Drag { id });
    assert_eq!(copied(&l, h), "abc中");
}

#[test]
fn logical_lines_and_words_cross_history_and_skip_the_wide_wrap_pad() {
    let l = Local::new(8, 4, "old\r\nabcdefg中文  \r\n\r\ntail  \r\nend".as_bytes());
    let frame = l.shot();
    let h = point(&l, 1, at(frame, 0, 1), Pointer::Start(Granularity::Word));
    assert_eq!(copied(&l, h), "abcdefg中文");
    let h = point(&l, 2, at(frame, 0, 5), Pointer::Start(Granularity::Line));
    assert_eq!(copied(&l, h), "abcdefg中文");
    let id = h.id;
    let h = point(&l, 3, at(frame, 2, 1), Pointer::Drag { id });
    assert_eq!(copied(&l, h), "abcdefg中文\n\ntail");
    let h = point(&l, 4, at(frame, 3, 0), Pointer::Shift { id });
    assert_eq!(copied(&l, h), "abcdefg中文\n\ntail\nend");
    let blank = point(&l, 5, at(frame, 1, 6), Pointer::Start(Granularity::Line));
    assert_eq!(copied(&l, blank), "");
    let all = selected(run(select_all(&l, 1, 6))).0;
    assert_eq!(copied(&l, all), "old\nabcdefg中文\n\ntail\nend");
    l.feed(b"\x1b[2;2HX");
    assert!(matches!(
        run(text(&l, 1, all.id, all.revision)),
        Ok(VtCopy::Rejected {
            reason: Reject::Changed
        })
    ));
}

#[test]
fn shift_keeps_the_unit_after_scrolling_and_rejects_unproven_gains() {
    let l = Local::new(20, 4, b"zero one\r\ntwo\r\nthree\r\nfour");
    let h = point(&l, 1, at(l.shot(), 0, 6), Pointer::Start(Granularity::Word));
    let id = h.id;
    l.feed(b"\r\nfive");
    let frame = l.shot();
    let h = point(&l, 2, at(frame, 0, 1), Pointer::Shift { id });
    assert_eq!(copied(&l, h), "one\ntwo");
    l.feed(b"\x1b[2;1HX");
    assert!(matches!(
        run(pointer(
            &l,
            3,
            at(frame, 2, 1),
            Pointer::Drag { id },
            CAPS,
            none()
        )),
        Ok(VtPress::Rejected {
            reason: Reject::Changed
        })
    ));
    assert_eq!(copied(&l, h), "one\ntwo");
    l.feed(b"\x1b[1;1HY");
    assert!(matches!(
        run(pointer(
            &l,
            4,
            at(frame, 3, 1),
            Pointer::Shift { id },
            CAPS,
            none()
        )),
        Ok(VtPress::Rejected {
            reason: Reject::Changed
        })
    ));
}

#[test]
fn new_gesture_wins_during_word_classification() {
    let l = Local::new(20, 4, b"one two");
    let frame = l.shot();
    l.before(vec![
        None,
        Some(Box::new(|t| {
            assert_eq!(t.clear_selection(1, 2), Ok(Outcome::Done(())));
        })),
    ]);
    assert!(matches!(
        run(pointer(
            &l,
            1,
            at(frame, 0, 1),
            Pointer::Start(Granularity::Word),
            CAPS,
            none()
        )),
        Ok(VtPress::Rejected {
            reason: Reject::Superseded
        })
    ));
    assert!(matches!(
        run(select_all(&l, 1, 2)),
        Ok(VtPress::Rejected {
            reason: Reject::Superseded
        })
    ));
}

#[test]
fn shift_click_inside_or_across_a_range_keeps_the_original_unit() {
    let l = Local::new(32, 4, b"one two three four five");
    let f = l.shot();
    let id = point(&l, 1, at(f, 0, 10), Pointer::Start(Granularity::Word)).id;
    let h = point(&l, 2, at(f, 0, 21), Pointer::Drag { id });
    assert_eq!(copied(&l, h), "three four five");
    for (n, col, expected) in [
        (3, 1, "one two three"),
        (4, 5, "two three"),
        (5, 15, "three four"),
        (6, 10, "three"),
    ] {
        let h = point(&l, n, at(f, 0, col), Pointer::Shift { id });
        assert_eq!(copied(&l, h), expected);
    }
}

#[test]
fn dragging_or_shifting_within_an_entity_keeps_its_actions_and_exact_text() {
    for (screen, row, col, expected, action) in [
        (
            "  • https://docs.example.org/guides/reference/cli/pa\r\n    th/to/file",
            1,
            8,
            "https://docs.example.org/guides/reference/cli/path/to/file",
            TextAction::Open,
        ),
        (
            "/src/project/main.rs:42",
            0,
            16,
            "/src/project/main.rs:42",
            TextAction::Preview,
        ),
    ] {
        let l = Local::new(55, 4, screen.as_bytes());
        let frame = l.shot();
        let held = point(&l, 1, at(frame, 0, 6), Pointer::Start(Granularity::Word));
        assert_eq!(held.kind, Kind::Entity);
        let id = held.id;
        for (n, gesture) in [(2, Pointer::Drag { id }), (3, Pointer::Shift { id })] {
            let next = point(&l, n, at(frame, row, col), gesture);
            assert_eq!(next, held);
            assert_eq!(copied(&l, next), expected);
            let hit = acted(&l, next, none());
            assert!(hit.actions.contains(&action));
            assert_eq!(hit.copy_text, expected);
        }
        let extended = point(&l, 4, at(frame, 2, 0), Pointer::Drag { id });
        assert_eq!(extended.kind, Kind::Range);
        assert_eq!(extended.revision, held.revision + 1);
    }
}

#[test]
fn a_full_row_and_a_hard_break_do_not_join_words() {
    let l = Local::new(8, 4, b"abcdefgh\r\nnext");
    let h = point(&l, 1, at(l.shot(), 1, 0), Pointer::Start(Granularity::Word));
    assert_eq!(copied(&l, h), "next");
}

#[test]
fn only_a_wrapped_predecessor_needs_proof_for_line_selection() {
    let l = Local::new(8, 4, b"earlier\r\nstable");
    let frame = l.shot();
    l.feed(b"\x1b[1;1HX");
    let h = point(&l, 1, at(frame, 1, 3), Pointer::Start(Granularity::Line));
    assert_eq!(copied(&l, h), "stable");

    let l = Local::new(8, 4, b"abcdefghijk");
    let frame = l.shot();
    l.feed(b"\x1b[1;1HX");
    assert!(matches!(
        run(pointer(
            &l,
            1,
            at(frame, 1, 1),
            Pointer::Start(Granularity::Line),
            CAPS,
            none()
        )),
        Ok(VtPress::Rejected {
            reason: Reject::Changed
        })
    ));
}

#[test]
fn repeated_pointer_samples_revalidate_on_both_turns() {
    let l = Local::new(24, 4, b"alpha beta\r\nnext");
    let f = l.shot();
    let change = |row: u8| -> Option<Step> {
        Some(Box::new(move |t| {
            t.feed(format!("\x1b[{row};1HX").as_bytes()).unwrap();
        }))
    };
    l.before(vec![None, change(4)]);
    let h = point(&l, 1, at(f, 0, 0), Pointer::Start(Granularity::Word));
    assert_eq!(copied(&l, h), "alpha");
    let f = l.shot();
    l.before(vec![None, change(3), None, change(2)]);
    assert!(matches!(
        run(pointer(
            &l,
            2,
            at(f, 0, 7),
            Pointer::Drag { id: h.id },
            CAPS,
            none()
        )),
        Ok(VtPress::Rejected {
            reason: Reject::Changed
        })
    ));
    assert_eq!(copied(&l, h), "alpha");
}

#[test]
fn logical_line_is_not_limited_to_the_recognition_window() {
    let long = "word".repeat(300);
    let l = Local::new(4, 4, long.as_bytes());
    let frame = l.shot();
    let h = point(&l, 1, at(frame, 1, 2), Pointer::Start(Granularity::Line));
    assert_eq!(copied(&l, h), long);
    let all = selected(run(select_all(&l, 1, 2))).0;
    assert_eq!(copied(&l, all), long);
    let word = point(&l, 3, at(frame, 1, 2), Pointer::Start(Granularity::Word));
    assert_eq!(copied(&l, word), long);
    let all = selected(run(select_all(&l, 1, 4))).0;
    l.feed(b"\x1b[?1049h\x1b[Hnew");
    assert!(matches!(
        run(text(&l, 1, all.id, all.revision)),
        Ok(VtCopy::Rejected { .. })
    ));
    assert!(matches!(
        run(select_all(&l, 1, 5)),
        Ok(VtPress::Rejected {
            reason: Reject::Gone
        })
    ));
    l.shot();
    let alt = selected(run(select_all(&l, 1, 6))).0;
    assert_eq!(copied(&l, alt), "new\n\n\n");
}

#[test]
fn direct_link_uses_proven_spans_without_replacing_the_selection() {
    let url = "https://example.org/中文?a=1&b=2#end";
    let l = Local::new(24, 4, format!("go {url}。 next").as_bytes());
    let f = l.shot();
    let (held, _) = selected(run(pointer(
        &l,
        1,
        at(f, 0, 0),
        Pointer::Start(Granularity::Word),
        CAPS,
        none(),
    )));
    for cell in [at(f, 0, 4), at(f, 1, 4)] {
        let link = run(link_at(&l, cell)).unwrap().unwrap();
        assert_eq!(link.url, url);
        assert!(link.opens);
        assert_eq!(
            link.spans,
            [
                Span {
                    row: 0,
                    start: 3,
                    end: 23
                },
                Span {
                    row: 1,
                    start: 0,
                    end: 16
                }
            ]
        );
    }
    assert!(run(link_at(&l, at(f, 0, 1))).unwrap().is_none());
    assert_eq!(copied(&l, held), "go");

    // A rewrite between sampling and launching must invalidate the action.
    l.before(vec![
        None,
        Some(Box::new(|t| {
            t.feed(b"\x1b[1;9H!").unwrap();
        })),
    ]);
    assert!(run(link_at(&l, at(f, 0, 4))).unwrap().is_none());
}

#[test]
fn direct_link_respects_explicit_target_and_open_policy() {
    for (target, opens) in [
        ("https://example.org/?x=1&y=2#here", true),
        ("http://example.org", true),
        ("https://localhost:8080/", false),
        ("file:///tmp/a", false),
        ("https://example.org/\u{202e}text", false),
    ] {
        let label = format!("\x1b]8;;{target}\x07two words\x1b]8;;\x07");
        let l = Local::new(40, 4, label.as_bytes());
        let link = run(link_at(&l, at(l.shot(), 0, 2))).unwrap();
        assert_eq!(link.as_ref().is_some_and(|l| l.opens), opens);
        // An address that cannot be reached from here can still be copied.
        if opens || target.contains("localhost") {
            assert_eq!(link.unwrap().url, target);
        }
    }
}

#[test]
fn pointer_paths_keep_drive_letters_and_shares_without_authorizing_preview() {
    for path in [
        r"C:\code\src\main.rs:7",
        r"\\server\share\文件.txt",
        r"D:\a b\test.txt",
    ] {
        let line = format!("see \"{path}\" here");
        let l = Local::new(20, 4, line.as_bytes());
        let pos = at(l.shot(), 0, 9);
        let (_, old) = selected(run(press(&l, 1, pos, true, CAPS, none())));
        assert!(old.is_none_or(|h| h.path.is_none()));
        let (held, _) = selected(run(pointer(
            &l,
            2,
            pos,
            Pointer::Start(Granularity::Word),
            CAPS,
            none(),
        )));
        assert_eq!(copied(&l, held), path);
        assert_eq!(acted(&l, held, none()).actions, [TextAction::Copy]);
    }
}
