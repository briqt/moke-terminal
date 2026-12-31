// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A paste goes at the pace of the program that reads it. The window goes on meanwhile, and what
//! is typed into the same pane waits for its end.
use super::{content::Content, *};
use crate::transfer::{Delivery, queued_start};
use crate::unix::images;

pub(super) struct Transfer {
    focus: Focus,
    cancel: Flag,
    /// The writer has taken the opening bracket.
    opened: Flag,
    /// Prepared text that waits for the user, by the number of the question.
    asked: Option<(u64, Paste)>,
    image: Option<images::Pending>,
}

impl Transfer {
    pub(super) fn new(focus: Focus, cancel: Flag) -> Self {
        Self {
            focus,
            cancel,
            opened: Flag::default(),
            asked: None,
            image: None,
        }
    }
}

/// Whoever presses this wants a paste to stop.
pub(super) fn interrupts(key: &VtInput) -> bool {
    matches!(key, VtInput::Character { scalar: 67 | 99, modifiers, .. } if modifiers & 4 != 0)
}

/// More than anyone types while a paste is on its way.
const EARLY: usize = 256;

impl Pane {
    pub(super) fn transfer(&mut self, cancel: &Flag) -> Option<&mut Transfer> {
        let transfer = self.transfer.as_mut();
        transfer.filter(|t| Arc::ptr_eq(&t.cancel, cancel))
    }
    // Cancellation can reach the sender before the switch or interrupt
    // reaches the worker. Keep the queue position until that message.
    pub(super) fn completing(&mut self, cancel: &Flag) -> bool {
        if self.transfer(cancel).is_none() {
            return false;
        }
        if cancel.load(Ordering::Acquire) {
            self.early.clear();
            return false;
        }
        true
    }

    /// Whether the user is asked about a paste.
    pub(super) fn asks(&self) -> bool {
        self.transfer.as_ref().is_some_and(|t| t.asked.is_some())
    }
    /// Gives up a paste, and what was typed behind it. The program still gets the end of one that
    /// it saw begin, and whoever shows a question about it hears that it is over.
    pub(super) async fn stop_paste<W: Wake>(&mut self, events: &Events<W>) {
        self.early.clear();
        if let Some(t) = self.transfer.take() {
            t.cancel.store(true, Ordering::Release);
            if let Some((token, _)) = t.asked {
                let over = json!({"token":token,"closed":true});
                events.notify(t.focus.view, "pasteConfirm", over);
            }
            let given_up = Err("cancelled");
            let _ = crate::transfer::finish(&self.session, t.cancel, t.opened, given_up).await;
        }
    }
}

