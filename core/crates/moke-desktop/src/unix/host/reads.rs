// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reserve a position in the pane's normal input queue before asking a
//! clipboard provider. Success releases later input in order. Failure drops
//! it, including an Enter that might otherwise submit a partial command.
use super::content::{Attachment, Content};
use super::*;

pub enum ClipboardData {
    Text(InputText),
    Files(Vec<String>),
    Picture(Box<dyn FnOnce() -> Result<Vec<u8>> + Send>),
}

const WAIT: Duration = Duration::from_secs(8);

impl<W: Wake + Send + Sync + 'static> Host<W> {
    pub fn begin_read(&self, focus: Focus, id: u64) -> i32 {
        if id == 0 || focus.view == 0 {
            return INVALID;
        }
        let (tx, rx) = oneshot::channel();
        let mut reads = self.shared.reads.lock().unwrap();
        reads.retain(|_, r| !r.is_closed());
        if reads.len() >= 32 || reads.contains_key(&id) {
            return BUSY;
        }
        let status = self.post(Work::Read(
            focus,
            self.shared.paste(focus),
            rx,
            Instant::now() + WAIT,
        ));
        if status == OK {
            reads.insert(id, tx);
        }
        status
    }

    pub fn finish_read(&self, id: u64, result: Result<ClipboardData>) {
        if let Some(tx) = self.shared.reads.lock().unwrap().remove(&id) {
            let _ = tx.send(result);
        }
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn await_clipboard(
        &mut self,
        f: Focus,
        cancel: Flag,
        rx: oneshot::Receiver<Result<ClipboardData>>,
        due: Instant,
    ) -> Result<()> {
        self.target(f)?;
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        let p = self.panes.get_mut(&f.view).ok_or("stale")?;
        p.transfer = Some(paste::Transfer::new(f, cancel.clone()));
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let loaded = match tokio::time::timeout_at(due, rx).await {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => Err("paste.clipboard"),
                Err(_) => Err("paste.timeout"),
            };
            let _ = tx.send(Work::Loaded(f, cancel, loaded)).await;
        });
        Ok(())
    }

    pub(super) async fn loaded(&mut self, f: Focus, cancel: Flag, result: Result<ClipboardData>) {
        let Some(p) = self.panes.get_mut(&f.view) else {
            return;
        };
        if p.transfer(&cancel).is_none() {
            return;
        }
        p.transfer = None;
        let early = std::mem::take(&mut p.early);
        if cancel.load(Ordering::Acquire) || self.target(f).is_err() {
            return;
        }
        let sent = match result {
            Err(e) => Err(e),
            Ok(ClipboardData::Text(text)) if text.is_empty() => Err("no_text"),
            Ok(ClipboardData::Text(text)) if text.len() > 1024 * 1024 => Err("paste.too_large"),
            Ok(ClipboardData::Text(text)) if f.question != 0 => {
                self.write(f, None, Some(text)).await
            }
            Ok(ClipboardData::Text(text)) => self.paste(f, Content::Text(text), cancel),
            Ok(_) if f.question != 0 => Err("no_text"),
            Ok(ClipboardData::Files(paths)) => self.attachment(f, Attachment::Files(paths)).await,
            Ok(ClipboardData::Picture(encode)) => {
                self.attachment(f, Attachment::Picture(encode)).await
            }
        };
        if let Err(e) = sent {
            if !matches!(e, "cancelled" | "no_text" | "stale") {
                self.shared.events.notify(f.view, "error", json!(e));
            }
            return;
        }
        for work in early {
            self.typed(work).await;
        }
    }
}
