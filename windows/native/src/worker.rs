// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::control::Desktop as Kernel;
use crate::{
    graphics::Scene,
    session::{Result, Shell},
};
use moke_domain::mouse::{self, LeftButton, MousePane, MouseScreen, Wheel};
use moke_kernel::session::{Input, Snapshot};
use moke_vt::{Frame, Point, engine::VtInput};
use serde_json::json;
use tokio::sync::watch;

mod find;
mod hub;
mod public_key;
use public_key::copy_public_key;
mod links;
mod osc52;
mod probe;
mod recent;
mod status;
use moke_desktop::session::status::Status;
#[cfg(test)]
pub(crate) mod tests;
mod transfer;
#[cfg(not(test))]
use crate::clipboard::exchange;
use serde_json::Value;
#[cfg(test)]
use tests::exchange;
use transfer::Action;

/// For a clipboard access that is about text alone.
const TEXT: moke_desktop::paste::Target = moke_desktop::paste::Target::Text("no_text");

pub fn run(shared: Arc<Shared>, rx: mpsc::UnboundedReceiver<Message>) {
    let _ = std::thread::Builder::new()
        .name("image cleanup".into())
        .spawn(moke_desktop::windows::storage::images::cleanup);
    let kernel = Kernel::new();
    let (draw, frames) = watch::channel(None);
    let runtime = kernel.handle().clone();
    let renderer = shared.clone();
    let (failed, fault) = tokio::sync::oneshot::channel();
    // Drop all frame senders before the scope joins the renderer, including
    // when constructing or closing the hub panics.
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("screen".into())
            .spawn_scoped(scope, move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    runtime.block_on(graphics::render(renderer, frames))
                }));
                if let Err(payload) = result {
                    let _ = failed.send(());
                    std::panic::resume_unwind(payload);
                }
            })
            .expect("renderer");
        let mut hub = hub::Hub::new(shared.clone(), draw);
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            kernel.handle().block_on(async {
                tokio::select! {
                    _ = shared.expired() => {
                        kernel.networks.seal();
                        kernel.networks.terminate();
                    }
                    _ = hub.run(&kernel, rx) => {}
                    _ = fault => {
                        hub.shared.events.notify(0,"error",json!("render"));
                        hub.close(&kernel).await;
                    }
                }
            })
        }));
        if outcome.is_err() {
            kernel.handle().block_on(hub.close(&kernel))
        }
        drop(hub);
        if let Err(panic) = thread.join() {
            std::panic::resume_unwind(panic);
        }
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic)
        }
    });
    kernel.shutdown(shared.deadline());
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Mark {
    row: i64,
    col: u16,
}
impl Mark {
    fn point(self, f: &Frame) -> Point {
        Point {
            row: (self.row - f.shift as i64).clamp(-(f.history as i64), i64::from(f.size.rows) - 1)
                as i32,
            col: self.col.min(f.size.cols - 1),
        }
    }
}
// A retry is speculative until Ready. Keep the old terminal state but
// always use the current surface, size, focus and undo deadline.
struct Previous {
    login: Option<Arc<moke_desktop::remote::Login>>,
    link: Option<Arc<moke_desktop::remote::sessions::Link>>,
    stage: &'static str,
    frame: Option<Arc<Frame>>,
    taken: Arc<Colors>,
    phase: &'static str,
    reason: &'static str,
    detail_code: Option<i32>,
    item: Value,
    home: String,
    cropped: i32,
    typed: bool,
    status: Status,
}
struct View {
    restore: Option<moke_desktop::window::Pane>,
    shared: Arc<Shared>,
    draw: watch::Sender<Option<Scene>>,
    colors: Arc<Colors>,
    window: usize,
    generation: u64,
    id: u64,
    size: Size,
    frame_due: tokio::time::Instant,
    interactive: tokio::time::Instant,
    period: std::time::Duration,
    dirty: bool,
    find: find::Finder,
    shell: Option<Shell>,
    login: Option<Arc<moke_desktop::remote::Login>>,
    link: Option<Arc<moke_desktop::remote::sessions::Link>>,
    stage: &'static str,
    updates: Option<std::pin::Pin<Box<dyn Future<Output = Result<Snapshot>>>>>,
    expires: Option<tokio::time::Instant>,
    phase: &'static str,
    reason: &'static str,
    attachment: Option<hub::Attachment>,
    rollback_from: Option<u64>,
    answered: Option<(u64, Arc<moke_desktop::remote::sessions::Link>)>,
    close_proof: Option<moke_desktop::remote::sessions::CloseProof>,
    remote_list: Value,
    remote_name: String,
    destination: &'static str,
    item: Value,
    home: String,
    custom: String,
    // The group and title that this row is numbered by.
    numbered: Option<(String, String)>,
    look: status::Look,
    status: Status,
    detail_code: Option<i32>,
    last: Value,
    mouse: u32,
    removed: bool,
    opening: Option<(u64, Arc<AtomicBool>)>,
    created_opening: bool,
    previous: Option<Box<Previous>>,
    transfer: Option<transfer::Transfer>,
    /// Files on their way to the server of this view, over any reconnect.
    uploads: Option<moke_desktop::remote::upload::Uploads>,
    revoked: Arc<AtomicBool>,
    early: Vec<Message>,
    shift_enter: Option<input::Stroke>,
    frame: Option<Arc<Frame>>,
    /// The colors which that picture was taken with.
    taken: Arc<Colors>,
    typed: bool,
    focus: bool,
    /// The terminal is in the window in front, where the user looks.
    on_show: bool,
    /// It can be seen, in whatever window is in front.
    in_sight: bool,
    window_lease: Arc<AtomicBool>,
    preedit: String,
    anchor: Option<Mark>,
    end: Option<Mark>,
    held: Option<moke_kernel::selection::VtHeld>,
    serial: u64,
    hover: links::Hover,
    drag: bool,
    click: mouse::PendingClick,
    mouse_button: u32,
    wheel: i32,
    // Hidden part of the top row, measured in 120ths. Retain subpixel motion.
    cropped: i32,
    #[cfg(debug_assertions)]
    device: u64,
    consumed: std::collections::HashSet<u32>,
}

