// Copyright (C) 2026 郑州墨客智能科技有限公司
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
        let p = self.panes.get_mut(&f.view).ok_or("stale")?;
        p.transfer = Some(paste::Transfer::new(f, cancel.clone()));
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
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
        if !p.completing(&cancel) {
            return;
        }
        p.transfer = None;
        let epoch = p.window_epoch;
        let early = std::mem::take(&mut p.early);
        if self.target(f).is_err() {
            return;
        }
        let sent = match result {
            Err(e) => Err(e),
            Ok(ClipboardData::Text(text)) if text.is_empty() => Err("no_text"),
            Ok(ClipboardData::Text(text)) if text.len() > 1024 * 1024 => Err("paste.too_large"),
            Ok(ClipboardData::Text(text)) if f.question != 0 => {
                self.write(f, None, Some(text)).await
            }
            Ok(ClipboardData::Text(text)) => self
                .paste(f, Content::Text(text), cancel)
                .map(|()| Delivery::Inline),
            Ok(_) if f.question != 0 => Err("no_text"),
            Ok(ClipboardData::Files(paths)) => self.attachment(f, Attachment::Files(paths)).await,
            Ok(ClipboardData::Picture(encode)) => {
                self.attachment(f, Attachment::Picture(encode)).await
            }
        };
        if !matches!(sent, Ok(Delivery::Inline)) {
            self.discard_queued(f);
        }
        if let Err(e) = sent
            && !matches!(e, "cancelled" | "no_text" | "stale")
        {
            self.shared.events.notify(f.view, "error", json!(e));
        }
        self.replay(epoch, sent, early).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unix::host::choices::tests::{alone, open};

    #[test]
    fn a_completion_ahead_of_check_cannot_replay_an_earlier_activation() {
        let mut replayed = vec![];
        for loaded in [true, false] {
            for back in [false, true] {
                alone(async |w| {
                    tokio::time::timeout(WAIT, async {
                        open(w, 1).await;
                        let (tx, mut rx) = mpsc::channel(8);
                        w.tx = tx.clone();
                        let client = Host {
                            tx,
                            shared: w.shared.clone(),
                            worker: None,
                        };
                        let pane = w.panes.get_mut(&1).unwrap();
                        let f = Focus {
                            view: 1,
                            binding: 1,
                            attempt: pane.attempt,
                            question: 0,
                        };
                        w.active = f;
                        client.activity(1, 1, false);
                        assert!(matches!(rx.try_recv(), Ok(Work::Check)));
                        pane.foreground_window(w.shared).await;
                        pane.show(true, f.binding, w.size).await;
                        let session = pane.session.clone();
                        let before = session.place().await.unwrap();
                        let flag = Flag::default();
                        pane.transfer = Some(paste::Transfer::new(f, flag.clone()));
                        assert_eq!(client.text(f, "queued", false), OK);
                        assert_eq!(client.begin_read(f, 2), OK);
                        w.handle(rx.try_recv().unwrap()).await;
                        w.handle(rx.try_recv().unwrap()).await;
                        assert_eq!(w.panes[&1].early.len(), 2);

                        let done = if loaded {
                            Work::Loaded(f, flag, Err("no_text"))
                        } else {
                            Work::Pasted(f, flag, Ok(()))
                        };
                        assert_eq!(client.post(done), OK);
                        client.activity(0, 1, false);
                        if back {
                            client.activity(2, 1, false);
                        }
                        // The UI has already changed focus, but its Check is
                        // still behind the completion in the worker queue.
                        w.handle(rx.try_recv().unwrap()).await;
                        assert!(matches!(rx.try_recv(), Ok(Work::Check)));
                        if w.panes[&1].transfer.is_some() || session.place().await != Some(before) {
                            replayed.push((if loaded { "loaded" } else { "pasted" }, back));
                        }
                    })
                    .await
                    .unwrap();
                });
            }
        }
        assert!(
            replayed.is_empty(),
            "replayed after blur (completion, back): {replayed:?}"
        );
    }

    #[test]
    fn a_failed_read_does_not_submit_a_login_answer_or_lose_the_next_paste() {
        answer_after_read(true);
    }

    #[test]
    fn a_pasted_answer_consumes_the_queued_return_silently() {
        answer_after_read(false);
    }

    fn answer_after_read(failed: bool) {
        use moke_kernel::{control::OperationId, session::Membership};
        use moke_ssh::{
            Hop,
            hooks::{AsyncHooks, Question},
        };

        alone(async |w| {
            tokio::time::timeout(WAIT, async {
                open(w, 1).await;
                let port = &w.desktop.port;
                let owner = OperationId {
                    instance: port.instance(),
                    serial: 2,
                };
                let seed = crate::session::seed("login".into(), w.size, w.colors().0.table());
                let (ready, shown) = oneshot::channel();
                let (send, heard) = oneshot::channel();
                let connector: moke_kernel::session::Connector = Box::new(move |opening| {
                    Box::pin(async move {
                        shown.await.unwrap();
                        let question = Question {
                            lead: String::new(),
                            prompt: "Code".into(),
                            echo: false,
                        };
                        let answer = opening.platform.ask_user(Hop::Target, question).await;
                        let _ = send.send(answer);
                        Err(moke_ssh::SshError::Cancelled.into())
                    })
                });
                port.open_session(owner, seed, Membership::Absent, connector)
                    .await
                    .unwrap();
                let pane = w.panes.get_mut(&1).unwrap();
                let original = std::mem::replace(
                    &mut pane.session,
                    port.session(owner).await.unwrap().unwrap(),
                );
                pane.show(true, 1, w.size).await;
                ready.send(()).unwrap();
                let mut through = 0;
                loop {
                    let snap = pane.session.next(through).await.unwrap();
                    if snap.stage == Stage::Asking {
                        pane.stage = snap.stage;
                        pane.question = snap.question;
                        break;
                    }
                    through = snap.through;
                }
                let f = Focus {
                    view: 1,
                    binding: 1,
                    attempt: pane.attempt,
                    question: pane.question,
                };
                w.active = f;
                let flag = Flag::default();
                pane.transfer = Some(paste::Transfer::new(f, flag.clone()));
                pane.early.push(Work::Key(
                    f,
                    VtInput::Physical {
                        key: "ENTER".into(),
                        modifiers: 0,
                    },
                    0,
                ));
                let text = "next\nextra".to_owned().into();
                let first = if failed {
                    pane.early
                        .push(Work::Text(f, text, Some(Flag::default()), 0));
                    ClipboardData::Files(vec![])
                } else {
                    ClipboardData::Text(text)
                };
                let (send, read) = oneshot::channel();
                pane.early
                    .push(Work::Read(f, Flag::default(), read, Instant::now() + WAIT));
                w.loaded(f, flag, Ok(first)).await;
                assert!(send.is_closed(), "requested another clipboard answer");
                let (mut bytes, mut n) = (vec![0; 1 << 16], 0);
                while w.shared.events.poll(&mut bytes, &mut n) == OK {
                    let event: Value = serde_json::from_slice(&bytes[..n]).unwrap();
                    assert_ne!(event["event"], "error", "{}", event["code"]);
                }
                let answer = tokio::time::timeout(Duration::from_secs(2), heard)
                    .await
                    .expect("lost the answer");
                assert_eq!(answer.unwrap().unwrap().as_str(), "next");
                w.panes.get_mut(&1).unwrap().session = original;
                port.dispose(owner).await.unwrap();
            })
            .await
            .unwrap();
        });
    }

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
            assert_eq!(client.key(f, enter.clone()), OK);
            assert_eq!(client.begin_read(f, 2), OK);
            assert_eq!(client.key(f, enter), OK);
            for _ in 0..4 {
                w.handle(rx.try_recv().unwrap()).await;
            }
            assert_eq!(w.panes[&1].early.len(), 3);
            client.finish_read(2, Ok(data));
            client.finish_read(1, Err("cancelled"));
            w.handle(
                tokio::time::timeout(WAIT, rx.recv())
                    .await
                    .unwrap()
                    .unwrap(),
            )
            .await;
            assert!(w.panes[&1].transfer.is_some(), "lost the upload");
            assert_eq!(session.place().await, Some(before));
            w.handle(
                tokio::time::timeout(WAIT, rx.recv())
                    .await
                    .unwrap()
                    .unwrap(),
            )
            .await;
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
