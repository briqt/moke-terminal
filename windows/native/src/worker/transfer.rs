// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::transfer::Delivery;
use moke_desktop::{paste::Target, remote::upload::Goal};
use moke_kernel::session::InputPlace;
use std::sync::atomic::AtomicU64;
use std::{
    cell::{Cell, RefCell},
    pin::Pin,
    rc::Rc,
};
use tokio::sync::oneshot;

/// A paste would ask now, after it was refused.
const REFUSED: &str = "refused";

fn refused(message: &Message) -> bool {
    matches!(message, Message::Refused(_))
}

/// A question of the window takes the keyboard right after its refusal. Keys from before that
/// are complete, and go on without the keyboard. Whatever else takes it can cut them off, and
/// later input must not run without the part before it. A paste cannot start any more.
fn stands(input: &[Message]) -> bool {
    input.last().is_some_and(refused) && !input.iter().any(begins_paste)
}

// View IDs can outlive a connection. Never reuse a decision on another view.
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

pub(super) enum Action {
    /// One that comes with the selection keeps it. One that is asked for ends it.
    Copy {
        automatic: bool,
    },
    Paste(u32),
    Text(moke_desktop::remote::InputText),
    Files(Vec<String>),
}

pub(super) struct Transfer {
    id: u64,
    token: u64,
    reply: Rc<RefCell<Option<oneshot::Sender<()>>>>,
    destination: Option<Destination>,
    keep_selection: bool,
    pub(super) cancel: Arc<AtomicBool>,
    selection: Option<(Mark, Mark)>,
    bracket: Arc<AtomicBool>,
    original: moke_kernel::session::Session,
    /// The queue behind it has the place where the user went on without it.
    refused: Rc<Cell<bool>>,
    pub(super) task: Pin<Box<dyn Future<Output = Result<Delivery>>>>,
}

impl View {
    pub(super) fn can_paste(&self) -> bool {
        self.focus
            && self.shell.is_some()
            && !self.revoked.load(Ordering::Acquire)
            && !self.departed.load(Ordering::Acquire)
            && self.window != 0
            && self.size.visible()
            && self.expires.is_none()
            && !self.cancelled()
            && !self.shared.events.closing.load(Ordering::Acquire)
            && match self.input() {
                Some(d) => {
                    d.allowed
                        && ((self.stage == "ready" && d.question == 0)
                            || (self.stage == "asking" && d.question != 0))
                }
                None => self.phase == "ready" && self.item.get("source").is_none(),
            }
    }

    pub(super) fn waiting_for_paste(&self) -> bool {
        self.transfer
            .as_ref()
            .is_some_and(|t| t.reply.borrow().is_some())
    }

    /// A paste from before that has not asked yet no longer does.
    pub(super) fn refuse_paste(&mut self, whole: bool) {
        if let Some(t) = self.transfer.as_ref().filter(|t| t.selection.is_none()) {
            t.refused.set(true);
            self.early.push(Message::Refused(whole));
        }
    }

    // Only an explicit reply to this prompt can release the prepared text.
    // Queued key events, including an earlier Enter, are never replies.
    pub(super) async fn decide_paste(&mut self, token: u64, accept: bool) -> Result<()> {
        if token == 0 {
            if self.waiting_for_paste() {
                self.finish_input(End::Boundary).await;
            } else {
                self.refuse_paste(true);
            }
            return Ok(());
        }
        let t = self
            .transfer
            .as_ref()
            .filter(|t| t.token == token)
            .ok_or("stale")?;
        if !self.waiting_for_paste() {
            return Err("stale");
        }
        if !accept {
            self.finish_input(End::Boundary).await;
            return Ok(());
        }
        if !self.can_paste() || t.cancel.load(Ordering::Acquire) || t.destination != self.input() {
            self.finish_input(End::Stop("cancelled")).await;
            return Err("stale");
        }
        // What was typed before the question follows the paste in order.
        let reply = t.reply.take().ok_or("stale")?;
        self.shared.events.notify(
            self.id,
            "pasteConfirm",
            json!({"token":token,"closed":true}),
        );
        reply.send(()).map_err(|_| "stale")
    }

