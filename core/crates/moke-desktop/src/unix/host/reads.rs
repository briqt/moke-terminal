// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reserve a position in the pane's normal input queue before asking a
//! clipboard provider. Only inline delivery releases later input in order.
//! An orphaned Enter might otherwise submit a partial command.
use super::content::{Attachment, Content};
use super::*;
use crate::transfer::Delivery;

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
        let mut early = std::mem::take(&mut p.early);
        if cancel.load(Ordering::Acquire) || self.target(f).is_err() {
            return;
        }
        let sent = match result {
            Err(e) => Err(e),
            Ok(ClipboardData::Text(text)) if text.is_empty() => Err("no_text"),
            Ok(ClipboardData::Text(text)) if text.len() > 1024 * 1024 => Err("paste.too_large"),
            Ok(ClipboardData::Text(text)) if f.question != 0 => self
                .write(f, None, Some(text))
                .await
                .map(|()| Delivery::Inline),
            Ok(ClipboardData::Text(text)) => self
                .paste(f, Content::Text(text), cancel)
                .map(|()| Delivery::Inline),
            Ok(_) if f.question != 0 => Err("no_text"),
            Ok(ClipboardData::Files(paths)) => self.attachment(f, Attachment::Files(paths)).await,
            Ok(ClipboardData::Picture(encode)) => {
                self.attachment(f, Attachment::Picture(encode)).await
            }
        };
        if let Err(e) = sent.map(|delivery| delivery.filter_queued(&mut early)) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unix::host::choices::tests::{alone, open};

    fn queued_return(data: ClipboardData) {
        alone(async |w| {
            // A local PTY with a saved login exercises the remote input route
            // without needing a server or a system clipboard.
            open(w, 1).await;
            let d = w.desktop;
            let saved = json!({"address":"example.org","user":"dev","tmux":false});
            let card = d
                .catalog
                .save(&saved, &AtomicBool::new(false))
                .await
                .unwrap();
            let host = d.catalog.resolve(&card).await.unwrap();
            let link = d.sessions.first(host.clone()).await.unwrap();
            let pane = w.panes.get_mut(&1).unwrap();
            let f = Focus {
                view: 1,
                binding: 1,
                attempt: pane.attempt,
                question: 0,
            };
            let login = Login::new(
                d.port.clone(),
                host,
                f.attempt,
                d.catalog.clone(),
                Flag::default(),
                |_, _| {},
            );
            pane.remote = Some((login, link));
            w.active = f;
            pane.show(true, f.binding, w.size).await;
            pane.publish(&w.shared.events);
            while w.shared.events.poll(&mut [0; 4096], &mut 0) == OK {}
            let session = w.target(f).unwrap().session.clone();
            let before = session.place().await.unwrap();
            let (tx, mut rx) = mpsc::channel(8);
            w.tx = tx.clone();
            let client = Host {
                tx,
                shared: w.shared.clone(),
                worker: None,
            };
            assert_eq!(client.begin_read(f, 1), OK);
            let enter = VtInput::Physical {
                key: "ENTER".into(),
                modifiers: 0,
            };
            assert_eq!(client.key(f, enter), OK);
            w.handle(rx.try_recv().unwrap()).await;
            w.handle(rx.try_recv().unwrap()).await;
            assert_eq!(w.panes[&1].early.len(), 1);
            client.finish_read(1, Ok(data));
            let loaded = tokio::time::timeout(WAIT, rx.recv())
                .await
                .unwrap()
                .unwrap();
            w.handle(loaded).await;
            assert!(w.uploads.contains_key(&1));
            assert!(w.panes[&1].early.is_empty());
            assert_eq!(session.place().await, Some(before));
        });
    }

    #[test]
    fn remote_files_discard_queued_return() {
        queued_return(ClipboardData::Files(vec![
            std::env::current_exe().unwrap().to_str().unwrap().into(),
        ]));
    }

    #[test]
    fn remote_image_discards_queued_return() {
        queued_return(ClipboardData::Picture(Box::new(|| {
            Ok(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01".to_vec())
        })));
    }
}
