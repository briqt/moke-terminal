// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A paste goes at the pace of the program that reads it. The window goes on meanwhile, and what
//! is typed into the same pane waits for its end.
use super::{content::Content, *};
use crate::transfer::Delivery;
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

pub(super) enum End {
    /// The binding or target can no longer be used.
    Stop,
    /// The next independent input (another paste or an interrupt) is here.
    Replace,
    /// A question of the window took the keyboard. A paste from before that no longer asks.
    Refuse,
    /// A paste that was refused would ask now.
    Refused,
    /// Keep the active paste, but abandon any deferred input.
    Blur(u64),
    Read(Focus, Flag, Result<ClipboardData>),
    Sent(Focus, Flag, Result<()>),
    /// A synchronous refusal or hand-off to an upload.
    Missed(Focus),
}

fn refused(work: &Work) -> bool {
    matches!(work, Work::Refused(..))
}

/// What is left of lost input if its paste was refused. Input must not run without the part
/// that was typed before it.
fn refusal(view: u64, lost: &[Work]) -> Option<Work> {
    let at = lost.iter().position(refused)?;
    let whole = matches!(lost[at], Work::Refused(_, true)) && lost[at..].iter().all(refused);
    Some(Work::Refused(view, whole))
}

impl Pane {
    pub(super) fn transfer(&mut self, cancel: &Flag) -> Option<&mut Transfer> {
        self.transfer
            .as_mut()
            .filter(|t| Arc::ptr_eq(&t.cancel, cancel))
    }
    pub(super) fn asks(&self) -> bool {
        self.transfer.as_ref().is_some_and(|t| t.asked.is_some())
    }
}