    pub(super) async fn start_transfer(
        &mut self,
        action: Action,
        id: u64,
        cancel: Arc<AtomicBool>,
    ) -> Result<()> {
        // An unbound direct click or keystroke has no caller to notify.
        // The menu command still needs one final result.
        if !matches!(action, Action::Copy { .. }) && !self.can_paste() {
            self.finish_input(End::Missed).await;
            return if id == 0 { Ok(()) } else { Err("stale") };
        }
        if self.transfer.is_some() || self.shift_enter.is_some() {
            if !matches!(action, Action::Copy { .. }) {
                self.finish_input(End::Missed).await;
            }
            return Err("busy");
        }
        let keep_selection = matches!(action, Action::Copy { automatic: true });
        let selection = if matches!(action, Action::Copy { .. }) {
            Some(self.anchor.zip(self.end).ok_or("changed")?)
        } else {
            None
        };
        let shell = self.shell.as_ref().ok_or("closed")?;
        let text = if selection.is_some() {
            match moke_desktop::pointer::selected(
                &shell.session,
                self.grid_binding(),
                self.held.ok_or("changed")?,
            )
            .await
            {
                // Without a command to answer, name what was too large.
                Err("too_large") if id == 0 => {
                    self.error("copy.too_large");
                    return Ok(());
                }
                // Blank cells must not take the place of what was copied before.
                Ok(text) if text.is_empty() => {
                    if !keep_selection {
                        self.select(false);
                        self.paint();
                    }
                    return Ok(());
                }
                text => Some(text?),
            }
        } else {
            None
        };
        let window = self.window;
        let bracket = Arc::new(AtomicBool::new(false));
        let open = bracket.clone();
        let work = shell.paste_target();
        let target = match (&shell.local, &self.login) {
            (Some(local), _) => Target::Local(local.clone()),
            // A question of the server takes text alone.
            (None, Some(login)) if shell.question == 0 => {
                if login.host.target.host.telnet {
                    Target::Text("telnet")
                } else if !shell.session.takes_files().await {
                    Target::Text("windowsServer")
                } else {
                    Target::Remote
                }
            }
            _ => Target::Text("no_text"),
        };
        // Whatever is typed from now on means that the user went on.
        let upload = match (&target, &self.uploads, &self.login) {
            (Target::Remote, Some(uploads), Some(login)) if selection.is_none() => Some((
                uploads.clone(),
                Goal {
                    session: shell.session.clone(),
                    user: login.host.target.host.endpoint.username.clone(),
                    place: self.place().await,
                },
            )),
            _ => None,
        };
        let opening = self.opening.as_ref().map(|(_, flag)| flag.clone());
        let flag = cancel.clone();
        let revoked = self.departed.clone();
        let destination = self.input();
        let attempt = destination.map_or(0, |d| d.attempt);
        let sample = destination.map_or(0, |d| d.sample);
        let view = self.id;
        let shared = self.shared.clone();
        let surface = self.surface.clone();
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let size = self.size;
        let reply = Rc::new(RefCell::new(None));
        let prompt = reply.clone();
        let refused = Rc::new(Cell::new(false));
        let declined = refused.clone();
        let task = Box::pin(async move {
            use crate::attachment::{Attachment, Prepared};
            let prepared = match action {
                Action::Text(text) => Prepared::Text { text, image: None },
                Action::Files(paths) => Attachment::Files(paths).prepare(&target, || true)?,
                _ => {
                    let sequence = match action {
                        Action::Paste(n) => n,
                        _ => 0,
                    };
                    exchange(window, text, flag.clone(), sequence, target).await?
                }
            };
            if selection.is_some() {
                return Ok(Delivery::Inline);
            }
            let (value, image) = match prepared {
                Prepared::Text { text, image } => (text, image),
                Prepared::Upload(attachment) => {
                    if revoked.load(Ordering::Acquire) || flag.load(Ordering::Acquire) {
                        return Err("cancelled");
                    }
                    let (uploads, goal) = upload.ok_or("stale")?;
                    return attachment.upload(&uploads, goal).map(|()| Delivery::Upload);
                }
            };
            if value.is_empty() || revoked.load(Ordering::Acquire) || flag.load(Ordering::Acquire) {
                return Err("cancelled");
            }
            let Some(mut paste) = work
                .prepare(value, flag.clone(), revoked.clone(), opening)
                .await?
            else {
                return Ok(Delivery::Inline);
            };
            // One that did not have to ask can still have to when it is sent.
            loop {
                let Some(preview) = paste.preview() else {
                    let (flag, revoked, open) = (flag.clone(), revoked.clone(), open.clone());
                    match moke_desktop::transfer::send(paste, flag, revoked, open).await? {
                        Some(back) => paste = back,
                        None => break,
                    }
                    continue;
                };
                if revoked.load(Ordering::Acquire) || flag.load(Ordering::Acquire) {
                    return Err("cancelled");
                }
                if declined.get() {
                    return Err(REFUSED);
                }
                let (tx, rx) = oneshot::channel();
                prompt.replace(Some(tx));
                let row = surface.cursor.load(Ordering::Acquire) >> 16;
                let bottom = size.px(10) + (row + 1) * u32::from(size.grid().cell_height);
                let top = bottom.saturating_mul(96) / size.dpi.max(1);
                shared.events.notify(
                    view,
                    "pasteConfirm",
                    json!({
                        "token":token, "attempt":attempt, "paneSample":sample,
                        "lines":preview.lines, "first":preview.first, "top":top
                    }),
                );
                rx.await.map_err(|_| "cancelled")?;
                paste = paste.approve();
            }
            if let Some(file) = image {
                file.retain();
            }
            Ok(Delivery::Inline)
        });
        self.transfer = Some(Transfer {
            keep_selection,
            id,
            token,
            reply,
            destination,
            cancel,
            selection,
            bracket,
            original: shell.session.clone(),
            refused,
            task,
        });
        Ok(())
    }
    /// Where paths go by themselves. Nowhere while text is composed there.
    pub(super) async fn place(&self) -> Option<InputPlace> {
        let shell = self.shell.as_ref().filter(|_| self.preedit.is_empty())?;
        shell.session.place().await
    }
    /// What the user decided about a batch: to send it, to insert its paths
    /// or to forget it.
    pub(super) async fn decide_upload(&mut self, token: u64, action: &str) -> Result<()> {
        let uploads = self.uploads.as_ref().ok_or("stale")?;
        if action == "close" {
            uploads.close(token);
            return Ok(());
        }
        if !self.visible() {
            return Err("stale");
        }
        let shell = self.shell.as_ref().ok_or("closed")?;
        let login = self.login.as_ref().ok_or("stale")?;
        if self.stage != "ready" || self.phase != "ready" {
            return Err("closed");
        }
        if action == "insert" {
            return uploads.insert(token, &shell.session).await;
        }
        let place = self.place().await;
        if !self.visible() {
            return Err("stale");
        }
        uploads.confirm(
            token,
            Goal {
                session: shell.session.clone(),
                user: login.host.target.host.endpoint.username.clone(),
                place,
            },
        )
    }
}

