// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) fn run(op: Operation, work: &Work) -> Result<()> {
    match op {
        Operation::Roots => work.emit(Update::Roots(vec!["/".into()])),
        _ => Err(Error::Unsupported),
    }
}
