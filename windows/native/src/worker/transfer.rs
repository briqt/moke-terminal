// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::transfer::{Delivery, queued_start};
use moke_desktop::{paste::Target, remote::upload::Goal};
use moke_kernel::session::InputPlace;
use std::sync::atomic::AtomicU64;
use std::{cell::RefCell, pin::Pin, rc::Rc};
use tokio::sync::oneshot;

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
    pub(super) revision: i64,
    destination: Option<Destination>,
    keep_selection: bool,
    pub(super) cancel: Arc<AtomicBool>,
    selection: Option<(Mark, Mark)>,
    bracket: Arc<AtomicBool>,
    original: moke_kernel::session::Session,
    pub(super) task: Pin<Box<dyn Future<Output = Result<Delivery>>>>,
}

impl View {
    pub(super) fn skip_revoked_paste(&mut self) {
        self.orphaned |=
            self.revoked.load(Ordering::Acquire) || self.detached.load(Ordering::Acquire);
    }

    pub(super) fn can_paste(&self) -> bool {
        self.focus
            && self.shell.is_some()
            && !self.revoked.load(Ordering::Acquire)
            && !self.detached.load(Ordering::Acquire)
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

    // Only an explicit reply to this prompt can release the prepared text.
    // Queued key events, including an earlier Enter, are never replies.
    pub(super) async fn decide_paste(&mut self, token: u64, accept: bool) -> Result<()> {
        let t = self
            .transfer
            .as_ref()
            .filter(|t| t.token == token)
            .ok_or("stale")?;
        if !self.waiting_for_paste() {
            return Err("stale");
        }
        self.early.clear();
        if !accept {
            self.finish_transfer(Err("cancelled")).await;
            return Ok(());
        }
        if !self.can_paste()
            || t.cancel.load(Ordering::Acquire)
            || t.destination != self.input()
            || self
                .shell
                .as_ref()
                .is_none_or(|s| s.encoding_revision != t.revision)
        {
            self.finish_transfer(Err("cancelled")).await;
            return Err("stale");
        }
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
            self.skip_revoked_paste();
            return if id == 0 { Ok(()) } else { Err("stale") };
        }
        if self.transfer.is_some() || self.shift_enter.is_some() {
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
                crate::selection::BINDING,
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
        let revoked = self.detached.clone();
        let revision = shell.encoding_revision;
        let destination = self.input();
        let attempt = destination.map_or(0, |d| d.attempt);
        let sample = destination.map_or(0, |d| d.sample);
        let view = self.id;
        let shared = self.shared.clone();
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let size = self.size;
        let reply = Rc::new(RefCell::new(None));
        let prompt = reply.clone();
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
            let Some(paste) = work
                .prepare(value, flag.clone(), revoked.clone(), opening)
                .await?
            else {
                return Ok(Delivery::Inline);
            };
            if let Some(preview) = paste.preview() {
                if revoked.load(Ordering::Acquire) || flag.load(Ordering::Acquire) {
                    return Err("cancelled");
                }
                let (tx, rx) = oneshot::channel();
                prompt.replace(Some(tx));
                let row = shared.cursor.load(Ordering::Acquire) >> 16;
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
            }
            moke_desktop::transfer::send(paste, flag, revoked, open).await?;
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
            revision,
            destination,
            cancel,
            selection,
            bracket,
            original: shell.session.clone(),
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
        let shell = self.shell.as_ref().ok_or("closed")?;
        let login = self.login.as_ref().ok_or("stale")?;
        if self.stage != "ready" || self.phase != "ready" {
            return Err("closed");
        }
        if action == "insert" {
            return uploads.insert(token, &shell.session).await;
        }
        uploads.confirm(
            token,
            Goal {
                session: shell.session.clone(),
                user: login.host.target.host.endpoint.username.clone(),
                place: self.place().await,
            },
        )
    }

    /// Only a completed operation can release deferred input. Explicit stops
    /// and binding changes go straight to finish_transfer and discard it.
    pub(super) async fn resume_transfer(&mut self, kernel: &Kernel, delivery: Result<Delivery>) {
        let paste = self.pasting();
        self.finish_transfer(delivery).await;
        if paste && !matches!(delivery, Ok(Delivery::Inline)) {
            self.skip_revoked_paste();
        }
        let pending = std::mem::take(&mut self.early);
        if !paste && matches!(delivery, Err("closed" | "cancelled")) {
            return;
        }
        for msg in pending {
            // The UI can revoke focus while the previous key is being sent.
            // Ordinary keys do not go through start_transfer's focus check.
            if paste && !self.can_paste() {
                break;
            }
            if let Err(code) = self.action(kernel, msg).await {
                self.error(code);
            }
        }
    }

    pub(super) async fn finish_transfer(&mut self, delivery: Result<Delivery>) {
        let Some(t) = self.transfer.take() else {
            return;
        };
        t.cancel.store(true, Ordering::Release);
        drop(t.task);
        if t.reply.take().is_some() {
            self.shared.events.notify(
                self.id,
                "pasteConfirm",
                json!({"token":t.token,"closed":true}),
            );
        }
        let mut result = delivery.map(|_| ());
        if t.selection.is_none() {
            result = moke_desktop::transfer::finish(&t.original, t.cancel, t.bracket, result).await;
            if !self.can_paste()
                || self.input() != t.destination
                || self
                    .shell
                    .as_ref()
                    .is_none_or(|s| s.answer_submitted() || s.encoding_revision != t.revision)
            {
                self.early.clear();
            } else {
                let skip = queued_start(result.and(delivery), &self.early, begins_paste);
                self.early.drain(..skip);
            }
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
            && (t.selection.is_some() || self.can_paste() && self.input() == t.destination)
        {
            let place = if t.selection.is_some() {
                "copy"
            } else {
                "paste"
            };
            self.error(&format!("{place}.{code}"))
        }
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