fn begins_paste(work: &Work) -> bool {
    matches!(
        work,
        Work::Text(_, _, Some(_), _) | Work::Drop(..) | Work::Read(..)
    )
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    // early holds only the input already seen by the worker. Keys may
    // still be in its mailbox when a read fails or turns into an upload.
    pub(super) fn discard_queued(&mut self, f: Focus) {
        if let Some(p) = self.panes.get_mut(&f.view)
            && p.attempt == f.attempt
            && self.active.binding == f.binding
        {
            let last = self.shared.input_epoch.fetch_add(1, Ordering::AcqRel);
            p.discarded = Some((f, last));
        }
    }

    pub(super) async fn replay(
        &mut self,
        epoch: Option<u64>,
        mut outcome: Result<Delivery>,
        early: Vec<Work>,
    ) {
        let mut pending = early.into_iter();
        // A drop can start an upload immediately, without another clipboard read.
        while let Some(work) = pending.nth(queued_start(outcome, pending.as_slice(), begins_paste))
        {
            // Activity is published before Check reaches this worker. Both
            // finishing a paste and dispatching the previous item can yield.
            if self.shared.activity.lock().unwrap().supersedes(epoch) {
                break;
            }
            outcome = self.typed(work).await;
        }
    }

    /// A key or text for the program or for the question that a server asks.
    pub(super) async fn typed(&mut self, work: Work) -> Result<Delivery> {
        let (focus, interrupt, epoch) = match &work {
            Work::Key(focus, key, n) => (*focus, interrupts(key), Some(*n)),
            Work::Text(focus, _, None, n) => (*focus, false, Some(*n)),
            Work::Text(focus, ..) | Work::Read(focus, ..) | Work::Drop(focus, ..) => {
                (*focus, false, None)
            }
            _ => return Err("invalid"),
        };
        let paste = epoch.is_none();
        let events = &self.shared.events;
        if let Some(p) = self.panes.get_mut(&focus.view) {
            if let Some((owner, last)) = p.discarded
                && owner == focus
            {
                if !interrupt && epoch.is_some_and(|n| n <= last) {
                    return Err("cancelled");
                }
                p.discarded = None;
            }
            if let Some(t) = &p.transfer {
                if t.focus != focus {
                    return Err("stale");
                }
                if !interrupt && t.cancel.load(Ordering::Acquire) {
                    return Err("cancelled");
                }
                // Whoever shows the question has the keyboard. If something is typed here instead,
                // nobody shows it, and it must not keep the terminal to itself. A key is never its
                // answer and goes no further. Another paste takes its place.
                if p.asks() {
                    p.stop_paste(events).await;
                    if !paste {
                        return Err("cancelled");
                    }
                } else if interrupt {
                    p.stop_paste(events).await;
                }
                if p.transfer.is_some() {
                    if p.early.len() < EARLY {
                        p.early.push(work);
                        return Ok(Delivery::Inline);
                    }
                    events.notify(focus.view, "error", json!("busy"));
                    return Err("busy");
                }
            }
        }
        let result = match work {
            Work::Text(_, text, Some(cancel), _) if focus.question == 0 => self
                .paste(focus, Content::Text(text), cancel)
                .map(|()| Delivery::Inline),
            Work::Text(_, text, cancel, _) => {
                if cancel.is_some_and(|cancel| cancel.load(Ordering::Acquire)) {
                    return Err("cancelled");
                }
                self.write(focus, None, Some(text)).await
            }
            Work::Key(_, key, _) => self.write(focus, Some(key), None).await,
            Work::Read(_, cancel, receiver, until) => self
                .await_clipboard(focus, cancel, receiver, until)
                .map(|()| Delivery::Inline),
            Work::Drop(_, attachment) => self.attachment(focus, attachment).await,
            _ => return Err("invalid"),
        };
        if paste && !matches!(result, Ok(Delivery::Inline)) {
            self.discard_queued(focus);
        }
        if let Err(code) = result
            && !matches!(code, "cancelled" | "no_text")
            && !(focus.question != 0 && code == "stale")
        {
            self.shared.events.notify(focus.view, "error", json!(code));
        }
        result
    }

    pub(super) async fn write(
        &mut self,
        f: Focus,
        key: Option<VtInput>,
        text: Option<InputText>,
    ) -> Result<Delivery> {
        let delivery = self.target(f)?.write(f.question, key, text).await?;
        self.deselect(f).await;
        Ok(delivery)
    }

    pub(super) fn paste(&mut self, f: Focus, content: Content, cancel: Flag) -> Result<()> {
        let p = self.target(f)?;
        let (session, context) = (p.session.clone(), p.context);
        self.panes.get_mut(&f.view).ok_or("stale")?.transfer =
            Some(Transfer::new(f, cancel.clone()));
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        let (tx, flag) = (self.tx.clone(), cancel);
        tokio::spawn(async move {
            let prepared = async {
                let (mut text, image) = content.prepare(flag.clone()).await?;
                let revision = session.turn(|d| d.encoding_revision()).await;
                let revision = revision.map_err(|_| "closed")?;
                let text = std::mem::take(&mut *text);
                let prepared = session.prepare_paste(text, revision, context).await;
                prepared.map(|paste| (paste, image)).map_err(|_| "stale")
            }
            .await;
            let _ = tx.send(Work::Prepared(f, flag, prepared)).await;
        });
        Ok(())
    }

    pub(super) async fn prepared(
        &mut self,
        f: Focus,
        cancel: Flag,
        paste: Result<(Paste, Option<images::Pending>)>,
    ) {
        let Some(t) = self
            .panes
            .get_mut(&f.view)
            .and_then(|p| p.transfer(&cancel))
        else {
            return;
        };
        let result = match paste {
            Err(code) => Err(code),
            Ok(_) if cancel.load(Ordering::Acquire) => Err("cancelled"),
            Ok((paste, image)) => {
                t.image = image;
                if let Some(preview) = paste.preview() {
                    self.token += 1;
                    t.asked = Some((self.token, paste));
                    self.shared.events.notify(
                        f.view,
                        "pasteConfirm",
                        json!({"token":self.token,"lines":preview.lines,"first":preview.first}),
                    );
                    return;
                }
                self.send_paste(f, paste)
            }
        };
        if result.is_err() {
            self.pasted(f, cancel, result).await;
        }
    }

    pub(super) async fn decide_paste(&mut self, c: &Command) -> Result<()> {
        let p = self.panes.get_mut(&c.view).ok_or("stale")?;
        let token = |(token, _): &mut (u64, Paste)| c.args["token"] == *token;
        let t = p.transfer.as_mut().ok_or("stale")?;
        let (_, paste) = t.asked.take_if(token).ok_or("stale")?;
        let f = t.focus;
        let sent = if c.args["accept"] != true {
            Ok(())
        } else if t.cancel.load(Ordering::Acquire) {
            Err("stale")
        } else {
            match self.send_paste(f, paste) {
                Ok(()) => return Ok(()),
                refused => refused,
            }
        };
        if let Some(p) = self.panes.get_mut(&c.view) {
            p.stop_paste(&self.shared.events).await;
        }
        sent
    }

    fn send_paste(&mut self, f: Focus, paste: Paste) -> Result<()> {
        self.target(f)?;
        let t = self
            .panes
            .get_mut(&f.view)
            .and_then(|p| p.transfer.as_mut())
            .ok_or("stale")?;
        let image = t.image.take();
        let (cancel, opened) = (t.cancel.clone(), t.opened.clone());
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let revoked = Flag::default();
            let sent = crate::transfer::send(paste, cancel.clone(), revoked, opened).await;
            if sent.is_ok()
                && let Some(image) = image
            {
                image.retain();
            }
            let _ = tx.send(Work::Pasted(f, cancel, sent)).await;
        });
        Ok(())
    }

    pub(super) async fn pasted(&mut self, f: Focus, cancel: Flag, sent: Result<()>) {
        let Some(p) = self.panes.get_mut(&f.view) else {
            return;
        };
        if !p.completing(&cancel) {
            return;
        }
        let t = p.transfer.take().unwrap();
        let epoch = p.window_epoch;
        let early = std::mem::take(&mut p.early);
        let result = crate::transfer::finish(&p.session, t.cancel, t.opened, sent).await;
        if result.is_err() {
            self.discard_queued(f);
        }
        match result {
            Ok(()) => self.deselect(f).await,
            Err(code) if !matches!(code, "closed" | "cancelled") => {
                self.shared.events.notify(f.view, "error", json!(code));
            }
            _ => (),
        }
        if self.target(f).is_ok() {
            Box::pin(self.replay(epoch, result.map(|()| Delivery::Inline), early)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::choices::tests, *};

    #[test]
    fn a_question_about_a_paste_ends_with_the_session() {
        tests::alone(async |w| {
            tests::open(w, 1).await;
            let pane = w.panes.get_mut(&1).unwrap();
            let focus = Focus {
                view: 1,
                binding: 1,
                attempt: pane.attempt,
                question: 0,
            };
            pane.show(true, 1, w.size).await;
            let (session, context) = (pane.session.clone(), pane.context);
            // The shell still sets up its terminal, which makes one that is prepared too early stale.
            let prepared = async {
                loop {
                    let revision = session.turn(|d| d.encoding_revision()).await.unwrap();
                    let paste = session.prepare_paste("text".into(), revision, context);
                    if let Ok(paste) = paste.await {
                        break paste;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            };
            let paste = tokio::time::timeout(Duration::from_secs(10), prepared);
            let paste = paste.await.unwrap();
            pane.transfer = Some(Transfer {
                focus,
                cancel: Flag::default(),
                opened: Flag::default(),
                asked: Some((7, paste)),
                image: None,
            });
            w.active = focus;
            w.refresh().await;
            assert!(w.panes[&1].asks());
            w.panes.get_mut(&1).unwrap().stage = Stage::Ended;
            w.refresh().await;
            assert!(!w.panes[&1].asks());
            let (mut bytes, mut n) = (vec![0; 1 << 16], 0);
            let mut over = false;
            while w.shared.events.poll(&mut bytes, &mut n) == OK {
                let event: Value = serde_json::from_slice(&bytes[..n]).unwrap();
                over |= event["event"] == "pasteConfirm"
                    && event["value"] == json!({"token":7,"closed":true});
            }
            assert!(over);
        });
    }
}

#[cfg(test)]
mod order;
