// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{pin::Pin, time::Duration};

pub(super) struct Transfer {
    id: u64,
    pub(super) keep_selection: bool,
    pub(super) cancel: Arc<AtomicBool>,
    selection: Option<(Mark, Mark)>,
    bracket: Arc<AtomicBool>,
    pub(super) task: Pin<Box<dyn Future<Output = Result<()>>>>,
}

impl View {
    pub(super) async fn start_transfer(
        &mut self,
        copy: bool,
        id: u64,
        cancel: Arc<AtomicBool>,
    ) -> Result<()> {
        if self.transfer.is_some() {
            return Err("busy");
        }
        let selection = if copy {
            Some(self.anchor.zip(self.end).ok_or("changed")?)
        } else {
            None
        };
        let shell = self.shell.as_ref().ok_or("closed")?;
        let text = if copy {
            Some(shell.selected(self.held.ok_or("changed")?).await?)
        } else {
            None
        };
        let window = self.window;
        let bracket = Arc::new(AtomicBool::new(false));
        let open = bracket.clone();
        let work = shell.paste_target();
        let flag = cancel.clone();
        let task = Box::pin(async move {
            let value =
                tokio::time::timeout(Duration::from_secs(2), exchange(window, text, flag.clone()))
                    .await
                    .map_err(|_| "clipboard")??;
            if !copy && !value.is_empty() {
                work.send(value, flag, open).await?;
            }
            Ok(())
        });
        self.transfer = Some(Transfer {
            keep_selection: false,
            id,
            cancel,
            selection,
            bracket,
            task,
        });
        Ok(())
    }
    pub(super) async fn finish_transfer(&mut self, mut result: Result<()>) {
        let Some(t) = self.transfer.take() else {
            return;
        };
        t.cancel.store(true, Ordering::Release);
        drop(t.task);
        if t.selection.is_none()
            && result != Err("closed")
            && let Some(s) = &self.shell
            && let Err(code) = s.end_paste(t.bracket).await
        {
            result = Err(code);
        }
        if result.is_ok()
            && !t.keep_selection
            && (t.selection.is_none() || t.selection == self.anchor.zip(self.end))
        {
            if t.selection.is_none() {
                self.typed = true;
            }
            self.select(false);
            self.paint();
        }
        if t.id != 0 {
            self.shared.events.finish(t.id, result)
        } else if let Err(code) = result
            && !matches!(code, "closed" | "cancelled")
        {
            self.error(code)
        }
    }
    pub(super) fn pasting(&self) -> bool {
        self.transfer
            .as_ref()
            .is_some_and(|t| t.selection.is_none())
    }
}
#[cfg(test)]
pub(super) async fn next(transfer: &mut Option<Transfer>) -> Result<()> {
    match transfer {
        Some(t) if t.cancel.load(Ordering::Acquire) => Err("cancelled"),
        Some(t) => t.task.as_mut().await,
        None => std::future::pending().await,
    }
}
