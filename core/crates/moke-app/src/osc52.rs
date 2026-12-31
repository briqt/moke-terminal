// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A one-way write, bound to both the source terminal and the lifetime
//! of the platform clipboard sample. Never read back a desktop clipboard.
use moke_kernel::session::Session;
use moke_vt::engine::{EngineEffect, EngineEvent};

pub struct Write<'a, T> {
    text: &'a str,
    session: String,
    epoch: i64,
    sample: T,
}

impl<'a, T> Write<'a, T> {
    pub fn sample(events: &'a [EngineEvent], sample: impl FnOnce() -> Option<T>) -> Option<Self> {
        let (text, session, epoch) = events.iter().rev().find_map(|e| match &e.effect {
            EngineEffect::Clipboard {
                text,
                session_id,
                visibility_epoch,
            } => Some((text, session_id, visibility_epoch)),
            _ => None,
        })?;
        Some(Self {
            text,
            session: session.clone(),
            epoch: *epoch,
            sample: sample()?,
        })
    }

    pub async fn current(self, source: &Session) -> Option<(&'a str, T)> {
        let Self {
            text,
            session,
            epoch,
            sample,
        } = self;
        source
            .turn(move |d| {
                d.terminal()
                    .clipboard_current(&session, epoch, true)
                    .unwrap_or(false)
            })
            .await
            .ok()?
            .then_some((text, sample))
    }
}
