// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_vt::engine::{EngineEffect, EngineEvent};

impl View {
    // The kernel already discarded reads, oversized requests and sequences
    // spanning different visibility epochs. Never carry a write into a retry.
    pub(super) async fn program_copy(&self, events: &[EngineEvent]) {
        let Some(shell) = self
            .shell
            .as_ref()
            .filter(|_| self.on_show && self.expires.is_none())
        else {
            return;
        };
        let Some((text, session, epoch)) = events.iter().rev().find_map(|e| match &e.effect {
            EngineEffect::Clipboard {
                text,
                session_id,
                visibility_epoch,
            } => Some((text, session_id.clone(), *visibility_epoch)),
            _ => None,
        }) else {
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
        let cancel = if self.focus {
            self.revoked.clone()
        } else {
            Default::default()
        };
        #[cfg(not(test))]
        crate::clipboard::offer(
            self.window,
            text.clone(),
            cancel,
            Arc::downgrade(&shell.visibility_owner),
        );
        #[cfg(test)]
        let _ = exchange(self.window, Some(text.clone()), cancel, 0, None).await;
    }
}
