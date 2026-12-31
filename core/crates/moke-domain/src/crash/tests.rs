// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn cooldown_suppresses_only_consecutive_failures() {
    for (times, show) in [
        (&[20_000, 10_000][..], true),
        (&[20_000, 10_000, 0], false),
        (&[20_001, 10_000, 0], true),
        (&[20_000, 10_001, 0], true),
    ] {
        assert_eq!(allow_notice(times), show);
    }
}
