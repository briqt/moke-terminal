// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Single-window host. Kernel turns and process inspection run off the UI thread.
//! A binding is fresh even when switching back to the same connection.
mod pane;
use super::{Foreground, Launch};
use crate::{
    control::Desktop,
    protocol::*,
    remote::{Catalog, InputText, KeyInput, Prompt},
};
use moke_kernel::{
    rules::{InputResult, Stage},
    session::{Input, Paste, Snapshot},
    store::{Block, StoreBytes, StoreCall, StoreReply},
};
use moke_vt::{
    Frame, Size,
    engine::{VtFrameStamp, VtInput},
};
use pane::Pane;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

type Result<T> = std::result::Result<T, &'static str>;
type Flag = Arc<AtomicBool>;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Focus {
    pub view: u64,
    pub binding: u64,
    pub attempt: u64,
    pub question: u64,
}

pub struct Image {
    pub view: u64,
    pub binding: u64,
    pub attempt: u64,
    pub serial: u64,
    pub frame: Frame,
}

struct Shared<W> {
    events: Events<W>,
    image: Mutex<Option<Image>>,
    presented: Mutex<Option<(u64, u64)>>,
}

struct Command {
    id: u64,
    op: Op,
    view: u64,
    args: Value,
    prompt: Option<Prompt>,
    key: Option<Box<KeyInput>>,
    cancel: Flag,
}
enum Work {
    Command(Command),
    Surface(Focus, Size),
    Key(Focus, VtInput),
    Text(Focus, InputText, bool),
    Update(u64, u64, Option<Box<Snapshot>>, oneshot::Sender<()>),
    Check,
}

pub struct Host<W> {
    tx: mpsc::Sender<Work>,
    shared: Arc<Shared<W>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl<W: Wake + Send + Sync + 'static> Host<W> {
    pub fn new(wake: W, locale: String, isolated_home: Option<PathBuf>) -> std::io::Result<Self> {
        Self::with_store(wake, locale, isolated_home, || Some(temporary_store()))
    }