/// The end of a transfer or a sequence of input waiting behind one.
pub(super) enum End {
    Complete(Result<Delivery>),
    Stop(&'static str),
    /// A new binding or interrupt already separates old and new input.
    Boundary,
    /// Keep an active transfer. Nothing queued behind it may follow.
    Blur,
    /// The paste was rejected or replay stopped before its last key.
    Missed,
    /// The shell or a foreground lookup that held the keyboard is ready.
    Resume,
}

impl View {
    pub(super) async fn resume_input(&mut self, kernel: &Kernel, end: End) {
        let mut paste = self.pasting() && !matches!(end, End::Complete(Err(REFUSED)));
        let pending = self.finish_input(end).await;
        for msg in pending {
            // The first paste may itself be waiting behind Shift+Enter.
            paste |= begins_paste(&msg);
            if paste && !self.can_paste() {
                self.finish_input(End::Missed).await;
                break;
            }
            if let Err(code) = self.dispatch_input(kernel, msg).await {
                self.finish_input(End::Missed).await;
                self.error(code);
                break;
            }
        }
    }

    /// Settle the transfer and its deferred suffix together. Even a
    /// successful transfer is incomplete if any later input was lost.
    pub(super) async fn finish_input(&mut self, end: End) -> Vec<Message> {
        let active = self.pasting();
        let declined = matches!(end, End::Complete(Err(REFUSED)));
        // Input behind a refused paste does not belong to it. Like any other, it arrives even if
        // the keyboard is gone, because what follows must not run without it.
        let apart = declined && !self.departed.load(Ordering::Acquire);
        let mut pending = match end {
            // A foreground lookup can hold ordinary typing ahead of
            // a paste. Keep only that prefix on a change of focus.
            End::Blur | End::Boundary if self.shift_enter.is_some() => {
                let split = self
                    .early
                    .iter()
                    .position(begins_paste)
                    .unwrap_or(self.early.len());
                self.early.split_off(split)
            }
            End::Blur if active => {
                let mut lost = std::mem::take(&mut self.early);
                let at = lost.iter().position(refused).unwrap_or(lost.len());
                if stands(&lost[at..]) {
                    self.early = lost.split_off(at);
                } else if at < lost.len() {
                    self.early.push(Message::Refused(false));
                }
                lost
            }
            End::Missed => Vec::new(),
            End::Resume | End::Stop(_) => std::mem::take(&mut self.early),
            _ if active => std::mem::take(&mut self.early),
            _ => Vec::new(),
        };
        let (outcome, current) = match end {
            End::Resume => (Ok(Delivery::Inline), true),
            End::Missed => (Err("cancelled"), false),
            End::Blur => (Ok(Delivery::Inline), false),
            End::Stop(_) | End::Boundary | End::Complete(_) => {
                let completed = matches!(end, End::Complete(_));
                let delivery = match end {
                    End::Complete(_) if declined => Err("cancelled"),
                    End::Complete(outcome) => outcome,
                    End::Stop(code) => Err(code),
                    _ => Err("cancelled"),
                };
                let mut result = delivery.map(|_| ());
                let mut current = completed;
                // A copy owns the selection it already captured and
                // does not require the original input binding.
                if (active || !matches!(end, End::Boundary))
                    && let Some(t) = self.transfer.take()
                {
                    t.cancel.store(true, Ordering::Release);
                    drop(t.task);
                    if t.reply.take().is_some() {
                        self.shared.events.notify(
                            self.id,
                            "pasteConfirm",
                            json!({"token":t.token,"closed":true}),
                        );
                    }
                    if t.selection.is_none() {
                        result = moke_desktop::transfer::finish(
                            &t.original,
                            t.cancel,
                            t.bracket,
                            result,
                        )
                        .await;
                        current = current
                            && (apart || self.can_paste())
                            && self.input() == t.destination
                            && self.shell.as_ref().is_some_and(|s| !s.answer_submitted());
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
                        self.shared.events.finish(t.id, result);
                    } else if let Err(code) = result
                        && !matches!(code, "closed" | "cancelled")
                        && (t.selection.is_some()
                            || self.can_paste() && self.input() == t.destination
                            // Part of it is in the terminal, whoever has the keyboard by now.
                            || code == "interrupted" && self.still_at(t.destination))
                    {
                        let place = if t.selection.is_some() {
                            "copy"
                        } else {
                            "paste"
                        };
                        self.error(&format!("{place}.{code}"));
                    }
                }
                (
                    if active {
                        result.and(delivery)
                    } else {
                        Ok(Delivery::Inline)
                    },
                    current,
                )
            }
        };
        let (outcome, current) = match pending.iter().position(refused) {
            Some(at) if declined && matches!(pending[at], Message::Refused(true)) => {
                pending.drain(..=at);
                (Ok(Delivery::Inline), current)
            }
            _ => (outcome, current && !declined),
        };
        let next = moke_desktop::transfer::release(outcome, current, &pending, begins_paste);
        let overflowed = !matches!(end, End::Missed)
            && (active || !matches!(end, End::Complete(_)))
            && std::mem::take(&mut self.overflowed);
        if matches!(end, End::Boundary) {
            self.discarded = None;
        } else if next.discard_queued(pending.len(), overflowed) {
            self.discarded = Some(self.shared.input_epoch.cut());
        }
        pending.drain(..next.skip);
        pending
    }
    /// The session and the pane are the same, also without the keyboard or in a minimized window.
    fn still_at(&self, destination: Option<Destination>) -> bool {
        let pane = |d: Destination| (d.attempt, d.sample);
        self.shell.is_some() && self.input().map(pane) == destination.map(pane)
    }
    pub(super) fn pasting(&self) -> bool {
        self.transfer
            .as_ref()
            .is_some_and(|t| t.selection.is_none())
    }
}
#[cfg(test)]
pub(super) async fn next(transfer: &mut Option<Transfer>) -> Result<Delivery> {
    match transfer {
        Some(t) if t.cancel.load(Ordering::Acquire) => Err("cancelled"),
        Some(t) => t.task.as_mut().await,
        None => std::future::pending().await,
    }
}
