// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Single-window host. Kernel turns and process inspection run off the UI thread.
//! A binding is fresh even when switching back to the same connection.
mod choices;
mod find;
mod mouse;
mod pane;
mod profile;
mod rows;
use super::{Foreground, Launch};
pub use crate::pointer::{Pointer, PointerAction};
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
use mouse::Drawn;
pub use mouse::Highlight;
use pane::Pane;
pub use profile::Profile;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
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
    pub high_contrast: bool,
    /// Height removed from the first row in backing pixels.
    pub crop: u16,
    pub selection: Option<(u64, u64)>,
    pub highlights: Vec<Highlight>,
    /// Match highlights must be ignored after an edit or close.
    pub find_query: Option<u64>,
}

struct Shared<W> {
    events: Events<W>,
    image: Mutex<Option<Image>>,
    presented: Mutex<Option<(u64, u64)>>,
    sending: Mutex<Vec<(Focus, Weak<AtomicBool>)>>,
}

impl<W> Shared<W> {
    // Register on admission, before the worker can block preparing or
    // sending an older paste. Only queued and live work owns each flag.
    fn paste(&self, focus: Focus) -> Flag {
        let flag = Flag::default();
        let mut sending = self.sending.lock().unwrap();
        sending.retain(|(_, f)| f.strong_count() > 0);
        sending.push((focus, Arc::downgrade(&flag)));
        flag
    }

    fn interrupt(&self, matches: impl Fn(Focus) -> bool) {
        self.sending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(owner, weak)| {
                let Some(flag) = weak.upgrade() else {
                    return false;
                };
                if matches(*owner) {
                    flag.store(true, Ordering::Release);
                    return false;
                }
                true
            });
    }
}