    pub fn with_store(
        wake: W,
        locale: String,
        isolated_home: Option<PathBuf>,
        open: impl Fn() -> Option<crate::control::Store> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            events: Events::new(wake),
            image: Mutex::default(),
            presented: Mutex::default(),
        });
        let (tx, mut rx) = mpsc::channel(256);
        let worker = thread::Builder::new().name("moke-desktop".into()).spawn({
            let shared = shared.clone();
            let tx = tx.clone();
            move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let desktop = Desktop::new(
                        |kernel| Catalog::open_with_profile(kernel, isolated_home.clone()),
                        open,
                    );
                    let mut config = desktop.catalog.config_changes();
                    let mut window = Window {
                        desktop: &desktop,
                        shared: &shared,
                        tx,
                        locale,
                        isolated_home,
                        high: 0,
                        attempt: 0,
                        failed: HashMap::new(),
                        active: Focus::default(),
                        size: Size {
                            cols: 120,
                            rows: 30,
                            cell_width: 8,
                            cell_height: 18,
                        },
                        panes: HashMap::new(),
                        pending: None,
                        paste: None,
                        token: 0,
                    };
                    desktop.handle().block_on(async {
                        if desktop.port.tmux_start().await.is_err() {
                            return;
                        }
                        while !shared.events.closing.load(Ordering::Acquire) {
                            let work = tokio::select! {
                                work=rx.recv()=>match work {Some(work)=>work,None=>break},
                                changed=config.changed()=>{
                                    if changed.is_err(){break}
                                    let generation=*config.borrow_and_update();
                                    shared.events.notify(0,"configChanged",json!(generation));
                                    continue
                                }
                            };
                            window.handle(work).await;
                            window.refresh().await;
                        }
                        window.close().await;
                    });
                }));
                shared.events.stop(result.is_err());
            }
        })?;
        Ok(Self {
            tx,
            shared,
            worker: Some(worker),
        })
    }
    fn post(&self, work: Work) -> i32 {
        if self.shared.events.closing.load(Ordering::Acquire) {
            return CLOSED;
        }
        match self.tx.try_send(work) {
            Ok(()) => OK,
            Err(mpsc::error::TrySendError::Closed(_)) => CLOSED,
            Err(mpsc::error::TrySendError::Full(_)) => BUSY,
        }
    }
    pub fn command(&self, id: u64, json: &[u8]) -> i32 {
        if json.len() > 1024 * 1024 {
            return INVALID;
        }
        let Some(Request {
            op,
            view,
            args,
            prompt,
            key,
            network_password: None,
        }) = Request::parse(json)
        else {
            return INVALID;
        };
        let permit = match self.tx.try_reserve() {
            Ok(permit) => permit,
            Err(mpsc::error::TrySendError::Closed(_)) => return CLOSED,
            Err(mpsc::error::TrySendError::Full(_)) => return BUSY,
        };
        let cancel = match self.shared.events.accept(id) {
            Ok(v) => v,
            Err(e) => return e,
        };
        permit.send(Work::Command(Command {
            id,
            op,
            view,
            args,
            prompt,
            key,
            cancel,
        }));
        OK
    }
    pub fn cancel(&self, id: u64) -> i32 {
        let status = self.shared.events.cancel(id);
        if status == OK {
            let _ = self.tx.try_send(Work::Check);
        }
        status
    }
    pub fn surface(&self, focus: Focus, size: Size) -> i32 {
        if focus.view != 0
            && (focus.view >= PREVIEW
                || focus.binding == 0
                || focus.binding >= PREVIEW
                || size.cols < 2
                || size.rows < 2
                || size.cell_width == 0
                || size.cell_height == 0
                || usize::from(size.cols) * usize::from(size.rows) > 1_048_576)
        {
            return INVALID;
        }
        self.post(Work::Surface(focus, size))
    }
    pub fn text(&self, focus: Focus, text: &str, paste: bool) -> i32 {
        if text.is_empty() || text.len() > 1024 * 1024 {
            return INVALID;
        }
        self.post(Work::Text(
            focus,
            InputText::new(text.to_owned()),
            paste || text.contains(['\r', '\n']),
        ))
    }
    pub fn key(&self, focus: Focus, key: VtInput) -> i32 {
        self.post(Work::Key(focus, key))
    }
    pub fn poll(&self, buf: &mut [u8], bytes: &mut usize) -> i32 {
        self.shared.events.poll(buf, bytes)
    }
    pub fn take_frame(&self) -> Option<Image> {
        self.shared.image.lock().unwrap().take()
    }
    pub fn presented(&self, binding: u64, serial: u64) {
        let mut ack = self.shared.presented.lock().unwrap();
        if ack.is_none_or(|a| a < (binding, serial)) {
            *ack = Some((binding, serial));
        }
        drop(ack);
        let _ = self.tx.try_send(Work::Check);
    }
    pub fn shutdown(&self) {
        self.shared.events.closing.store(true, Ordering::Release);
        let _ = self.tx.try_send(Work::Check);
    }
    pub fn drained(&self) -> bool {
        self.shared.events.drained()
    }
}

