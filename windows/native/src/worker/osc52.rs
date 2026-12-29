// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_vt::engine::{EngineEffect, EngineEvent};

pub(super) struct Write<'a> {
    text: &'a str,
    session: String,
    epoch: i64,
    #[cfg(not(test))]
    sample: moke_desktop::paste::Sample,
    #[cfg(test)]
    sequence: u32,
}

pub(super) fn sample(events: &[EngineEvent]) -> Option<Write<'_>> {
    let (text, session, epoch) = events.iter().rev().find_map(|e| match &e.effect {
        EngineEffect::Clipboard {
            text,
            session_id,
            visibility_epoch,
        } => Some((text, session_id, visibility_epoch)),
        _ => None,
    })?;
    Some(Write {
        text,
        session: session.clone(),
        epoch: *epoch,
        #[cfg(not(test))]
        sample: crate::clipboard::sample()?,
        #[cfg(test)]
        sequence: crate::clipboard_sequence(),
    })
}

impl View {
    // The kernel already discarded reads, oversized requests and sequences
    // spanning different visibility epochs. Never carry a write into a retry.
    pub(super) async fn program_copy(&self, write: Option<Write<'_>>) {
        let Some(Write {
            text,
            session,
            epoch,
            #[cfg(not(test))]
            sample,
            #[cfg(test)]
            sequence,
        }) = write
        else {
            return;
        };
        let Some(shell) = self
            .shell
            .as_ref()
            .filter(|_| self.on_show && self.expires.is_none())
        else {
            return;
        };
        let current = shell
            .session
            .turn(move |d| {
                d.terminal()
                    .clipboard_current(&session, epoch, true)
                    .unwrap_or(false)
            })
            .await
            .unwrap_or(false);
        if !current || self.cancelled() || self.shared.events.closing.load(Ordering::Acquire) {
            return;
        }
        let cancel = self.window_lease.clone();
        #[cfg(not(test))]
        crate::clipboard::offer(
            self.window,
            text,
            cancel,
            Arc::downgrade(&shell.visibility_owner),
            sample,
        );
        #[cfg(test)]
        if sequence != 0
            && sequence == crate::clipboard_sequence()
            && !cancel.load(Ordering::Acquire)
        {
            let _ = exchange(self.window, Some(text.to_owned()), cancel, 0, None).await;
        }
    }
}
