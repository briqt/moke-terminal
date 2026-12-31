// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[derive(Default)]
struct Fixture {
    clipboard: Clipboard,
    window: Arc<AtomicBool>,
    session: Arc<()>,
}

impl Fixture {
    fn offer(&self, text: &str, sequence: u32) -> Option<Writer<'_>> {
        self.clipboard.offer(
            self.clipboard.sample(|| sequence)?,
            1,
            text,
            self.window.clone(),
            Arc::downgrade(&self.session),
        )
    }
}

#[test]
fn adjacent_copies_follow_the_owners_sequence_even_across_the_session_check() {
    let f = Fixture::default();
    let mut first = f.offer("first", 7).unwrap();
    assert!(first.begin(7));
    assert!(f.offer("second", 8).is_none());
    assert!(first.advance(Some(12)));
    assert_eq!(first.text(), "second");
    assert!(first.current(12));
    assert!(!first.current(7));
    assert!(first.begin(12));
    let sample = f.clipboard.sample(|| 12).unwrap();
    assert!(!first.advance(Some(17)));
    let last = f
        .clipboard
        .offer(
            sample,
            1,
            "third",
            f.window.clone(),
            Arc::downgrade(&f.session),
        )
        .unwrap();
    assert!(last.current(17));
}

#[test]
fn only_the_latest_waits_and_a_failed_write_does_not_lose_it() {
    let f = Fixture::default();
    for outcome in [Some(12), None] {
        let mut writer = f.offer("first", 7).unwrap();
        assert!(f.offer("second", 7).is_none());
        assert!(f.offer("third", 7).is_none());
        assert!(writer.begin(7));
        assert!(writer.advance(outcome));
        assert_eq!(writer.text(), "third");
        assert!(writer.current(outcome.unwrap_or(7)));
        assert!(!writer.advance(None));
    }
    let mut busy = f.offer("busy", 7).unwrap();
    assert!(f.offer("next", 7).is_none());
    assert!(busy.advance(None));
    assert_eq!(busy.text(), "next");
    drop(busy);
    assert!(f.offer("new", 8).is_some());
}

#[test]
fn a_pending_program_write_yields_to_user_operations_and_new_clipboard_content() {
    let f = Fixture::default();
    assert!(f.offer("unknown", 0).is_none());
    let mut first = f.offer("first", 7).unwrap();
    assert!(first.current(7));
    assert!(first.begin(7));
    assert!(f.offer("pending", 7).is_none());
    let sampled = f.clipboard.sample(|| 7).unwrap();
    let user = f
        .clipboard
        .user()
        .expect("program must not reserve the user's slot");
    assert!(f.clipboard.user().is_none());
    assert!(f.offer("during user copy", 7).is_none());
    assert!(!first.current(7));
    drop(user);
    assert!(!first.current(7));
    assert!(!first.advance(Some(9)));
    assert!(
        f.clipboard
            .offer(
                sampled,
                1,
                "late",
                f.window.clone(),
                Arc::downgrade(&f.session)
            )
            .is_none()
    );
    let mut next = f.offer("other", 9).unwrap();
    assert!(f.offer("pending", 9).is_none());
    assert!(next.begin(9));
    assert!(next.advance(Some(11)));
    assert!(!next.current(12));
    assert!(!next.begin(12));

    // Another application copied after our first write, before the
    // pending one could take ownership. The old sequence must not advance.
    drop(next);
    let mut first = f.offer("first", 12).unwrap();
    assert!(f.offer("pending", 12).is_none());
    assert!(first.begin(12));
    assert!(first.advance(None));
    assert!(!first.current(14));
}

#[test]
fn losing_the_window_or_session_invalidates_waiting_writes() {
    for close in [false, true] {
        let mut f = Fixture::default();
        let mut writer = f
            .clipboard
            .offer(
                f.clipboard.sample(|| 7).unwrap(),
                1,
                "first",
                f.window.clone(),
                Arc::downgrade(&f.session),
            )
            .unwrap();
        assert!(f.offer("waiting", 7).is_none());
        if close {
            f.session = Arc::new(());
        } else {
            f.window.store(true, Ordering::Release);
            f.window = Arc::new(AtomicBool::new(false));
        }
        assert!(!writer.current(7));
        f.clipboard.discard_revoked();
        assert!(!writer.advance(None));
        assert!(f.offer("visible again", 7).unwrap().current(7));
    }
}
