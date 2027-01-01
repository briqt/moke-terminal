// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::control::Desktop as Kernel;
use crate::{
    graphics::Scene,
    session::{Result, Shell},
};
use moke_desktop::pointer::{self, Motion};
use moke_domain::mouse::MousePane;
use moke_kernel::session::{Input, Snapshot};
#[cfg(test)]
use moke_vt::engine::VtInput;
use moke_vt::{Frame, Point};
use serde_json::json;
use tokio::sync::watch;

mod find;
mod hub;
pub(crate) use hub::FileData;
mod public_key;
use public_key::copy_public_key;
mod links;
mod osc52;
mod pointer_input;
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
use transfer::{Action, End};

/// For a clipboard access that is about text alone.
const TEXT: moke_desktop::paste::Target = moke_desktop::paste::Target::Text("no_text");

pub fn run(
    shared: Arc<Shared>,
    rx: mpsc::UnboundedReceiver<Message>,
    roster: watch::Receiver<Vec<Arc<Surface>>>,
) {
    let _ = std::thread::Builder::new()
        .name("image cleanup".into())
        .spawn(moke_desktop::windows::storage::images::cleanup);
    let mut kernel = Kernel::new();
    let runtime = kernel.handle().clone();
    let renderer = shared.clone();
    let (failed, fault) = tokio::sync::oneshot::channel();
    std::thread::scope(|scope| {
        // The window outlives the worker. Stop its renderer before joining,
        // including when constructing or closing the hub panics.
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("screen".into())
            .spawn_scoped(scope, move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    runtime.block_on(async {
                        tokio::select! {
                            _ = stopped => (),
                            _ = graphics::render(renderer, roster) => (),
                        }
                    })
                }));
                if let Err(payload) = result {
                    let _ = failed.send(());
                    std::panic::resume_unwind(payload);
                }
            })
            .expect("renderer");
        let mut hub = hub::Hub::new(shared.clone());
        hub.start_files(&mut kernel);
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
        drop(stop);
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
    first_grid: Option<moke_vt::Size>,
    after: Option<u64>,
    shared: Arc<Shared>,
    surface: Arc<Surface>,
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
    departed: Arc<AtomicBool>,
    /// Last input generation invalidated by a missing part of a paste.
    discarded: Option<u64>,
    early: Vec<Message>,
    overflowed: bool,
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
    motion: Motion,
    // Hidden part of the top row, measured in 120ths. Retain subpixel motion.
    cropped: i32,
    #[cfg(debug_assertions)]
    device: u64,
    consumed: std::collections::HashSet<u32>,
}

fn begins_paste(message: &Message) -> bool {
    matches!(message, Message::Key(k, _) if !k.up() && k.paste.is_some())
        || matches!(message, Message::Text(s, _) if s.chars().any(char::is_control))
}