impl<W> Drop for Host<W> {
    fn drop(&mut self) {
        self.shared.events.closing.store(true, Ordering::Release);
        let _ = self.tx.try_send(Work::Check);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Quick connections have no persistent profile. Keep trust checks, revision
/// comparisons and authorization at the same commit point as a disk adapter.
pub fn temporary_store() -> crate::control::Store {
    let mut data: HashMap<Block, (u64, Option<StoreBytes>)> = HashMap::new();
    Box::new(move |call, claim| match call {
        StoreCall::Read { name, .. } => match data.get(&name) {
            Some((v, Some(bytes))) => StoreReply::Present {
                version: *v,
                bytes: bytes.clone(),
            },
            row => StoreReply::Missing {
                version: row.map_or(0, |r| r.0),
            },
        },
        StoreCall::Write {
            name,
            expected,
            bytes,
            waiter,
            ..
        } => {
            if data.get(&name).map_or(0, |r| r.0) != expected {
                return StoreReply::Conflict;
            }
            if waiter.is_some_and(|id| !claim(id)) {
                return StoreReply::Refused;
            }
            let version = expected + 1;
            data.insert(name, (version, bytes));
            StoreReply::Durable { version }
        }
        StoreCall::Seal { .. } => StoreReply::Sealed,
        _ => StoreReply::Refused,
    })
}

struct Window<'a, W> {
    desktop: &'a Desktop,
    shared: &'a Arc<Shared<W>>,
    tx: mpsc::Sender<Work>,
    locale: String,
    isolated_home: Option<PathBuf>,
    high: u64,
    attempt: u64,
    failed: HashMap<u64, Value>,
    active: Focus,
    size: Size,
    panes: HashMap<u64, Pane>,
    pending: Option<VtFrameStamp>,
    paste: Option<(Focus, Paste)>,
    token: u64,
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    async fn handle(&mut self, work: Work) {
        let events = &self.shared.events;
        match work {
            Work::Check => {}
            Work::Surface(focus, size) => {
                if focus.view != self.active.view || focus.binding != self.active.binding {
                    if focus.view != 0 && focus.binding <= self.active.binding {
                        return;
                    }
                    if let Some(p) = self.panes.get_mut(&self.active.view) {
                        p.show(false, self.active.binding, self.size).await;
                    }
                    self.paste = None;
                    self.pending = None;
                    self.shared.image.lock().unwrap().take();
                }
                self.active = focus;
                // Detaching hides the surface. The next shell still needs the
                // last measured grid, even if it opens before another layout.
                if focus.view == 0 {
                    return;
                }
                self.size = size;
                if let Some(p) = self.panes.get_mut(&focus.view) {
                    p.show(true, focus.binding, size).await;
                }
            }
            Work::Command(c) => {
                let (id, op, view) = (c.id, c.op, c.view);
                let reference = c.args.get("host").cloned().unwrap_or_default();
                let result = if c.cancel.load(Ordering::Acquire) {
                    Err("cancelled")
                } else {
                    self.execute(c).await
                };
                if matches!(op, Op::Open | Op::Restart) {
                    if let Err(code) = result {
                        if op == Op::Open
                            && !self.panes.contains_key(&view)
                            && code != "already_open"
                        {
                            if code == "cancelled" {
                                events.notify(view, "exit", Value::Null);
                            } else {
                                self.failed.insert(view, reference);
                            }
                        }
                        events.complete_open(view, id, Err(code));
                    }
                } else {
                    events.complete(id, result);
                }
            }
            Work::Update(view, attempt, snap, ack) => {
                if let Some(p) = self.panes.get_mut(&view).filter(|p| p.attempt == attempt) {
                    p.update(events, snap.as_deref());
                }
                let _ = ack.send(());
            }
            Work::Key(f, key) => {
                if let Err(code) = self.input(f, Some(key), None, false).await {
                    events.notify(f.view, "error", json!(code));
                }
            }
            Work::Text(f, text, paste) => {
                if let Err(code) = self.input(f, None, Some(text), paste).await {
                    events.notify(f.view, "error", json!(code));
                }
            }
        }
    }

    async fn execute(&mut self, c: Command) -> Result<Option<Value>> {
        let view = c.view;
        match c.op {
            Op::Open | Op::Restart => {
                let old = if c.op == Op::Open {
                    if view <= self.high || view >= 1 << 62 {
                        return Err("already_open");
                    }
                    self.high = view;
                    if c.args.get("shell").is_some() || c.args.get("duplicate").is_some() {
                        return Err("unsupported");
                    }
                    None
                } else if let Some(p) = self.panes.get(&view) {
                    if !p.stage.terminal() || p.opening.is_some() {
                        return Err("busy");
                    }
                    Some(p)
                } else if self.failed.contains_key(&view) {
                    None
                } else {
                    return Err("missing");
                };
                self.attempt += 1;
                let reference = if c.op == Op::Open {
                    c.args.get("host")
                } else {
                    old.and_then(|p| p.remote.as_ref().map(|(l, _)| &l.host.card))
                        .or_else(|| self.failed.get(&view).filter(|r| !r.is_null()))
                };
                let mut pane = Pane::open(self, &c, reference, old).await?;
                self.failed.remove(&view);
                if self.active.view == view {
                    self.pending = None;
                    self.paste = None;
                    self.shared.image.lock().unwrap().take();
                    pane.show(true, self.active.binding, self.size).await;
                }
                pane.publish(&self.shared.events);
                if let Some(previous) = self.panes.insert(view, pane) {
                    let _ = previous.close(self.desktop).await;
                }
                Ok(None)
            }
            Op::Hosts | Op::SaveHost | Op::DeleteHost | Op::Keys | Op::DeleteKey => {
                if c.op == Op::SaveHost && c.args["tmux"] == true {
                    return Err("unsupported");
                }
                self.desktop
                    .catalog
                    .command(c.op, &c.args, &c.cancel)
                    .await
                    .map(Some)
            }
            Op::SaveKey => self
                .desktop
                .catalog
                .save_key(*c.key.ok_or("invalid")?, &c.cancel)
                .await
                .map(Some),
            Op::ClearFingerprint => {
                let pane = self
                    .panes
                    .get(&view)
                    .filter(|p| p.stage.terminal() && p.opening.is_none())
                    .ok_or("stale")?;
                let (login, _) = pane.remote.as_ref().ok_or("stale")?;
                login.clear_rejected(&c.args, &c.cancel).await?;
                Ok(None)
            }
            Op::Answer => {
                let login = self
                    .panes
                    .get(&view)
                    .and_then(|p| p.remote.as_ref())
                    .ok_or("stale")?;
                login.0.answer(
                    c.args["attempt"].as_u64().ok_or("invalid")?,
                    c.args["ask"].as_u64().ok_or("invalid")?,
                    c.prompt.ok_or("invalid")?,
                )?;
                Ok(None)
            }
            Op::Foreground => {
                let mut running = 0;
                let mut unknown = 0;
                for p in self
                    .panes
                    .values_mut()
                    .filter(|p| view == 0 || p.view == view)
                {
                    match p.foreground().await {
                        Foreground::Running => running += 1,
                        Foreground::Unknown => unknown += 1,
                        Foreground::Idle => (),
                    }
                }
                if view != 0 && !self.panes.contains_key(&view) && !self.failed.contains_key(&view)
                {
                    return Err("missing");
                }
                Ok(Some(
                    json!({"running":running,"unknown":unknown,"state":if running>0 {"running"}else if unknown>0{"unknown"}else{"idle"}}),
                ))
            }
            Op::Close => {
                self.remove(view, "closed").await?;
                Ok(Some(json!({"undo":false})))
            }
            Op::PasteDecision => {
                if c.args["token"] != self.token
                    || self.paste.as_ref().is_none_or(|(f, _)| f.view != view)
                {
                    return Err("stale");
                }
                let (focus, paste) = self.paste.take().ok_or("stale")?;
                if c.args["accept"] == true {
                    self.send_paste(focus, paste).await?;
                }
                Ok(None)
            }
            _ => Err("unsupported"),
        }
    }

    fn target(&self, f: Focus) -> Result<&Pane> {
        let p = self.panes.get(&f.view).ok_or("stale")?;
        if (self.active.view, self.active.binding) != (f.view, f.binding)
            || f.attempt != p.attempt
            || f.question != p.question
            || !p.context.visible
            || !matches!(p.stage, Stage::Ready | Stage::Asking)
        {
            return Err("stale");
        }
        if p.remote.is_some()
            && self
                .shared
                .events
                .destination(f.view)
                .is_none_or(|d| !d.allowed || d.attempt != f.attempt || d.question != f.question)
        {
            return Err("stale");
        }
        Ok(p)
    }

    async fn input(
        &mut self,
        f: Focus,
        key: Option<VtInput>,
        text: Option<InputText>,
        paste: bool,
    ) -> Result<()> {
        let p = self.target(f)?;
        if self.paste.is_some() {
            return Err("busy");
        }
        if paste && f.question == 0 {
            let revision = p
                .session
                .turn(|d| d.encoding_revision())
                .await
                .map_err(|_| "closed")?;
            let mut text = text.ok_or("invalid")?;
            let data = p
                .session
                .prepare_paste(std::mem::take(&mut *text), revision, p.context)
                .await
                .map_err(|_| "stale")?;
            if let Some(preview) = data.preview() {
                self.token += 1;
                self.paste = Some((f, data));
                self.shared.events.notify(
                    f.view,
                    "pasteConfirm",
                    json!({"token":self.token,"lines":preview.lines,"first":preview.first}),
                );
                return Ok(());
            }
            return self.send_paste(f, data).await;
        }
        p.write(f.question, key, text).await
    }

    async fn send_paste(&self, f: Focus, paste: Paste) -> Result<()> {
        let session = &self.target(f)?.session;
        let cancel = Flag::default();
        let opened = Flag::default();
        let result = paste
            .send(cancel.clone(), Flag::default(), opened.clone())
            .await;
        if result == InputResult::Accepted {
            Ok(())
        } else {
            session.end_paste(cancel, opened).await;
            Err("cancelled")
        }
    }

    async fn refresh(&mut self) {
        let cancelled = self.panes.values().find(|p| p.cancelled()).map(|p| p.view);
        if let Some(view) = cancelled {
            let _ = self.remove(view, "cancelled").await;
        }
        let active = self.active;
        let Some(p) = self.panes.get_mut(&active.view) else {
            return;
        };
        let ack = self.shared.presented.lock().unwrap().take();
        if let Some(stamp) = self.pending.as_ref()
            && ack == Some((active.binding, stamp.frame_id as u64))
        {
            let stamp = self.pending.take().unwrap();
            let _ = p.session.turn(move |d| d.confirm(stamp)).await;
        }
        if !p.dirty || self.pending.is_some() || !p.context.visible {
            return;
        }
        p.dirty = false;
        match p.capture(active.binding).await {
            Ok((frame, stamp)) => {
                let image = Image {
                    view: p.view,
                    binding: active.binding,
                    attempt: p.attempt,
                    serial: stamp.frame_id as u64,
                    frame,
                };
                self.pending = Some(stamp);
                *self.shared.image.lock().unwrap() = Some(image);
                self.shared.events.wake.signal();
            }
            Err(code) => self.shared.events.notify(p.view, "error", json!(code)),
        }
    }
    async fn remove(&mut self, view: u64, why: &str) -> Result<()> {
        if self.failed.remove(&view).is_some() {
            self.shared.events.forget(view);
            self.shared.events.notify(view, "exit", Value::Null);
            return Ok(());
        }
        let pane = self.panes.remove(&view).ok_or("missing")?;
        let events = &self.shared.events;
        if self.active.view == view {
            self.paste = None;
            self.pending = None;
            self.shared.image.lock().unwrap().take();
        }
        events.forget(view);
        events.notify(view, "exit", Value::Null);
        if let Some((id, _)) = pane.opening.as_ref() {
            events.finish(*id, Err(why));
        }
        pane.close(self.desktop).await
    }

    async fn close(&mut self) {
        for pane in self.panes.values() {
            pane.session.stop();
        }
        for (_, p) in self.panes.drain() {
            let view = p.view;
            if p.close(self.desktop).await.is_err() {
                self.shared.events.notify(view, "error", json!("close"));
            }
        }
        self.desktop.sessions.finish().await;
        self.desktop.catalog.finish().await;
    }
}

#[cfg(test)]
mod tests;