fn begins_paste(message: &Message) -> bool {
    matches!(message, Message::Key(k) if !k.up() && k.paste.is_some())
        || matches!(message, Message::Text(s) if s.chars().any(char::is_control))
}

impl View {
    // A foreground probe can hold keyboard input behind Shift+Enter. A
    // deferred paste and any following Enter belong to the old binding.
    fn discard_deferred_paste(&mut self) {
        if self.shift_enter.is_some()
            && let Some(i) = self.early.iter().position(begins_paste)
        {
            self.early.truncate(i);
        }
    }
    fn new(shared: Arc<Shared>, draw: watch::Sender<Option<Scene>>, colors: Arc<Colors>) -> Self {
        Self {
            taken: colors.clone(),
            colors,
            window_lease: shared.window_lease(),
            shared,
            draw,
            window: 0,
            generation: 0,
            id: 0,
            size: Size::default(),
            frame_due: tokio::time::Instant::now(),
            interactive: tokio::time::Instant::now(),
            period: graphics::refresh_period(),
            dirty: false,
            find: Default::default(),
            shell: None,
            login: None,
            link: None,
            stage: "",
            updates: None,
            expires: None,
            phase: "new",
            restore: None,
            reason: "",
            item: Value::Null,
            attachment: None,
            rollback_from: None,
            answered: None,
            close_proof: None,
            remote_list: Value::Null,
            remote_name: String::new(),
            destination: "",
            home: String::new(),
            custom: String::new(),
            numbered: None,
            look: Default::default(),
            status: Default::default(),
            detail_code: None,
            last: Value::Null,
            mouse: 0,
            removed: false,
            opening: None,
            created_opening: false,
            previous: None,
            transfer: None,
            uploads: None,
            revoked: Default::default(),
            early: Vec::new(),
            shift_enter: None,
            frame: None,
            typed: false,
            focus: false,
            on_show: false,
            in_sight: false,
            preedit: String::new(),
            anchor: None,
            end: None,
            held: None,
            serial: 0,
            hover: Default::default(),
            drag: false,
            click: Default::default(),
            mouse_button: 0,
            wheel: 0,
            cropped: 0,
            #[cfg(debug_assertions)]
            device: 0,
            consumed: Default::default(),
        }
    }
    fn error(&self, code: &str) {
        self.shared.events.notify(self.id, "error", json!(code));
    }
    fn save_previous(&mut self) {
        self.close_proof = None;
        self.previous = Some(Box::new(Previous {
            login: self.login.clone(),
            link: self.link.clone(),
            stage: self.stage,
            frame: self.frame.clone(),
            taken: self.taken.clone(),
            phase: self.phase,
            reason: self.reason,
            detail_code: self.detail_code,
            item: self.item.clone(),
            home: self.home.clone(),
            cropped: self.cropped,
            typed: self.typed,
            status: self.status.take(),
        }));
        self.look = Default::default();
    }
    /// The picture from before a retry stays when that fails.
    fn show_previous(&mut self) {
        if let Some(old) = &self.previous {
            self.frame = old.frame.clone();
            self.taken = old.taken.clone();
            self.paint();
        }
    }
    fn restore_previous(&mut self) -> bool {
        self.close_proof = None;
        let Some(old) = self.previous.take() else {
            return false;
        };
        self.rollback_from = self
            .login
            .as_ref()
            .zip(old.login.as_ref())
            .filter(|(now, before)| now.attempt != before.attempt)
            .map(|(now, _)| now.attempt);
        self.login = old.login;
        self.link = old.link;
        self.stage = old.stage;
        self.frame = old.frame;
        self.taken = old.taken;
        self.phase = old.phase;
        self.reason = old.reason;
        self.detail_code = old.detail_code;
        self.item = old.item;
        self.home = old.home;
        self.cropped = old.cropped;
        self.typed = old.typed;
        self.status = old.status;
        self.look = Default::default();
        self.status.changed = true;
        self.last = Value::Null;
        self.paint();
        true
    }
    fn pane_sample(&self) -> u64 {
        self.shell.as_ref().map_or(0, Shell::pane_sample)
    }
    async fn sync_pane(&mut self) {
        let Some(link) = self.link.as_ref().filter(|l| l.enabled) else {
            return;
        };
        let sample = link.pane_sample();
        if self.shell.is_none() || self.pane_sample() == sample {
            return;
        }
        if self.pasting() {
            self.finish_transfer(Err("cancelled")).await;
        }
        self.early.clear();
        self.preedit.clear();
        self.consumed.clear();
        self.click.cancel();
        if let Some(shell) = &mut self.shell
            && shell.bind_pane(sample).await.is_ok()
        {
            self.status.changed = true;
        }
    }
    fn input(&self) -> Option<Destination> {
        self.login.as_ref().map(|login| Destination {
            view: self.id,
            attempt: login.attempt,
            sample: self.pane_sample(),
            question: self.shell.as_ref().map_or(0, |s| s.question),
            allowed: self.expires.is_none()
                && !login.controlling()
                && self.window != 0
                && self.size.visible()
                && (self.stage == "ready"
                    || (self.stage == "asking"
                        && !login.invalidated()
                        && self
                            .shell
                            .as_ref()
                            .is_some_and(|s| s.question != 0 && !s.answer_submitted()))),
        })
    }
    fn cancelled(&self) -> bool {
        self.opening
            .as_ref()
            .is_some_and(|(_, flag)| flag.load(Ordering::Acquire))
    }
    fn finish_open(&mut self, result: Result<()>) {
        if let Some((id, _)) = self.opening.take() {
            self.created_opening = false;
            self.previous = None;
            if self.link.as_ref().is_some_and(|l| l.enabled) {
                self.shared.events.complete_open(
                    self.id,
                    id,
                    result.map(|()| Some(json!({"view":self.id}))),
                );
            } else {
                self.shared.events.finish(id, result)
            }
        }
    }
    /// Closes for good. A batch on its way is stopped before, as removing its
    /// files needs the connection.
    async fn discard(&mut self, kernel: &Kernel) {
        let uploads = self.uploads.take();
        moke_desktop::remote::upload::Uploads::finish(uploads.as_slice()).await;
        self.close(kernel).await;
    }
    async fn close(&mut self, kernel: &Kernel) {
        // A live connection still removes what an upload wrote. A lost one is
        // not worth the wait.
        if self.phase == "ready"
            && let Some(uploads) = &self.uploads
        {
            uploads.interrupt().await;
        }
        self.close_find().await;
        self.close_proof = None;
        self.answered = None;
        self.attachment = None;
        let reason = if self.shared.events.closing.load(Ordering::Acquire) {
            "closed"
        } else {
            "cancelled"
        };
        self.finish_transfer(Err(reason)).await;
        self.updates = None;
        self.look.invalidate();
        self.look.reported = None;
        self.shift_enter = None;
        self.early.clear();
        self.finish_open(Err(reason));
        if let Some(shell) = self.shell.take() {
            shell.close(kernel).await;
        }
    }
    async fn update(&mut self, kernel: &Kernel, snapshot: Snapshot) {
        if self.cancelled() {
            return;
        }
        timing::mark("snapshot");
        let clipboard = osc52::sample(&snapshot.update.events);
        let _ = self.sync_visibility().await;
        self.program_copy(clipboard).await;
        self.observe(&snapshot);
        if self
            .shell
            .as_ref()
            .is_some_and(|s| s.encoding_revision != snapshot.update.encoding_revision)
        {
            self.discard_deferred_paste();
        }
        if self.pasting()
            && (!matches!(
                snapshot.stage,
                moke_kernel::rules::Stage::Ready | moke_kernel::rules::Stage::Asking
            ) || self
                .transfer
                .as_ref()
                .is_some_and(|t| t.revision != snapshot.update.encoding_revision))
        {
            self.finish_transfer(Err("cancelled")).await;
        }
        if self.login.is_some() {
            use moke_kernel::rules::Stage::*;
            let stage = match snapshot.stage {
                Connecting | Unmeasured => "connecting",
                Trust => "trust",
                Authenticating => "login",
                Asking => "asking",
                Opening => "opening",
                Ready => self.link.as_ref().map_or("ready", |l| l.ready_stage()),
                _ => "disconnected",
            };
            if stage != self.stage || self.shell.as_ref().unwrap().question != snapshot.question {
                self.early.clear();
                self.preedit.clear();
                self.consumed.clear();
                self.finish_transfer(Err("cancelled")).await;
                self.stage = stage;
                self.status.changed = true;
            }
        }
        let shell = self.shell.as_mut().unwrap();
        shell.question = snapshot.question;
        shell.through = snapshot.through;
        shell.encoding_revision = snapshot.update.encoding_revision;
        shell.history_generation = snapshot.update.history_generation;
        if self.login.is_none() && session::ready(&snapshot) && shell.control.is_none() {
            shell.control = shell
                .session
                .extension()
                .await
                .and_then(|ext| ext.downcast::<moke_pty::Control>().ok());
        }
        if let Some(marker) = shell.directory_token.as_deref()
            && let Some(path) = snapshot.update.events.iter().rev().find_map(|e| {
                if let moke_vt::engine::EngineEffect::Directory { uri, .. } = &e.effect {
                    crate::shell::reported_directory(uri, marker)
                } else {
                    None
                }
            })
        {
            self.report_directory(path);
        }
        self.mouse = snapshot.update.mouse_mode.into();
        if self.window != 0 {
            self.shared.mouse.store(self.mouse, Ordering::Release);
        }
        if self.cancelled() {
            return;
        }
        if session::ready(&snapshot) && self.opening.is_some() && self.phase != "attaching" {
            if let Some(link) = &self.link
                && link.enabled
            {
                link.remember_server(&self.shell.as_ref().unwrap().session)
                    .await;
                self.early.clear();
                self.stage = link.ready_stage();
                if self.stage == "opening" {
                    self.phase = "attaching";
                    self.attachment = Some(hub::Attachment::new(tokio::time::Instant::now()));
                }
            }
            if self.phase != "attaching" {
                self.phase = "ready";
            }
            let _ = self.sync_visibility().await;
            self.status.changed = true;
            self.changed_io();
            if let Some(login) = &self.login {
                recent::connected(kernel.catalog.clone(), self.shared.clone(), login.host.card.clone());
            }
            if self.phase == "ready" {
                self.finish_open(Ok(()));
            }
            for msg in std::mem::take(&mut self.early) {
                if let Err(code) = self.action(kernel, msg).await {
                    self.error(code);
                }
            }
        }
        if snapshot.stage.terminal() || self.window != 0 && self.size.visible() {
            let now = tokio::time::Instant::now();
            if now < self.interactive || now >= self.frame_due || snapshot.stage.terminal() {
                self.dirty = false;
                self.frame_due = now + self.period;
                if let Err(code) = self.refresh().await {
                    self.error(code);
                }
            } else {
                self.dirty = true;
            }
        }
        if snapshot.stage.terminal() {
            self.status.changed = true;
            if self.login.is_some() {
                self.show_previous();
            }
            if let Some(login) = &self.login {
                // A mosh socket can be ready for input before its first reply.
                let failed = self.opening.is_some() || snapshot.failure_key == "Unanswered";
                login.closed(snapshot.failure.as_ref());
                self.phase = if failed { "failed" } else { "ended" };
                self.reason = if failed {
                    login.open_failure(&snapshot.failure_key, snapshot.failure.as_ref())
                } else {
                    ""
                };
                self.finish_open(Err(self.reason));
                self.close(kernel).await;
                return;
            }
            let crash = matches!(
                snapshot.exit,
                Some(0xc0000005 | 0xc000001d | 0xc0000094 | 0xc00000fd | 0xc0000409)
            );
            if !moke_domain::desktop_session::keep_after_exit(self.typed, crash)
                && self.opening.is_none()
            {
                self.removed = true;
                if self.expires.is_none() {
                    self.shared
                        .events
                        .notify(self.id, "exit", json!(snapshot.exit));
                }
            } else if self.opening.is_some() {
                self.phase = "failed";
                self.detail_code = self
                    .shell
                    .as_ref()
                    .and_then(|s| s.diagnostic.get().copied());
                self.reason = match snapshot.failure_key.as_str() {
                    "ShellMissing" => "missing",
                    "ShellDenied" => "denied",
                    "ShellBlocked" => "blocked",
                    _ => "start",
                };
            } else {
                self.phase = "ended";
                self.reason = if crash { "crash" } else { "" };
                self.detail_code = snapshot.exit.map(|v| v as i32);
            }
            self.finish_open(Err("start"));
            self.close(kernel).await;
        } else if self.shell.is_some() {
            self.updates = Some(Box::pin(session::next(self.shell.as_ref())));
        }
    }
    async fn action(&mut self, _kernel: &Kernel, msg: Message) -> Result<()> {
        // Keep Enter and typed text behind the paste. Interrupt and shutdown
        // must remain responsive even while waiting for clipboard data.
        let interrupt = matches!(&msg, Message::Key(k) if !k.up() && k.interrupt());
        let paste = begins_paste(&msg);
        if self.waiting_for_paste() {
            if let Message::Key(k) = &msg
                && k.up()
            {
                self.consumed.remove(&k.vk);
            }
            if interrupt {
                self.finish_transfer(Err("cancelled")).await;
                return Ok(());
            }
            if matches!(
                msg,
                Message::Key(_) | Message::Text(_) | Message::Compose(_) | Message::Pointer(..)
            ) {
                return Ok(());
            }
        }
        // Never capture a clipboard item on behalf of a future connection.
        if paste && !self.can_paste() {
            return Ok(());
        }
        if (self.opening.is_some() && self.login.is_none()
            || self.shift_enter.is_some()
            || self.pasting() && !interrupt)
            && matches!(msg, Message::Key(_) | Message::Text(_))
        {
            if self.early.len() >= 256 {
                return Err("busy");
            }
            self.early.push(msg);
            return Ok(());
        }
        match msg {
            Message::Command(_, id, op, cancel, args) => {
                let result = if cancel.load(Ordering::Acquire) {
                    Err("cancelled")
                } else {
                    match op {
                        Op::SelectAll => match self.gesture(None).await {
                            Ok(()) => self.auto_copy().await,
                            other => other,
                        },
                        Op::Copy if self.end.is_none() => Ok(()),
                        Op::PasteDecision => {
                            self.decide_paste(
                                args["token"].as_u64().unwrap(),
                                args["accept"] == true,
                            )
                            .await
                        }
                        Op::Upload => {
                            self.decide_upload(
                                args["token"].as_u64().unwrap(),
                                args["action"].as_str().unwrap(),
                            )
                            .await
                        }
                        Op::Copy | Op::Paste | Op::DropFiles => {
                            let action = if op == Op::Copy {
                                Action::Copy { automatic: false }
                            } else if op == Op::DropFiles {
                                Action::Files(
                                    serde_json::from_value(args["paths"].clone())
                                        .map_err(|_| "invalid")?,
                                )
                            } else {
                                Action::Paste(args["sequence"].as_u64().unwrap_or_default() as u32)
                            };
                            match self.start_transfer(action, id, cancel).await {
                                // The transfer answers, unless there was nothing to copy.
                                Ok(()) if self.transfer.is_some() => return Ok(()),
                                result => result,
                            }
                        }
                        #[cfg(debug_assertions)]
                        Op::ResetDevice | Op::FailDevice => {
                            self.device = if op == Op::FailDevice {
                                u64::MAX
                            } else {
                                self.device.wrapping_add(1)
                            };
                            self.paint();
                            Ok(())
                        }
                        #[cfg(debug_assertions)]
                        Op::Panic => panic!("test panic"),
                        _ => Err("invalid"),
                    }
                };
                if self.link.as_ref().is_some_and(|l| l.enabled) {
                    self.shared
                        .events
                        .complete(id, result.map(|()| Some(json!({"view":self.id}))));
                } else {
                    self.shared.events.finish(id, result)
                };
            }
            Message::Size(s, generation) => {
                if self.pasting() && (generation != self.generation || !s.visible()) {
                    self.finish_transfer(Err("cancelled")).await;
                }
                self.generation = generation;
                if self.size.dpi != s.dpi {
                    self.period = graphics::refresh_period();
                }
                self.size = s;
                self.sync_visibility().await?;
                if self.id == PREVIEW && s.visible() {
                    self.sample()?;
                    self.focus = true;
                    self.paint();
                } else if s.visible()
                    && let Some(shell) = &mut self.shell
                {
                    shell.resize(s.grid()).await?;
                    self.refresh().await?;
                } else {
                    self.paint()
                }
            }
            Message::Surface {
                generation,
                window,
                view,
            } => {
                self.generation = generation;
                if self.pasting() {
                    self.early.clear();
                }
                self.finish_transfer(Err("cancelled")).await;
                self.consumed.clear();
                // Wait for this binding's first size. Replaying the previous
                // window's extent would publish an unattachable swap chain.
                self.hover = Default::default();
                self.size = Size::default();
                self.dirty = false;
                self.window = window;
                self.id = view;
                self.sync_visibility().await?;
                if window != 0 {
                    self.shared.mouse.store(self.mouse, Ordering::Release);
                    self.shared
                        .selected
                        .store(self.end.is_some(), Ordering::Release);
                    self.shared
                        .events
                        .notify(self.id, "selection", json!(self.end.is_some()));
                }
            }
            Message::Pointer(p, sequence, drawn) => {
                match self.panel_pointer(p, sequence, drawn).await {
                    Err("changed") => {
                        self.select(false);
                        self.paint();
                    }
                    other => other?,
                }
            }
            Message::Key(k) => self.key(k).await?,
            Message::Text(text) if !text.is_empty() => {
                if paste {
                    self.start_transfer(Action::Text(text), 0, Default::default())
                        .await?;
                } else {
                    self.write_with(async |shell| shell.text(text).await)
                        .await?;
                }
            }
            Message::Compose(s) => {
                if self.shell.as_ref().is_some_and(|shell| shell.question != 0) {
                    self.preedit.clear();
                    return Ok(());
                }
                if !s.is_empty() {
                    if let Some(shell) = &self.shell {
                        shell.session.moved_on();
                    }
                    if self.frame.as_ref().is_some_and(|f| f.first != 0) {
                        self.scroll(i32::MIN).await?;
                    }
                }
                self.preedit = s;
                self.paint();
            }
            Message::Activation => self.sync_visibility().await?,
            Message::Focus(binding) => {
                if self.pasting() {
                    self.finish_transfer(Err("cancelled")).await;
                }
                self.discard_deferred_paste();
                self.focus = binding.is_some();
                if !self.focus {
                    self.hover = Default::default();
                }
                if let Some(revoked) = binding {
                    self.revoked = revoked;
                } else {
                    self.consumed.clear();
                }
                self.sync_visibility().await?;
                self.paint();
            }
            Message::NetworkSave(..)
            | Message::SaveKey(..)
            | Message::Link { .. }
            | Message::SaveHost(..)
            | Message::Appearance(_)
            | Message::Answer { .. }
            | Message::Bound(..)
            | Message::Shutdown
            | Message::Cancel
            | Message::Text(_) => {}
        }
        Ok(())
    }
    fn range(&self) -> Option<(Point, Point)> {
        let f = self.frame.as_ref()?;
        let a = self.anchor?.point(f);
        let b = self.end?.point(f);
        Some(if (a.row, a.col) <= (b.row, b.col) {
            (a, b)
        } else {
            (b, a)
        })
    }
    fn select(&mut self, active: bool) {
        if !active {
            self.anchor = None;
            self.end = None;
            self.held = None;
            self.drag = false;
        }
        if self.window != 0 && self.shared.selected.swap(active, Ordering::AcqRel) != active {
            self.shared
                .events
                .notify(self.id, "selection", json!(active));
        }
    }
    async fn refresh(&mut self) -> Result<()> {
        if self.login.is_some() && self.previous.is_some() && self.stage != "asking" {
            self.paint();
            return Ok(());
        }
        let Some(shell) = &mut self.shell else {
            return Ok(());
        };
        timing::mark("frame.begin");
        let (frame, update) = shell.frame(self.find.request(self.size)).await?;
        let frame = Arc::new(frame);
        timing::mark("frame.end");
        let changed = self
            .frame
            .as_ref()
            .is_some_and(|old| old.epoch != frame.epoch || old.size != frame.size);
        if frame.first == 0 {
            self.cropped = 0;
        }
        self.frame = Some(frame);
        self.taken = self.colors.clone();
        if changed {
            self.select(false)
        } else if let Some(held) = self.held
            && shell.geometry(held).await.is_err()
        {
            self.select(false);
        }
        if let Some(update) = update {
            if changed {
                self.cropped = 0;
            }
            self.find_update(update);
        }
        self.refresh_hover().await;
        self.paint();
        Ok(())
    }
    /// What the settings page shows of the colors and the font.
    fn sample(&mut self) -> Result<()> {
        let grid = self.size.grid();
        let mut sample = moke_vt::Terminal::new(grid, 512).map_err(|_| "frame")?;
        sample.set_palette(self.colors.table).map_err(|_| "frame")?;
        let content = concat!(
            "\x1b[1;32muser@host\x1b[0m:\x1b[34m~/app\x1b[0m$ ls\r\n",
            "\x1b[34msrc\x1b[0m  README.md  \x1b[32mdeploy.sh\x1b[0m  \x1b[36m笔记.md\x1b[0m\r\n",
            "\x1b[35mif\x1b[0m x >= \x1b[33m0\x1b[0m && x != n { }  你好  0O1lI"
        );
        sample.feed(content.as_bytes()).map_err(|_| "frame")?;
        let mut frame = sample
            .read_rows(
                sample.version(),
                0,
                usize::from(grid.rows)
                    .min(65536 / usize::from(grid.cols))
                    .min(256),
            )
            .map_err(|_| "frame")?;
        frame.shape = 1;
        self.frame = Some(Arc::new(frame));
        self.taken = self.colors.clone();
        Ok(())
    }
    /// Draws with new colors, and tells the programs.
    async fn recolor(&mut self, colors: Arc<Colors>) -> Result<()> {
        let before = std::mem::replace(&mut self.colors, colors);
        if self.id == PREVIEW && self.size.visible() {
            self.sample()?;
        } else if let Some(shell) = &self.shell
            && self.colors.table != before.table
        {
            shell.recolor(&self.colors.table).await;
            if self.window != 0 && self.size.visible() {
                match self.refresh().await {
                    // It has just ended. Its last picture is on the way.
                    Err("closed") => (),
                    done => return done,
                }
            }
        }
        self.paint();
        Ok(())
    }
    fn paint(&self) {
        if self.window == 0 {
            return;
        }
        if !self.size.visible() || self.frame.is_none() {
            self.draw.send_replace(None);
            return;
        }
        let frame = self.frame.as_ref().unwrap().clone();
        let cursor = ((frame.cursor.row - frame.first) as u32) << 16 | u32::from(frame.cursor.col);
        let followed = pack_followed(moke_desktop::notice::Watched::new(&frame));
        let moved = self.shared.cursor.swap(cursor, Ordering::AcqRel) != cursor;
        if self.shared.followed.swap(followed, Ordering::AcqRel) != followed || moved {
            self.shared.events.wake.signal()
        }
        self.draw.send_replace(Some(Scene {
            table: self.colors.draw(&frame.colors, &self.taken),
            colors: self.colors.clone(),
            crop: self.crop_pixels(&frame),
            frame,
            selection: self.range(),
            highlights: self.find.marks.clone(),
            underline: self.hover.spans.clone(),
            size: self.size,
            text: self.shared.text.load(Ordering::Acquire),
            generation: self.generation,
            #[cfg(debug_assertions)]
            device: self.device,
            preedit: self.preedit.clone(),
            focus: self.focus,
            view: self.id,
        }));
    }
    async fn write(&mut self, input: Input) -> Result<()> {
        self.write_with(async |shell| shell.write(input, true).await)
            .await
    }
    async fn write_with(&mut self, write: impl AsyncFnOnce(&Shell) -> Result<()>) -> Result<()> {
        let Some(shell) = &self.shell else {
            return Ok(());
        };
        let history = self.frame.as_ref().is_some_and(|f| f.first != 0);
        // A key echo often follows a mode or cursor update in the same
        // refresh interval. Keep both eligible for immediate presentation.
        self.interactive = tokio::time::Instant::now() + self.period;
        timing::mark("write.begin");
        write(shell).await?;
        timing::mark("write.end");
        self.typed = true;
        self.changed_io();
        self.select(false);
        if history {
            self.refresh().await?
        } else {
            self.paint()
        }
        Ok(())
    }
    async fn key(&mut self, k: input::Stroke) -> Result<()> {
        if k.up() && self.consumed.remove(&k.vk) {
            return Ok(());
        }
        // Once a copy has cleared the selection, repeats of the same press
        // must not turn into an interrupt. A new press after release can.
        if !k.up() && k.letter == Some('C') && self.consumed.contains(&k.vk) {
            return Ok(());
        }
        if !k.up() && k.interrupt() && self.pasting() {
            self.finish_transfer(Err("cancelled")).await;
            self.early.clear();
            self.consumed.clear();
            self.select(false);
        }
        if self.login.is_none()
            && !k.up()
            && k.vk == 13
            && k.shift()
            && !k.ctrl()
            && !k.alt()
            && self.shell.is_some()
        {
            self.shift_enter = Some(k);
            self.look.invalidate();
            self.start_probe();
            return Ok(());
        }
        let alternate = self.frame.as_ref().is_some_and(|f| f.alternate);
        if let Some(local) = k.local(self.end.is_some() && !self.pasting(), alternate) {
            self.consumed.insert(k.vk);
            let action = match local {
                input::Local::Copy if self.end.is_none() => return Ok(()),
                input::Local::Copy => Action::Copy { automatic: false },
                input::Local::Paste(sequence) => Action::Paste(sequence),
                input::Local::Pages(pages) => {
                    let rows = i32::from(self.size.grid().rows) - 1;
                    return self.scroll(rows * pages).await;
                }
            };
            return self.start_transfer(action, 0, Default::default()).await;
        }
        let input = input::encode(k);
        if k.up() || matches!(k.vk, 16..=18) {
            // Login questions accept only text. The preceding press may
            // already have submitted the answer before the next snapshot.
            if let Some(s) = &self.shell
                && s.question == 0
            {
                s.write(input, false).await?
            }
            return Ok(());
        }
        self.write(input).await
    }
    async fn scroll(&mut self, lines: i32) -> Result<()> {
        if let (Some(shell), Some(frame)) = (&self.shell, &self.frame) {
            shell.scroll(lines, frame).await?;
            self.cropped = 0;
            self.refresh().await?;
        }
        Ok(())
    }
    async fn pointer(&mut self, p: Pointer, sequence: u32) -> Result<()> {
        let pane = self
            .link
            .as_ref()
            .and_then(|link| link.mouse_pane(self.pane_sample(), std::time::Instant::now()));
        self.point(p, sequence, pane).await
    }
    /// `pane` is what the multiplexer told of the pane shown now, if anything.
    async fn point(&mut self, p: Pointer, sequence: u32, pane: Option<MousePane>) -> Result<()> {
        let Some(f) = self.frame.as_ref() else {
            return Ok(());
        };
        let g = f.size;
        let x =
            ((p.x - self.size.padding()) / i32::from(g.cell_width)).clamp(0, i32::from(g.cols) - 1);
        let crop = self.crop_pixels(f);
        let y = ((p.y - self.size.px(10) as i32 + crop) / i32::from(g.cell_height))
            .clamp(0, i32::from(g.rows) - 1 + i32::from(crop > 0));
        let cell = (x, y + f.first);
        let shift = p.modifiers & input::SHIFT != 0;
        let screen = MouseScreen {
            reports: f.modes.mouse,
            alternate: f.alternate,
        };
        if !f.modes.mouse {
            self.mouse_button = 0;
        }
        let left = mouse::left_button(screen, shift, pane);
        let turned = mouse::wheel(screen, shift);
        let mouse = match p.action {
            3 => turned == Wheel::Program,
            1 if p.button == 1 => left == LeftButton::Program,
            // Whoever got the press also gets what follows it.
            _ if p.button == 1 => self.mouse_button != 0,
            _ => f.modes.mouse && (!shift || self.mouse_button != 0) && !self.drag,
        };
        if p.action == 1 && p.button == 1 {
            self.click.press(left, p.clicks, cell);
        }
        let mut steps = 1;
        if p.action == 3 {
            let factor = if mouse { 1 } else { input::wheel_lines(g.rows) };
            if turned == Wheel::History {
                self.wheel = 0;
                let (lines, cropped) = advance(
                    f.first,
                    f.history,
                    self.cropped,
                    p.delta.saturating_mul(factor),
                );
                if lines != 0 {
                    let Some(shell) = &self.shell else {
                        return Ok(());
                    };
                    shell.scroll(lines, f).await?;
                    self.cropped = cropped;
                    self.refresh().await?;
                } else if self.cropped != cropped {
                    self.cropped = cropped;
                    self.refresh_hover().await;
                    self.paint();
                }
                return Ok(());
            }
            self.wheel = self.wheel.saturating_add(p.delta.saturating_mul(factor));
            let lines = (self.wheel / 120).clamp(-1024, 1024);
            self.wheel %= 120;
            if lines == 0 {
                return Ok(());
            }
            steps = lines.unsigned_abs() as usize;
            if turned == Wheel::Arrows {
                let key = if lines > 0 { "DPAD_UP" } else { "DPAD_DOWN" };
                return self
                    .write(Input::Encode(
                        VtInput::Physical {
                            key: key.into(),
                            modifiers: 0,
                        },
                        steps,
                    ))
                    .await;
            }
        }
        if !mouse && p.button == 3 && p.action == 1 {
            return self
                .start_transfer(
                    if self.end.is_some() && !self.shared.auto_copy.load(Ordering::Acquire) {
                        Action::Copy { automatic: false }
                    } else {
                        Action::Paste(sequence)
                    },
                    0,
                    Default::default(),
                )
                .await;
        }
        let modifiers =
            if p.modifiers & 8 != 0 { 16 } else { 0 } | if p.modifiers & 16 != 0 { 8 } else { 0 };
        let encode = |code: u32, pressed, steps| {
            Input::Encode(
                VtInput::Mouse {
                    button: (code | modifiers) as u8,
                    x: x + 1,
                    y: y + 1,
                    pressed,
                },
                steps,
            )
        };
        if mouse {
            let button = match p.action {
                3 => {
                    if p.delta > 0 {
                        64
                    } else {
                        65
                    }
                }
                1 => {
                    self.mouse_button = p.button;
                    p.button.saturating_sub(1)
                }
                2 | 4 if self.mouse_button != 0 => std::mem::take(&mut self.mouse_button) - 1,
                0 if f.modes.any_motion || (self.mouse_button != 0 && f.modes.button_motion) => {
                    32 + if self.mouse_button == 0 {
                        3
                    } else {
                        self.mouse_button - 1
                    }
                }
                _ => return Ok(()),
            };
            if let Some(shell) = &self.shell {
                let pressed = !matches!(p.action, 2 | 4);
                shell.write(encode(button, pressed, steps), false).await?;
            }
            return Ok(());
        }
        use moke_kernel::selection::{Granularity, Pointer as Gesture};
        if p.action == 1 && p.button == 1 {
            let unit = match p.clicks {
                2 => Granularity::Word,
                3 => Granularity::Line,
                _ => Granularity::Character,
            };
            let action = match (shift, self.held) {
                (true, Some(h)) => Gesture::Shift { id: h.id },
                _ => Gesture::Start(unit),
            };
            self.gesture(Some((cell.1, x, action))).await?;
            self.drag = true;
            return Ok(());
        }
        match p.action {
            0 => self.click.moved(cell),
            4 => self.click.cancel(),
            _ => (),
        }
        if self.drag && p.action == 0 {
            if p.y < 0 || p.y >= self.size.height as i32 {
                self.scroll(if p.y < 0 { 1 } else { -1 }).await?;
            }
            let Some(held) = self.held else { return Ok(()) };
            let frame = self.frame.as_ref().unwrap();
            if self.end.is_none()
                && self.anchor.is_some_and(|m| {
                    m.point(frame)
                        == Point {
                            row: y + frame.first,
                            col: x as u16,
                        }
                })
            {
                return Ok(());
            }
            self.gesture(Some((y + frame.first, x, Gesture::Drag { id: held.id })))
                .await?;
        } else if matches!(p.action, 2 | 4) {
            let dragged = std::mem::take(&mut self.drag);
            if self.click.release(cell)
                && let Some(shell) = &self.shell
            {
                let both = [true, false].map(|pressed| encode(0, pressed, 1));
                shell.send(both, false).await?;
            } else if dragged && p.action == 2 {
                self.auto_copy().await?;
            }
        }
        Ok(())
    }
    async fn gesture(
        &mut self,
        at: Option<(i32, i32, moke_kernel::selection::Pointer)>,
    ) -> Result<()> {
        use moke_kernel::selection::{Granularity::Character, Pointer::Start};
        let shell = self.shell.as_mut().ok_or("closed")?;
        let frame = self.frame.as_ref().ok_or("changed")?;
        self.serial += 1;
        let range = match shell.gesture(frame, self.serial, at).await {
            Ok(r) => r,
            Err(e) => {
                self.select(false);
                self.paint();
                return Err(e);
            }
        };
        let mark = |p: Point| Mark {
            row: i64::from(p.row) + range.shift,
            col: p.col,
        };
        self.held = Some(range.held);
        self.anchor = Some(mark(range.start));
        let single = matches!(at, Some((_, _, Start(Character))));
        self.end = (!single).then(|| mark(range.end));
        if single {
            if self.shared.selected.swap(false, Ordering::AcqRel) {
                self.shared
                    .events
                    .notify(self.id, "selection", json!(false));
            }
        } else {
            self.select(true);
        }
        self.paint();
        Ok(())
    }
    async fn auto_copy(&mut self) -> Result<()> {
        if self.end.is_some() && self.shared.auto_copy.load(Ordering::Acquire) {
            let action = Action::Copy { automatic: true };
            self.start_transfer(action, 0, Default::default()).await?;
        }
        Ok(())
    }
}

// The engine holds a content anchor at the first partially visible line.
// The renderer only needs to translate the grid within that line.
fn advance(first: i32, history: usize, cropped: i32, units: i32) -> (i32, i32) {
    let from_bottom = (-first * 120 - cropped)
        .saturating_add(units)
        .clamp(0, history as i32 * 120);
    let rows = (from_bottom + 119) / 120;
    (first + rows, rows * 120 - from_bottom)
}

#[test]
fn fine_scroll_keeps_the_fraction_when_changing_direction() {
    assert_eq!(advance(0, 10, 0, 8), (1, 112));
    assert_eq!(advance(-1, 10, 112, -4), (0, 116));
    assert_eq!(advance(-1, 10, 116, -8), (-1, 0));
    assert_eq!(advance(-1, 10, 112, 112), (0, 0));
    assert_eq!(advance(-9, 10, 0, 240), (1, 0));
}