struct Command {
    id: u64,
    op: Op,
    view: u64,
    args: Value,
    prompt: Option<Prompt>,
    password: Option<InputText>,
    key: Option<Box<KeyInput>>,
    cancel: Flag,
}
enum Work {
    Command(Command),
    Appearance(bool, bool),
    Directory(u64, u64, Option<String>),
    Surface(Focus, Size),
    Pointer(Focus, u64, Pointer),
    DragTick,
    FindPage,
    Presented(u64, u64),
    Key(Focus, VtInput),
    Text(Focus, InputText, Option<Flag>),
    Update(u64, u64, Option<Box<Snapshot>>, oneshot::Sender<()>),
    Chosen(u64, Result<crate::remote::sessions::Answer>),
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
        Self::with_profile(wake, locale, isolated_home, None, open)
    }

    pub fn with_profile(
        wake: W,
        locale: String,
        isolated_home: Option<PathBuf>,
        profile: Option<Profile>,
        open: impl Fn() -> Option<crate::control::Store> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            events: Events::new(wake),
            image: Mutex::default(),
            presented: Mutex::default(),
            sending: Mutex::default(),
        });
        let (tx, mut rx) = mpsc::channel(256);
        let worker = thread::Builder::new().name("moke-desktop".into()).spawn({
            let shared = shared.clone();
            let tx = tx.clone();
            move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let options = profile::Options::open(profile);
                    let desktop = Desktop::new(
                        |kernel| Catalog::open_with_profile(kernel, isolated_home.clone()),
                        open,
                    );
                    let mut config = desktop.catalog.config_changes();
                    let mut remote = desktop.sessions.changes();
                    let mut directory = desktop.catalog.directory();
                    let mut window = Window {
                        desktop: &desktop,
                        dark: true,
                        system_high: false,
                        marks: Default::default(),
                        home: isolated_home.clone().or_else(|| std::env::var_os("HOME").map(PathBuf::from))
                            .and_then(|p| p.canonicalize().ok()).and_then(|p|p.into_os_string().into_string().ok()).unwrap_or_default(),
                        options,
                        shared: &shared,
                        tx,
                        locale,
                        isolated_home,
                        high: 0,
                        attempt: 0,
                        failed: HashMap::new(),
                        choices: HashMap::new(),
                        active: Focus::default(),
                        size: Size {
                            cols: 120,
                            rows: 30,
                            cell_width: 8,
                            cell_height: 18,
                        },
                        panes: HashMap::new(),
                        issued: 0,
                        pending: None,
                        paste: None,
                        token: 0,
                    };
                    desktop.handle().block_on(async {
                        if desktop.port.tmux_start().await.is_err() {
                            return;
                        }
                        while !shared.events.closing.load(Ordering::Acquire) {
                            let wake=window.panes.values().filter_map(|p|p.wait.as_ref().map(|w|w.wake())).min();
                            let work = tokio::select! {
                                Ok(())=remote.changed()=>Work::Check,
                                Ok(())=directory.changed()=>{
                                    let new=directory.borrow_and_update().clone();
                                    desktop.sessions.directory_changed(&new).await;
                                    Work::Check
                                },
                                _=async {match wake{Some(at)=>tokio::time::sleep_until(at).await,None=>std::future::pending().await}}=>Work::Check,
                                work=window.next_work(&mut rx)=>match work {Some(work)=>work,None=>break},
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
            password,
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
            password,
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
    /// Report the effective window appearance and the accessibility signal
    /// before the first open and whenever either changes.
    pub fn appearance(&self, dark: bool, system_high: bool) -> i32 {
        self.post(Work::Appearance(dark, system_high))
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
        self.shared
            .interrupt(|owner| (owner.view, owner.binding) != (focus.view, focus.binding));
        self.post(Work::Surface(focus, size))
    }
    pub fn text(&self, focus: Focus, text: &str, paste: bool) -> i32 {
        if text.is_empty() || text.len() > 1024 * 1024 {
            return INVALID;
        }
        self.post(Work::Text(
            focus,
            InputText::new(text.to_owned()),
            (paste || text.contains(['\r', '\n'])).then(|| self.shared.paste(focus)),
        ))
    }
    pub fn key(&self, focus: Focus, key: VtInput) -> i32 {
        if let VtInput::Character {
            scalar: 67 | 99,
            modifiers,
            ..
        } = key
            && modifiers & 4 != 0
        {
            self.shared.interrupt(|owner| owner == focus);
        }
        self.post(Work::Key(focus, key))
    }
    /// The serial belongs to an image already reported as presented.
    pub fn pointer(&self, focus: Focus, serial: u64, event: Pointer) -> i32 {
        if serial == 0
            || event.button > 3
            || event.action == PointerAction::Down && event.button == 0
        {
            return INVALID;
        }
        self.post(Work::Pointer(focus, serial, event))
    }
    pub fn poll(&self, buf: &mut [u8], bytes: &mut usize) -> i32 {
        self.shared.events.poll(buf, bytes)
    }
    pub fn take_frame(&self) -> Option<Image> {
        self.shared.image.lock().unwrap().take()
    }
    pub fn presented(&self, binding: u64, serial: u64) {
        // A draw can complete after a button-up for the previous frame was
        // queued. Confirm in order so that the older event still resolves.
        if !matches!(
            self.tx.try_send(Work::Presented(binding, serial)),
            Err(mpsc::error::TrySendError::Full(_))
        ) {
            return;
        }
        // Even a full input queue must eventually release the only candidate.
        let mut ack = self.shared.presented.lock().unwrap();
        if ack.is_none_or(|a| a < (binding, serial)) {
            *ack = Some((binding, serial));
        }
        drop(ack);
        let _ = self.tx.try_send(Work::Check);
    }
    pub fn shutdown(&self) {
        self.shared.events.closing.store(true, Ordering::Release);
        self.shared.interrupt(|_| true);
        let _ = self.tx.try_send(Work::Check);
    }
    pub fn drained(&self) -> bool {
        self.shared.events.drained()
    }
}

impl<W> Drop for Host<W> {
    fn drop(&mut self) {
        self.shared.events.closing.store(true, Ordering::Release);
        self.shared.interrupt(|_| true);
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
    options: profile::Options,
    marks: moke_domain::SessionRowMarks,
    home: String,
    dark: bool,
    system_high: bool,
    shared: &'a Arc<Shared<W>>,
    tx: mpsc::Sender<Work>,
    locale: String,
    isolated_home: Option<PathBuf>,
    high: u64,
    attempt: u64,
    failed: HashMap<u64, Value>,
    choices: HashMap<u64, choices::Choice>,
    active: Focus,
    size: Size,
    panes: HashMap<u64, Pane>,
    issued: u64,
    pending: Option<Drawn>,
    paste: Option<(Focus, Paste, Flag)>,
    token: u64,
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    async fn handle(&mut self, work: Work) {
        let events = &self.shared.events;
        match work {
            Work::Check => {}
            Work::Appearance(dark, system_high) => {
                let old = self.colors();
                self.dark = dark;
                self.system_high = system_high;
                self.recolor(old).await;
            }
            Work::Chosen(id, outcome) => self.chosen(id, outcome).await,
            Work::Presented(binding, serial) => {
                let mut ack = self.shared.presented.lock().unwrap();
                if ack.is_none_or(|a| a < (binding, serial)) {
                    *ack = Some((binding, serial));
                }
            }
            Work::Surface(focus, size) => {
                if focus.view != self.active.view || focus.binding != self.active.binding {
                    if focus.view != 0 && focus.binding <= self.active.binding {
                        return;
                    }
                    if let Some(p) = self.panes.get_mut(&self.active.view) {
                        p.close_find(self.active.binding, events).await;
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
                if self.size != size {
                    self.pending = None;
                    self.shared.image.lock().unwrap().take();
                }
                self.size = size;
                if let Some(p) = self.panes.get_mut(&focus.view) {
                    p.show(true, focus.binding, size).await;
                }
            }
            Work::Pointer(f, serial, event) => {
                if let Err(code) = self.point(f, serial, event).await
                    && code != "stale"
                    && code != "changed"
                {
                    events.notify(f.view, "error", json!(code));
                }
            }
            Work::DragTick => self.drag_tick().await,
            Work::FindPage => {
                if let Some(p) = self.panes.get_mut(&self.active.view) {
                    p.find_page(self.active.binding, events).await;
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
                if matches!(
                    op,
                    Op::RemoteSelect | Op::RemoteCreate | Op::RemoteRename | Op::RemoteRefresh
                ) && matches!(result, Ok(None))
                {
                    return;
                }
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
            Work::Directory(view, attempt, path) => {
                if let Some(p) = self.panes.get_mut(&view).filter(|p| p.attempt == attempt) {
                    p.row.directory(path);
                }
            }
            Work::Update(view, attempt, snap, ack) => {
                if let Some(p) = self.panes.get_mut(&view).filter(|p| p.attempt == attempt) {
                    let opened = p.stage != Stage::Ready;
                    p.update(events, snap.as_deref());
                    if opened
                        && p.stage == Stage::Ready
                        && let Some((login, _)) = &p.remote
                    {
                        let card = login.host.card.clone();
                        if card["source"] == "config" {
                            if let Some(id) = card["id"].as_str()
                                && let Some(prefs) = &self.options.prefs
                            {
                                let _ = prefs.touch_config(id);
                            }
                        } else {
                            let catalog = self.desktop.catalog.clone();
                            tokio::spawn(async move {
                                let _ = catalog.touch(&card).await;
                            });
                        }
                    }
                    if let Some(s) = snap.as_ref() {
                        p.inspect_directory(&self.tx, s);
                    }
                }
                let _ = ack.send(());
            }
            Work::Key(f, key) => {
                if let Err(code) = self.input(f, Some(key), None, None).await {
                    events.notify(f.view, "error", json!(code));
                }
            }
            Work::Text(f, text, paste) => {
                if let Err(code) = self.input(f, None, Some(text), paste).await
                    && code != "cancelled"
                {
                    events.notify(f.view, "error", json!(code));
                }
            }
        }
    }

    async fn install(&mut self, mut pane: Pane) {
        let view = pane.view;
        self.failed.remove(&view);
        if self.active.view == view {
            if let Some(previous) = self.panes.get_mut(&view) {
                previous
                    .close_find(self.active.binding, &self.shared.events)
                    .await;
            }
            self.pending = None;
            self.paste = None;
            self.shared.image.lock().unwrap().take();
            pane.show(true, self.active.binding, self.size).await;
        }
        if let Some(previous) = self.panes.get(&view) {
            pane.row.custom.clone_from(&previous.row.custom);
        }
        pane.row.dirty = true;
        if let Some(previous) = self.panes.insert(view, pane) {
            let _ = previous.close(self.desktop).await;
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
                    if c.args.get("duplicate").is_some() {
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
                if c.op == Op::Open
                    && let Some(reference) = reference
                    && let Some(existing) = self.panes.values().find(|p| {
                        p.link().is_some_and(|l| {
                            l.pending()
                                && !l.changed()
                                && reference["id"] == l.host.card["id"]
                                && reference["revision"] == l.host.card["revision"]
                        })
                    })
                {
                    self.shared
                        .events
                        .complete(c.id, Ok(Some(json!({"view":existing.view}))));
                    self.shared.events.notify(view, "exit", Value::Null);
                    return Ok(None);
                }
                let pane = Pane::open(self, &c, reference, old, None).await?;
                self.install(pane).await;
                Ok(None)
            }
            Op::Rename => {
                let p = self.panes.get_mut(&view).ok_or("missing")?;
                if c.args.get("attempt").is_some_and(|a| *a != p.attempt) {
                    return Err("stale");
                }
                p.row.rename(&c.args)?;
                self.labels();
                Ok(None)
            }
            Op::Settings | Op::Set => {
                let old = self.colors();
                let data = self.options.command(&c, self.isolated_home.is_some())?;
                self.recolor(old).await;
                Ok(Some(data))
            }
            Op::Shells | Op::Crashes | Op::CrashNotice | Op::DeleteCrash => self
                .options
                .command(&c, self.isolated_home.is_some())
                .map(Some),
            Op::SaveHost if c.password.is_some() => self
                .desktop
                .catalog
                .save_with(&c.args, c.password, &c.cancel)
                .await
                .map(Some),
            Op::Hosts => {
                let mut list = self.desktop.catalog.list().await?;
                if self
                    .options
                    .prefs
                    .as_ref()
                    .is_none_or(|p| p.host_menu(&mut list).is_err())
                {
                    crate::preferences::Settings::default().host_menu(&mut list);
                }
                Ok(Some(list))
            }
            Op::SaveHost | Op::DeleteHost | Op::Keys | Op::DeleteKey => self
                .desktop
                .catalog
                .command(c.op, &c.args, &c.cancel)
                .await
                .map(Some),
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
            Op::RemoteRefresh
            | Op::RemoteSelect
            | Op::RemoteCreate
            | Op::RemoteRename
            | Op::RemoteShell => self.choose(c).await,
            Op::RemoteCloseCheck => {
                let p = self
                    .panes
                    .get_mut(&view)
                    .filter(|p| c.args["attempt"] == p.attempt)
                    .ok_or("stale")?;
                let proof = p.link().ok_or("stale")?.close_proof(
                    !p.stage.terminal(),
                    c.args["confirmClose"].as_bool().unwrap_or(true),
                )?;
                let data = proof.report();
                p.proof = Some(proof);
                Ok(Some(data))
            }
            Op::Answer => {
                if let Some(login) =
                    self.management(view, c.args["attempt"].as_u64().ok_or("invalid")?)
                {
                    login.answer(
                        login.attempt,
                        c.args["ask"].as_u64().ok_or("invalid")?,
                        c.prompt.ok_or("invalid")?,
                    )?;
                    return Ok(None);
                }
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
            Op::Find | Op::FindStep | Op::FindClose => {
                if view != self.active.view {
                    return Err("stale");
                }
                if c.op == Op::Find {
                    self.target(Focus {
                        view,
                        binding: self.active.binding,
                        attempt: c.args["attempt"].as_u64().ok_or("invalid")?,
                        question: 0,
                    })?;
                }
                let p = self.panes.get_mut(&view).ok_or("stale")?;
                p.find_command(self.active.binding, &self.shared.events, &c)
                    .await?;
                Ok(None)
            }
            Op::SelectAll | Op::Copy | Op::CopyDone => self.copy_command(&c).await,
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
                if let Some(p) = self.panes.get_mut(&view)
                    && let Some(l) = p.link().filter(|l| l.enabled && !l.pending()).cloned()
                {
                    let token = c.args["closeToken"].as_str().ok_or("stale")?;
                    if c.args["attempt"] != p.attempt
                        || !p.proof.take().is_some_and(|proof| proof.accepts(token, &l))
                    {
                        return Err("stale");
                    }
                }
                self.remove(view, "closed").await?;
                Ok(Some(json!({"undo":false})))
            }
            Op::PasteDecision => {
                if c.args["token"] != self.token
                    || self.paste.as_ref().is_none_or(|(f, _, _)| f.view != view)
                {
                    return Err("stale");
                }
                let (focus, paste, cancel) = self.paste.take().ok_or("stale")?;
                if c.args["accept"] == true {
                    self.send_paste(focus, paste, cancel).await?;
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
            || p.stage == Stage::Ready
                && p.link().is_some_and(|l| {
                    l.ready_stage() != "ready" || l.pane_sample() != p.context.sample
                })
            || !p.context.visible
            || !matches!(p.stage, Stage::Ready | Stage::Asking)
        {
            return Err("stale");
        }
        if p.remote.is_some()
            && self.shared.events.destination(f.view).is_none_or(|d| {
                !d.allowed
                    || d.attempt != f.attempt
                    || d.question != f.question
                    || d.sample != p.context.sample
            })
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
        paste: Option<Flag>,
    ) -> Result<()> {
        if self
            .paste
            .as_ref()
            .is_some_and(|(_, _, cancel)| cancel.load(Ordering::Acquire))
        {
            self.paste = None;
        }
        if paste
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Acquire))
        {
            return Err("cancelled");
        }
        let p = self.target(f)?;
        if self.paste.is_some() {
            return Err("busy");
        }
        if let Some(cancel) = paste
            && f.question == 0
        {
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
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled");
            }
            if let Some(preview) = data.preview() {
                self.token += 1;
                self.paste = Some((f, data, cancel));
                self.shared.events.notify(
                    f.view,
                    "pasteConfirm",
                    json!({"token":self.token,"lines":preview.lines,"first":preview.first}),
                );
                return Ok(());
            }
            return self.send_paste(f, data, cancel).await;
        }
        p.write(f.question, key, text).await?;
        self.deselect(f).await;
        Ok(())
    }

    async fn send_paste(&mut self, f: Focus, paste: Paste, cancel: Flag) -> Result<()> {
        let session = self.target(f)?.session.clone();
        let opened = Flag::default();
        let result =
            crate::transfer::send(paste, cancel.clone(), Flag::default(), opened.clone()).await;
        let result = crate::transfer::finish(&session, cancel, opened, result).await;
        if result.is_ok() {
            self.deselect(f).await
        }
        result
    }

    async fn refresh(&mut self) {
        while let Some(view) = self.panes.values().find(|p| p.cancelled()).map(|p| p.view) {
            let _ = self.remove(view, "cancelled").await;
        }
        let active = self.active;
        let sample = self.panes.get(&active.view).map(|p| p.context.sample);
        if !self.choices.is_empty()
            || self
                .panes
                .values()
                .any(|p| p.link().is_some_and(|l| l.enabled))
        {
            self.sync_remote().await;
        }
        self.labels();
        let Some(p) = self.panes.get_mut(&active.view) else {
            return;
        };
        if sample != Some(p.context.sample) {
            p.mouse.reset();
            p.dirty = true;
            self.pending = None;
            self.shared.image.lock().unwrap().take();
        }
        p.sync_find(active.binding, &self.shared.events).await;
        let ack = self.shared.presented.lock().unwrap().take();
        if let Some(screen) = self.pending.as_ref()
            && ack == Some((active.binding, screen.serial))
        {
            let screen = self.pending.take().unwrap();
            let stamp = screen.stamp.clone();
            if matches!(p.session.turn(move |d| d.confirm(stamp)).await, Ok(Ok(()))) {
                p.present(screen, &self.shared.events).await;
            } else {
                p.find.unconfirmed(moke_vt::Error::Stale);
                p.find.publish(&self.shared.events, p.view);
                p.mouse.reset();
                p.dirty = true;
            }
        }
        if !p.dirty
            || self.pending.is_some()
            || p.stage == Stage::Ready
                && p.link().is_some_and(|l| {
                    l.ready_stage() != "ready" || l.pane_sample() != p.context.sample
                })
            || !p.context.visible
        {
            return;
        }
        p.dirty = false;
        // Frame ids are local to each terminal. The UI must never acknowledge
        // an image from a retired connection as the first one on a retry.
        self.issued += 1;
        match p.capture(active.binding, self.issued).await {
            Ok((mut image, screen)) => {
                image.high_contrast = self.colors().1;
                self.pending = Some(screen);
                *self.shared.image.lock().unwrap() = Some(image);
                self.shared.events.wake.signal();
            }
            Err(code) => {
                if p.find.publish(&self.shared.events, p.view) {
                    p.find_retry = Some(tokio::time::Instant::now() + Duration::from_millis(16));
                } else {
                    self.shared.events.notify(p.view, "error", json!(code));
                }
            }
        }
    }
    async fn remove(&mut self, view: u64, why: &str) -> Result<()> {
        if self.failed.remove(&view).is_some() {
            self.shared.events.forget(view);
            self.shared.events.notify(view, "exit", Value::Null);
            return Ok(());
        }
        let mut pane = self.panes.remove(&view).ok_or("missing")?;
        let events = &self.shared.events;
        if self.active.view == view {
            pane.close_find(self.active.binding, events).await;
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
        self.cancel_choices(true).await;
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
