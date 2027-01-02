// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::CheckpointState as State;
use moke_kernel::{
    files::{
        queue::{Command, Own, Row, Storage},
        transfer::Transfers,
    },
    platform::{HostAnswer, HostRequest},
};

impl Desktop {
    /// Register once before accepting pages and before restoring downloads.
    pub fn start_files<F>(
        &mut self,
        root: OperationId,
        own: impl Into<Own>,
        answer: impl Fn(u64, HostRequest, u64) -> F + Send + Sync + 'static,
    ) -> Option<Arc<Transfers>>
    where
        F: Future<Output = HostAnswer> + Send + 'static,
    {
        if self.transfers.is_some()
            || root.instance != self.port.instance()
            || !(1..1 << 63).contains(&root.serial)
        {
            return None;
        }
        self.control.file_host(answer);
        let transfers = Transfers::start(&self.kernel, root, own)?;
        self.transfers = Some(transfers.clone());
        Some(transfers)
    }

    /// Run after withdrawing admission and confirming exit, before closing
    /// sessions or the catalog. Failure to save must never hold exit forever.
    pub async fn finish_files(&self) -> bool {
        let Some(queue) = &self.transfers else {
            return true;
        };
        let pages = self.files.pages();
        for &page in &pages {
            self.files_cancel(page);
        }
        self.files.command(queue.run, Command::Interrupt);
        for page in pages {
            while self.files.lookup(page).is_some() && !self.files_drain(page).await {
                tokio::task::yield_now().await;
            }
        }
        let mut changes = self.files.changes();
        let mut asked = false;
        let saved = loop {
            changes.borrow_and_update();
            let Some(status) = self.files.transfer_status(queue.run) else {
                break true;
            };
            if status.draining.is_empty() && !status.snapshot.rows.iter().any(|r| r.active()) {
                if status.checkpointed {
                    break true;
                }
                // Nothing changes from here on, so the next attempt is the last one.
                // Reading can bring back the question for a key. That is worth it only
                // for downloads that would be lost.
                let lost =
                    |r: &Row| !r.upload && !matches!(r.state, State::Done | State::Cancelled);
                let worth = match status.snapshot.storage {
                    Storage::Loading => false,
                    Storage::ReadFailed => status.snapshot.rows.iter().any(lost),
                    Storage::Ready(_) | Storage::Pending { .. } => true,
                };
                if worth && !asked {
                    asked = true;
                    self.files.command(queue.run, Command::RetryStorage);
                    continue;
                }
                if status.failed {
                    break false;
                }
            }
            if changes.changed().await.is_err() {
                break false;
            }
        };
        queue.stop().await;
        saved
    }
}

#[cfg(all(test, unix))]
#[path = "files_tests.rs"]
mod tests;
