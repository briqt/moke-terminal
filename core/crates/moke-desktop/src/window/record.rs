// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::Window;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::watch;

/// Odd epochs mean the system is ending the session. A cancelled shutdown
/// must not revive a write queued before or during the shutdown.
#[derive(Clone, Default)]
pub struct Fence(Arc<AtomicU64>);

impl Fence {
    pub fn ending(&self, ending: bool) {
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                ((n & 1 != 0) != ending).then(|| n.wrapping_add(1))
            });
    }
    fn allows(&self, epoch: u64) -> bool {
        epoch & 1 == 0 && self.0.load(Ordering::Acquire) == epoch
    }
}

/// A single writer owns the last file version. While it is busy only the
/// latest complete replacement needs to survive. Closing drains that value.
pub struct Recorder {
    tx: watch::Sender<Option<(u64, Window)>>,
    worker: tokio::task::JoinHandle<()>,
    fence: Fence,
}

impl Recorder {
    pub fn new(
        fence: Fence,
        mut save: impl FnMut(&[u8], &dyn Fn() -> bool) -> std::io::Result<()> + Send + 'static,
        warn: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, mut rx) = watch::channel::<Option<(u64, Window)>>(None);
        let gate = fence.clone();
        let worker = tokio::spawn(async move {
            let mut warned = false;
            while rx.changed().await.is_ok() {
                let Some((epoch, snapshot)) = rx.borrow_and_update().clone() else {
                    continue;
                };
                if !gate.allows(epoch) {
                    continue;
                }
                let guard = gate.clone();
                let job = tokio::task::spawn_blocking(move || {
                    let ok = snapshot
                        .encode()
                        .is_ok_and(|bytes| save(&bytes, &|| guard.allows(epoch)).is_ok());
                    (save, ok)
                })
                .await;
                let Ok((writer, ok)) = job else {
                    warn();
                    break;
                };
                save = writer;
                if !ok && !warned {
                    warn();
                }
                warned = !ok;
            }
        });
        Self { tx, worker, fence }
    }
    pub fn record(&self, snapshot: Window) {
        let epoch = self.fence.0.load(Ordering::Acquire);
        if epoch & 1 != 0 {
            return;
        }
        self.tx.send_if_modified(|last| {
            if last
                .as_ref()
                .is_some_and(|(prior, old)| *prior == epoch && old == &snapshot)
            {
                return false;
            }
            *last = Some((epoch, snapshot));
            true
        });
    }
    pub async fn finish(self) {
        drop(self.tx);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), self.worker).await;
    }
}
