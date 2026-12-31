// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

// Debug reset counters belong to a view. The renderer can see the next
// binding without an intervening blank frame when the switch is coalesced.
pub(crate) fn injected(previous: Option<(u64, u64)>, view: u64, device: u64) -> bool {
    device == u64::MAX || previous.is_some_and(|(id, old)| id == view && old != device)
}

#[test]
fn a_reset_does_not_follow_the_session_into_the_preview() {
    let preview = i64::MAX as u64;
    assert!(injected(Some((2, 0)), 2, 1));
    assert!(!injected(Some((2, 1)), preview, 0));
    assert!(!injected(Some((preview, 0)), 2, 1));
    assert!(!injected(Some((2, 1)), 2, 1));
    assert!(injected(None, 2, u64::MAX));
}