impl View {
    fn new(shared: Arc<Shared>, colors: Arc<Colors>) -> Self {
        Self {
            taken: colors.clone(),
            colors,
            window_lease: shared.window_lease(),
            shared,
            surface: Default::default(),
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
            first_grid: None,
            after: None,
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
            departed: Arc::new(AtomicBool::new(true)),
            discarded: None,
            early: Vec::new(),
            overflowed: false,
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
            motion: Default::default(),
            cropped: 0,
            #[cfg(debug_assertions)]
            device: 0,
            consumed: Default::default(),
        }
    }
    fn launch_grid(&mut self) -> moke_vt::Size {
        if let Some(size) = self.first_grid.take() {
            return size;
        }
        if self.size.visible() {
            self.size.grid()
        } else {
            moke_vt::Size {
                cols: 80,
                rows: 24,
                cell_width: 8,
                cell_height: 18,
            }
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
            self.finish_input(End::Stop("cancelled")).await;
        }
        self.preedit.clear();
        self.consumed.clear();
        self.motion.cancel_buttons();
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
            if result.is_ok() && self.login.is_none() {
                self.restore = None;
            }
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
        self.finish_input(End::Stop(reason)).await;
        self.updates = None;
        self.look.invalidate();
        self.look.reported = None;
        self.shift_enter = None;
        self.finish_open(Err(reason));
        if let Some(shell) = self.shell.take() {
            shell.close(kernel).await;
        }
    }
    async fn update(&mut self, kernel: &Kernel, snapshot: Snapshot) -> bool {
        if self.cancelled() {
            return false;
        }
        timing::mark("snapshot");
        let clipboard = osc52::sample(&snapshot.update.events);
        let _ = self.sync_visibility().await;
        self.program_copy(clipboard).await;
        self.observe(&snapshot);
        if self.pasting()
            && (!matches!(
                snapshot.stage,
                moke_kernel::rules::Stage::Ready | moke_kernel::rules::Stage::Asking
            ) || self
                .transfer
                .as_ref()
                .is_some_and(|t| t.revision != snapshot.update.encoding_revision))
        {
            self.finish_input(End::Stop("cancelled")).await;
        } else if self.shift_enter.is_some()
            && self
                .shell
                .as_ref()
                .is_some_and(|s| s.encoding_revision != snapshot.update.encoding_revision)
        {
            self.finish_input(End::Blur).await;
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
                self.finish_input(End::Stop("cancelled")).await;
                self.preedit.clear();
                self.consumed.clear();
                self.stage = stage;
                self.status.changed = true;
            }
        }
        let shell = self.shell.as_mut().unwrap();
        shell.question = snapshot.question;
        shell.through = snapshot.through;
        shell.encoding_revision = snapshot.update.encoding_revision;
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
            self.surface.mouse.store(self.mouse, Ordering::Release);
        }
        if self.cancelled() {
            return false;
        }
        if let Some(link) = &self.link {
            self.status.changed |= link.observe_output(snapshot.received_output);
        }
        if session::ready(&snapshot) && self.opening.is_some() && self.phase != "attaching" {
            if let Some(link) = &self.link
                && link.enabled
            {
                link.remember_server(&self.shell.as_ref().unwrap().session)
                    .await;
                self.stage = link.ready_stage();
                self.finish_input(End::Stop("cancelled")).await;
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
                recent::connected(
                    kernel.catalog.clone(),
                    self.shared.clone(),
                    login.host.card.clone(),
                );
            }
            if self.phase == "ready" {
                self.finish_open(Ok(()));
            }
            self.resume_input(kernel, End::Resume).await;
        }
        if self.visible() {
            let now = tokio::time::Instant::now();
            if snapshot.stage.terminal()
                || (!self.surface.waiting() && (now < self.interactive || now >= self.frame_due))
            {
                self.dirty = false;
                self.frame_due = now + self.period;
                if let Err(code) = self.refresh().await {
                    self.error(code);
                }
            } else {
                self.dirty = true;
                if now < self.interactive {
                    self.frame_due = now;
                }
            }
        }
        if snapshot.stage.terminal() {
            if snapshot.failure_key == "RemoteUnsupported"
                && let Some(link) = &self.link
            {
                link.remember_server(&self.shell.as_ref().unwrap().session).await;
            }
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
                return false;
            }
            let crash = matches!(
                snapshot.exit,
                Some(0xc0000005 | 0xc000001d | 0xc0000094 | 0xc00000fd | 0xc0000409)
            );
            if !moke_domain::desktop_session::keep_after_exit(self.typed, crash)
                && self.opening.is_none()
            {
                self.close(kernel).await;
                return true;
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
        false
    }
    async fn action(&mut self, kernel: &Kernel, msg: Message) -> Result<()> {
        if let Some(last) = self.discarded {
            let number = match &msg {
                Message::Key(k, n) if !k.up() => Some(*n),
                Message::Text(_, n) => Some(*n),
                _ => None,
            };
            if let Some(n) = number {
                let interrupt = matches!(&msg, Message::Key(k, _) if k.interrupt());
                if !interrupt && !begins_paste(&msg) && n <= last {
                    return Ok(());
                }
                self.discarded = None;
            }
        }
        // A menu or pointer may also start a new paste. A paste replayed
        // from the retained prefix must never lift a later cutoff.
        let independent = self.discarded.is_some() && !self.pasting();
        let result = self.dispatch_input(kernel, msg).await;
        if independent && self.pasting() {
            self.discarded = None;
        }
        result
    }

    async fn dispatch_input(&mut self, _kernel: &Kernel, msg: Message) -> Result<()> {
        let interrupt = matches!(&msg, Message::Key(k, _) if !k.up() && k.interrupt());
        let paste = begins_paste(&msg);
        if self.waiting_for_paste() {
            if let Message::Key(k, _) = &msg
                && k.up()
            {
                self.consumed.remove(&k.vk);
            }
            if interrupt {
                self.finish_input(End::Boundary).await;
                return Ok(());
            }
            if matches!(
                msg,
                Message::Key(..) | Message::Text(..) | Message::Compose(_) | Message::Pointer(..)
            ) {
                return Ok(());
            }
        }
        // Never capture a clipboard item on behalf of a future connection.
        if paste && !self.can_paste() {
            self.finish_input(End::Missed).await;
            return Ok(());
        }
        if (self.opening.is_some() && self.login.is_none()
            || self.shift_enter.is_some()
            || self.pasting() && !interrupt)
            && matches!(msg, Message::Key(..) | Message::Text(..))
        {
            if self.early.len() >= 256 {
                self.overflowed = true;
                if paste {
                    self.finish_input(End::Missed).await;
                }
                return Err("busy");
            }
            self.early.push(msg);
            return Ok(());
        }
        match msg {
            Message::Command(_, id, op, cancel, args) => {
                let result = if cancel.load(Ordering::Acquire) {
                    if matches!(op, Op::Paste | Op::DropFiles) {
                        self.finish_input(End::Missed).await;
                    }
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
                surface,
                window,
                view,
            } => {
                self.finish_input(End::Boundary).await;
                self.generation = surface.binding;
                self.surface = surface;
                // Wait for this panel's own dimensions before presenting.
                self.size = Size::default();
                self.window = window;
                self.id = view;
                self.sync_visibility().await?;
                self.surface.mouse.store(self.mouse, Ordering::Release);
                self.surface
                    .selected
                    .store(self.end.is_some(), Ordering::Release);
                self.shared
                    .events
                    .notify(self.id, "selection", json!(self.end.is_some()));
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
            Message::Key(k, _) => self.key(k).await?,
            Message::Text(text, _) if !text.is_empty() => {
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
                // An active transfer stays with the surface while a menu
                // has the focus. A paste that has not started cannot follow.
                if self.window == 0 {
                    self.finish_input(End::Boundary).await;
                } else if binding.is_none() || self.shift_enter.is_some() {
                    self.finish_input(End::Blur).await;
                }
                if binding.is_some() {
                    self.discarded = None;
                }
                self.focus = binding.is_some();
                if !self.focus {
                    self.preedit.clear();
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
            | Message::To(..)
            | Message::Detach(_)
            | Message::Current(_)
            | Message::Shutdown
            | Message::Cancel
            | Message::Text(..) => {}
            // It goes on to the next paste in the queue, if that one came before it.
            Message::Refused(whole) => self.refuse_paste(whole),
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
            self.motion.cancel_drag();
        }
        if self.window != 0 && self.surface.selected.swap(active, Ordering::AcqRel) != active {
            self.shared
                .events
                .notify(self.id, "selection", json!(active));
        }
    }
    fn visible(&self) -> bool {
        self.size.visible() && self.attached()
    }
    fn attached(&self) -> bool {
        self.window != 0
            && !self.removed
            && self.expires.is_none()
            && !self.surface.retired.load(Ordering::Acquire)
    }

    async fn leave(&mut self) {
        self.departed.store(true, Ordering::Release);
        self.revoked.store(true, Ordering::Release);
        self.focus = false;
        self.preedit.clear();
        self.consumed.clear();
        if let Some(shell) = &self.shell {
            shell.session.moved_on();
        }
        self.finish_input(End::Boundary).await;
        let _ = self.sync_visibility().await;
        self.paint();
    }

    async fn detach(&mut self) {
        self.window = 0;
        self.dirty = false;
        self.surface.retire();
        self.leave().await;
        self.close_find().await;
        // Detaching the kernel grid also drops its selection. Keep the
        // proof for a held range so a switch back can validate its contents.
        if self.end.is_none()
            && let Some(shell) = &mut self.shell
        {
            shell.detach().await;
        }
        self.motion.cancel_buttons();
        self.hover = Default::default();
    }

    fn grid_binding(&self) -> i64 {
        self.shell
            .as_ref()
            .and_then(Shell::binding)
            .unwrap_or_else(|| self.surface.binding.max(1) as i64)
    }

    async fn refresh(&mut self) -> Result<()> {
        if !self.visible() {
            return Ok(());
        }
        if self.login.is_some() && self.previous.is_some() && self.stage != "asking" {
            self.paint();
            return Ok(());
        }
        let binding = self.grid_binding();
        let Some(shell) = &mut self.shell else {
            return Ok(());
        };
        #[cfg(test)]
        self.surface.captures.fetch_add(1, Ordering::Relaxed);
        timing::mark("frame.begin");
        let covered = self
            .size
            .px(44)
            .div_ceil(self.size.grid().cell_height.into());
        let (frame, update) = shell
            .capture(binding, self.find.request(covered as i32), self.cropped > 0)
            .await?;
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
            && pointer::geometry(&shell.session, binding, held)
                .await
                .is_err()
        {
            self.select(false);
        }
        if let Some(update) = update {
            if changed || update.align_top {
                self.cropped = 0;
            }
            self.find.stage(update);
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
            self.surface.clear(
                &self.shared,
                self.id,
                self.generation,
                self.size,
                self.colors.table[257],
            );
            return;
        }
        if !self.visible() {
            return;
        }
        let frame = self.frame.as_ref().unwrap().clone();
        let cursor = ((frame.cursor.row - frame.first) as u32) << 16 | u32::from(frame.cursor.col);
        if self.surface.cursor.swap(cursor, Ordering::AcqRel) != cursor {
            self.shared.events.wake.signal()
        }
        self.surface.submit(
            &self.shared,
            Scene {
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
            },
        );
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
            self.finish_input(End::Boundary).await;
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
        if let (Some(shell), Some(_)) = (&self.shell, &self.frame) {
            shell.scroll(lines.saturating_mul(120), 0).await?;
            self.cropped = 0;
            self.refresh().await?;
        }
        Ok(())
    }
    async fn gesture(
        &mut self,
        at: Option<(i32, i32, moke_kernel::selection::Pointer)>,
    ) -> Result<()> {
        use moke_kernel::selection::{Granularity::Character, Pointer::Start};
        let shell = self.shell.as_ref().ok_or("closed")?;
        let frame = self.frame.as_ref().ok_or("changed")?;
        self.serial += 1;
        let grid = shell.grid(frame, self.crop_pixels(frame));
        let range = match grid.gesture(&shell.session, self.serial, at).await {
            Ok(r) => r,
            Err(e) => {
                if matches!(at, None | Some((_, _, Start(_)))) {
                    self.select(false);
                    self.paint();
                }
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
            if self.surface.selected.swap(false, Ordering::AcqRel) {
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