fn begins_paste(work: &Work) -> bool {
    matches!(
        work,
        Work::Text(_, _, Some(_), _) | Work::Drop(..) | Work::Read(..)
    )
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    // The worker may have taken only a prefix of the keys behind the paste.
    // Settle that prefix and the keys still in the channel together.
    pub(super) async fn finish_input(&mut self, view: u64, end: End) {
        let Some(p) = self.panes.get_mut(&view) else {
            return;
        };
        let epoch = p.window_epoch;
        let mut lost = None;
        let mut early = Vec::new();
        let mut overflowed = false;
        let replaced = matches!(end, End::Replace | End::Refuse);
        // Input behind a refused paste does not belong to it. Like any other, it arrives even if
        // the window was left in the meantime, because what follows must not run without it.
        let apart = matches!(end, End::Refused);
        let mut closed = None;
        let (focus, mut outcome, replay) = match end {
            End::Missed(f) => (f, Err("cancelled"), false),
            End::Blur(last) => {
                let Some(t) = p.transfer.as_ref() else { return };
                lost = Some(last);
                overflowed = std::mem::take(&mut p.overflowed);
                early = std::mem::take(&mut p.early);
                p.early.extend(refusal(view, &early));
                (t.focus, Ok(Delivery::Inline), false)
            }
            End::Refuse if p.transfer.is_some() && !p.asks() => {
                p.early.push(Work::Refused(view, true));
                return;
            }
            End::Stop | End::Replace | End::Refuse | End::Refused => {
                // Returning to a visible pane can reuse its binding, even
                // after a read was refused before a transfer could start.
                if replaced {
                    p.discarded = None;
                }
                let Some(t) = p.transfer.take() else { return };
                early = std::mem::take(&mut p.early);
                overflowed = std::mem::take(&mut p.overflowed);
                t.cancel.store(true, Ordering::Release);
                closed = t.asked.map(|(token, _)| token);
                let _ =
                    crate::transfer::finish(&p.session, t.cancel, t.opened, Err("cancelled")).await;
                if apart
                    && let Some(at) = early.iter().position(refused)
                    && matches!(early[at], Work::Refused(_, true))
                {
                    early.drain(..=at);
                    let current = self.input_target(t.focus).is_ok();
                    (t.focus, Ok(Delivery::Inline), current)
                } else {
                    (t.focus, Err("cancelled"), false)
                }
            }
            End::Read(f, ref cancel, _) | End::Sent(f, ref cancel, _) => {
                // Keep the position until the matching interrupt or surface
                // reaches the worker. Late replies cannot end a new transfer.
                if p.transfer(cancel).is_none() || cancel.load(Ordering::Acquire) {
                    return;
                }
                let t = p.transfer.take().unwrap();
                early = std::mem::take(&mut p.early);
                let outcome = match end {
                    End::Read(_, _, result) => self.deliver_read(f, t.cancel, result).await,
                    End::Sent(_, _, result) => {
                        let sent =
                            crate::transfer::finish(&p.session, t.cancel, t.opened, result).await;
                        if sent.is_ok() {
                            self.deselect(f).await;
                        }
                        sent.map(|()| Delivery::Inline)
                    }
                    _ => unreachable!(),
                };
                // Reading text can start a send. Keep the gap with the
                // deferred keys until that send has actually finished.
                if let Some(p) = self.panes.get_mut(&view)
                    && p.transfer.is_none()
                {
                    overflowed = std::mem::take(&mut p.overflowed);
                }
                (f, outcome, self.input_target(f).is_ok())
            }
        };
        let mut pending = early.into_iter();
        let mut initial = true;
        loop {
            if replay && !apart && !pending.as_slice().is_empty() {
                let activity = *self.shared.activity.lock().unwrap();
                if activity.supersedes(epoch) {
                    lost = Some(activity.lost_through);
                    // A read has already turned into a paste, which goes on without them.
                    if let Some(p) = self.panes.get_mut(&view).filter(|p| p.transfer.is_some()) {
                        p.early.extend(refusal(view, pending.as_slice()));
                    }
                }
            }
            let next = crate::transfer::release(
                outcome,
                replay && lost.is_none(),
                pending.as_slice(),
                begins_paste,
            );
            if !replaced
                && next.discard_queued(pending.len(), initial && overflowed)
                && self.current.matches(focus)
                && let Some(p) = self
                    .panes
                    .get_mut(&view)
                    .filter(|p| p.attempt == focus.attempt)
            {
                let last = lost.unwrap_or_else(|| self.shared.input_epoch.cut());
                p.discarded = Some((focus, last));
            }
            // The UI can return the keyboard immediately. Its next word
            // must already be on the new side of the input boundary.
            if let Some(token) = closed.take() {
                let over = json!({"token":token,"closed":true});
                self.shared.events.notify(view, "pasteConfirm", over);
            }
            if initial
                && let Err(code) = outcome
                && !matches!(code, "closed" | "cancelled" | "no_text" | "stale")
            {
                let code = match code {
                    "interrupted" => "paste.interrupted",
                    code => code,
                };
                self.shared.events.notify(view, "error", json!(code));
            }
            let Some(work) = pending.nth(next.skip) else {
                break;
            };
            initial = false;
            outcome = Box::pin(self.dispatch_input(work, true)).await;
        }
    }

    /// A key or text for the program or for the question that a server asks.
    pub(super) async fn typed(&mut self, work: Work) -> Result<Delivery> {
        self.dispatch_input(work, false).await
    }

    async fn dispatch_input(&mut self, work: Work, replaying: bool) -> Result<Delivery> {
        if let Work::Refused(view, _) = work {
            // It goes on to the next paste in the queue, if that one came before it.
            if let Some(p) = self.panes.get_mut(&view).filter(|p| p.transfer.is_some()) {
                p.early.push(work);
            }
            return Ok(Delivery::Inline);
        }
        let (focus, interrupt, epoch) = match &work {
            Work::Key(focus, key, n) => (*focus, interrupts(key), Some(*n)),
            Work::Text(focus, _, None, n) => (*focus, false, Some(*n)),
            Work::Text(focus, ..) | Work::Read(focus, ..) | Work::Drop(focus, ..) => {
                (*focus, false, None)
            }
            _ => return Err("invalid"),
        };
        let paste = epoch.is_none();
        if let Some(p) = self.panes.get_mut(&focus.view) {
            // The retained prefix predates a refusal at capacity.
            if !replaying
                && let Some((owner, last)) = p.discarded
                && owner == focus
            {
                if !interrupt && epoch.is_some_and(|n| n <= last) {
                    return Err("cancelled");
                }
                p.discarded = None;
            }
            if let Some(t) = &p.transfer {
                let asking = p.asks();
                if interrupt {
                    // An old clipboard read cannot hold up an interrupt
                    // after a login question has changed.
                    let same = t.focus == focus;
                    self.finish_input(focus.view, End::Replace).await;
                    if asking && same {
                        return Err("cancelled");
                    }
                } else if t.focus != focus {
                    return Err("stale");
                } else if t.cancel.load(Ordering::Acquire) {
                    return Err("cancelled");
                } else if asking {
                    self.finish_input(focus.view, if paste { End::Replace } else { End::Stop })
                        .await;
                    if !paste {
                        return Err("cancelled");
                    }
                } else if p.early.len() < EARLY {
                    p.early.push(work);
                    return Ok(Delivery::Inline);
                } else {
                    p.overflowed = true;
                    if paste {
                        self.finish_input(focus.view, End::Missed(focus)).await;
                    }
                    self.shared
                        .events
                        .notify(focus.view, "error", json!("busy"));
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
        if !replaying && paste && !matches!(result, Ok(Delivery::Inline)) {
            self.finish_input(focus.view, End::Missed(focus)).await;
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
        let delivery = self.input_target(f)?.write(f.question, key, text).await?;
        self.deselect(f).await;
        Ok(delivery)
    }

    pub(super) fn paste(&mut self, f: Focus, content: Content, cancel: Flag) -> Result<()> {
        let p = self.input_target(f)?;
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
                let text = std::mem::take(&mut *text);
                let prepared = session.prepare_paste(text, context).await;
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
        let Some(p) = self.panes.get_mut(&f.view) else {
            return;
        };
        let refused = p.early.iter().any(refused);
        let Some(t) = p.transfer(&cancel) else {
            return;
        };
        let result = match paste {
            Err(code) => Err(code),
            Ok(_) if cancel.load(Ordering::Acquire) => Err("cancelled"),
            Ok((paste, image)) => {
                t.image = image;
                if let Some(preview) = paste.preview() {
                    if refused {
                        self.finish_input(f.view, End::Refused).await;
                        return;
                    }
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
            self.finish_input(f.view, End::Sent(f, cancel, result))
                .await;
        }
    }

    pub(super) async fn decide_paste(&mut self, c: &Command) -> Result<()> {
        if c.args["token"] == 0 {
            self.finish_input(c.view, End::Refuse).await;
            return Ok(());
        }
        let p = self.panes.get_mut(&c.view).ok_or("stale")?;
        let token = |(token, _): &mut (u64, Paste)| c.args["token"] == *token;
        let t = p.transfer.as_mut().ok_or("stale")?;
        let (_, paste) = t.asked.take_if(token).ok_or("stale")?;
        let f = t.focus;
        if c.args["accept"] != true {
            self.finish_input(c.view, End::Replace).await;
            return Ok(());
        }
        let sent = if t.cancel.load(Ordering::Acquire) {
            Err("stale")
        } else {
            match self.send_paste(f, paste.approve()) {
                Ok(()) => return Ok(()),
                refused => refused,
            }
        };
        self.finish_input(c.view, End::Stop).await;
        sent
    }

    fn send_paste(&mut self, f: Focus, paste: Paste) -> Result<()> {
        self.input_target(f)?;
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
            let work = match crate::transfer::send(paste, cancel.clone(), revoked, opened).await {
                Ok(Some(paste)) => Work::Prepared(f, cancel, Ok((paste, image))),
                Ok(None) => {
                    if let Some(image) = image {
                        image.retain();
                    }
                    Work::Pasted(f, cancel, Ok(()))
                }
                Err(code) => Work::Pasted(f, cancel, Err(code)),
            };
            let _ = tx.send(work).await;
        });
        Ok(())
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
            pane.show(true, 1, INITIAL_SIZE).await;
            let (session, context) = (pane.session.clone(), pane.context);
            // The session takes text once the shell has started.
            let prepared = async {
                loop {
                    let paste = session.prepare_paste("text".into(), context);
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
            w.current = focus;
            w.surfaces.push(Surface {
                focus,
                size: INITIAL_SIZE,
                pending: None,
            });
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
