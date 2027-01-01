// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Single-window host. Kernel turns and process inspection run off the UI thread.
//! A binding is fresh even when switching back to the same connection. What a disk, a keyring or
//! a server can hold up runs beside the loop of the window, never in it.
mod choices;
mod clipboard;
mod content;
mod defaults;
mod find;
mod links;
mod mouse;
mod network;
mod open;
mod operations;
mod pane;
mod paste;
mod profile;
mod reads;
mod restore;
mod rows;
mod sections;
mod transport;
pub use reads::ClipboardData;
mod uploads;
mod work;
use super::{
    Foreground, Launch,
    storage::{Access, ProfileData},
};
pub use crate::pointer::{Pointer, PointerAction};
use crate::{
    control::Desktop,
    protocol::*,
    remote::{Catalog, InputText, KeyInput, Login, Prompt, sessions::Link},
};
use moke_kernel::{
    rules::{InputResult, Stage},
    session::{Input, Paste, Snapshot},
};
use moke_vt::{
    Frame, Size,
    engine::VtInput,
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
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::Instant,
};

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

/// How long everything together may take to end.
const LIMIT: Duration = Duration::from_secs(5);

struct Shared<W> {
    fence: crate::window::Fence,
    events: Events<W>,
    /// When whatever is left is given up, once the end has begun.
    until: watch::Sender<Option<Instant>>,
    image: Mutex<Option<Image>>,
    presented: Mutex<Option<(u64, u64)>>,
    activity: Mutex<clipboard::Activity>,
    board_version: std::sync::OnceLock<extern "C" fn() -> u64>,
    reads: Mutex<HashMap<u64, oneshot::Sender<Result<ClipboardData>>>>,
    input_epoch: crate::transfer::InputEpoch,
    sending: Mutex<Vec<(Focus, Weak<AtomicBool>)>>,
}

impl<W: Wake> Shared<W> {
    fn new(wake: W) -> Self {
        Self {
            fence: Default::default(),
            events: Events::new(wake),
            image: Mutex::default(),
            presented: Mutex::default(),
            input_epoch: Default::default(),
            sending: Mutex::default(),
            reads: Mutex::default(),
            activity: Mutex::default(),
            board_version: Default::default(),
            until: watch::channel(None).0,
        }
    }
}
impl<W> Shared<W> {
    fn shut(&self) {
        self.until.send_if_modified(|until| {
            let first = until.is_none();
            until.get_or_insert_with(|| Instant::now() + LIMIT);
            first
        });
        self.events.closing.store(true, Ordering::Release);
        self.interrupt(|_| true);
    }
    fn deadline(&self) -> Instant {
        self.until
            .borrow()
            .unwrap_or_else(|| Instant::now() + LIMIT)
    }
    async fn expired(&self) {
        let mut until = self.until.subscribe();
        let _ = until.wait_for(Option::is_some).await;
        tokio::time::sleep_until(self.deadline()).await;
    }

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
    Sampled(u64, u64, crate::session::status::Foreground),
    Surface(Focus, Size),
    Pointer(Focus, u64, Pointer),
    DragTick,
    FindPage,
    Presented(u64, u64),
    Key(Focus, VtInput, u64),
    Text(Focus, InputText, Option<Flag>, u64),
    Drop(Focus, content::Attachment),
    Read(
        Focus,
        Flag,
        oneshot::Receiver<Result<ClipboardData>>,
        Instant,
    ),
    Loaded(Focus, Flag, Result<ClipboardData>),
    Composing(Focus, bool),
    Update(u64, u64, Option<Box<Snapshot>>, oneshot::Sender<()>),
    Chosen(u64, Result<crate::remote::sessions::Answer>),
    /// What a request for a session looked up, by its view and number.
    Found(u64, u64, Result<open::Found>),
    Default(u64, u64, defaults::DefaultTarget, Result<open::Found>),
    /// The settings after a request read or changed them.
    Settings(u64, Value),
    Prepared(Focus, Flag, Result<(Paste, Option<super::images::Pending>)>),
    Pasted(Focus, Flag, Result<()>),
    Check,
}

/// What a command has come to.
enum Reply {
    Now(Option<Value>),
    /// Whoever finishes the work answers it.
    Later,
}

pub struct Host<W> {
    tx: mpsc::Sender<Work>,
    shared: Arc<Shared<W>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl<W: Wake + Send + Sync + 'static> Host<W> {
    pub fn new(wake: W, locale: String, isolated_home: Option<PathBuf>) -> std::io::Result<Self> {
        Self::with_store(wake, locale, isolated_home, || {
            Some(super::storage::temporary())
        })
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
        Self::with_data(wake, locale, isolated_home, profile, move || {
            open().map(ProfileData::Temporary)
        })
    }

    pub fn with_data(
        wake: W,
        locale: String,
        isolated_home: Option<PathBuf>,
        profile: Option<Profile>,
        open: impl Fn() -> Option<ProfileData> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        moke_pty::raise_file_limit();
        let data = Access::new(open);
        let shared = Arc::new(Shared::new(wake));
        let (tx, rx) = mpsc::channel(256);
        let worker = thread::Builder::new().name("moke-desktop".into()).spawn({
            let shared = shared.clone();
            let tx = tx.clone();
            move || {
                let guard = std::panic::AssertUnwindSafe(|| {
                    let options = profile::Options::open(profile);
                    let desktop = Desktop::new(
                        |kernel| Catalog::open_with_profile(kernel, isolated_home.clone()),
                        {
                            let data = data.clone();
                            move || data.store()
                        },
                    );
                    let home = isolated_home
                        .clone()
                        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
                        .and_then(|p| p.canonicalize().ok())
                        .and_then(|p| p.into_os_string().into_string().ok())
                        .unwrap_or_default();
                    (options, desktop, home)
                });
                let outcome =
                    std::panic::catch_unwind(guard).and_then(|(options, desktop, home)| {
                        let runtime = desktop.handle().clone();
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let mut window = Window::new(&desktop, &shared, tx, options, data);
                            window.home = home;
                            desktop.catalog.set_chinese(locale.starts_with("zh"));
                            window.locale = locale;
                            window.isolated_home = isolated_home;
                            runtime.block_on(async {
                                tokio::select! {
                                    () = shared.expired() => {}
                                    () = async {
                                        window.run(rx).await;
                                        window.close().await;
                                    } => {}
                                }
                            });
                        }));
                        // Work that still waits for a disk or a keyring is left behind.
                        desktop.shutdown(shared.deadline());
                        result
                    });
                shared.events.stop(outcome.is_err());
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
            network_password,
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
            password: password.or(network_password),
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
        // Only an admitted switch can release a cancelled paste in order.
        let status = self.post(Work::Surface(focus, size));
        if status == OK {
            self.shared
                .interrupt(|owner| focus.view == 0 || owner.binding < focus.binding);
        }
        status
    }
    pub fn text(&self, focus: Focus, text: &str, paste: bool) -> i32 {
        if text.is_empty() || text.len() > 1024 * 1024 {
            return INVALID;
        }
        self.post(Work::Text(
            focus,
            InputText::new(text.to_owned()),
            (paste || text.contains(['\r', '\n'])).then(|| self.shared.paste(focus)),
            self.shared.input_epoch.stamp(),
        ))
    }
    pub fn key(&self, focus: Focus, key: VtInput) -> i32 {
        let interrupt = paste::interrupts(&key);
        let status = self.post(Work::Key(focus, key, self.shared.input_epoch.stamp()));
        if status == OK && interrupt {
            self.shared.interrupt(|owner| owner == focus);
        }
        status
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
    pub fn session_ending(&self, ending: bool) {
        self.shared.fence.ending(ending);
        if !ending {
            let _ = self.tx.try_send(Work::Check);
        }
    }
    pub fn shutdown(&self) {
        self.shared.shut();
        let _ = self.tx.try_send(Work::Check);
    }
    pub fn drained(&self) -> bool {
        self.shared.events.drained()
    }
}

impl<W> Drop for Host<W> {
    fn drop(&mut self) {
        self.shared.shut();
        let _ = self.tx.try_send(Work::Check);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Window<'a, W> {
    desktop: &'a Desktop,
    options: profile::Options,
    data: Access,
    layout: restore::Layout,
    /// Hosts and keys, and settings and reports, each in the order of the requests.
    directory: work::Line,
    network_jobs: network::Jobs,
    settings: work::Line,
    /// Panes that are gone from the window and still end.
    ending: tokio::task::JoinSet<()>,
    starting: HashMap<u64, open::Starting>,
    marks: moke_domain::SessionRowMarks,
    order: sections::Order,
    home: String,
    /// Whether the window is dark, and whether the system asks for high contrast. Unknown until
    /// the window reports it. No session starts before that, as its program can ask for the
    /// colors at once.
    look: Option<(bool, bool)>,
    /// What is ready to open and waits for the look.
    prepared: Vec<(u64, u64, Result<open::Found>)>,
    shared: &'a Arc<Shared<W>>,
    tx: mpsc::Sender<Work>,
    locale: String,
    isolated_home: Option<PathBuf>,
    hidden: HashMap<u64, Instant>,
    high: u64,
    attempt: u64,
    failed: HashMap<u64, Value>,
    choices: HashMap<u64, choices::Choice>,
    active: Focus,
    size: Size,
    panes: HashMap<u64, Pane>,
    uploads: HashMap<u64, uploads::Slot>,
    issued: u64,
    /// The serial of the picture on its way, and what can be done with it once it is shown.
    pending: Option<(u64, Option<Drawn>)>,
    token: u64,
}

impl<'a, W: Wake + Send + Sync + 'static> Window<'a, W> {
    fn new(
        desktop: &'a Desktop,
        shared: &'a Arc<Shared<W>>,
        tx: mpsc::Sender<Work>,
        options: profile::Options,
        data: Access,
    ) -> Self {
        Self {
            directory: work::Line::new(desktop.handle()),
            network_jobs: network::Jobs::new(desktop.handle()),
            settings: work::Line::new(desktop.handle()),
            ending: Default::default(),
            starting: HashMap::new(),
            desktop,
            look: None,
            prepared: vec![],
            marks: Default::default(),
            order: Default::default(),
            home: String::new(),
            options,
            data,
            layout: Default::default(),
            shared,
            tx,
            locale: String::new(),
            isolated_home: None,
            hidden: HashMap::new(),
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
            uploads: HashMap::new(),
            issued: 0,
            pending: None,
            token: 0,
        }
    }

    async fn run(&mut self, mut rx: mpsc::Receiver<Work>) {
        let home = self.isolated_home.clone();
        tokio::task::spawn_blocking(move || super::images::clean(home));
        let desktop = self.desktop;
        if desktop.port.tmux_start().await.is_err() {
            return;
        }
        let mut cuts = desktop.networks.cuts();
        let mut config = desktop.catalog.config_changes();
        let mut remote = desktop.sessions.changes();
        let mut comparisons = desktop.catalog.comparison_changes();
        let mut directory = desktop.catalog.directory();
        while !self.shared.events.closing.load(Ordering::Acquire) {
            let waits = self.panes.values().filter_map(|p| p.wait.as_ref());
            let wake = waits
                .map(|w| w.wake())
                .chain(self.hidden.values().copied())
                .min();
            let work = tokio::select! {
                Ok(()) = remote.changed() => Work::Check,
                Ok(()) = cuts.changed() => {
                    self.evict_networks().await;
                    Work::Check
                }
                Ok(()) = comparisons.changed() => {
                    for p in self.panes.values_mut().filter(|p| p.remote.is_some() && !self.hidden.contains_key(&p.view)) {
                        p.publish(&self.shared.events);
                    }
                    continue;
                }
                Ok(()) = directory.changed() => {
                    let new = directory.borrow_and_update().clone();
                    desktop.sessions.directory_changed(&new).await;
                    for pane in self.panes.values_mut().filter(|p| p.remote.is_some()) {
                        pane.status.changed = true;
                    }
                    Work::Check
                },
                () = async {
                    match wake {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => Work::Check,
                work = self.next_work(&mut rx) => match work {
                    Some(work) => work,
                    None => break,
                },
                changed = config.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let generation = *config.borrow_and_update();
                    self.shared.events.notify(0, "configChanged", json!(generation));
                    continue;
                }
            };
            let changed = match &work {
                Work::Text(..)
                | Work::Key(..)
                | Work::Presented(..)
                | Work::Pointer(..)
                | Work::DragTick
                | Work::FindPage => false,
                Work::Update(view, attempt, snap, _) => self.panes.get(view).is_some_and(|p| {
                    let chosen = p.attempt == *attempt
                        && !p.cancelled()
                        && snap.as_ref().is_some_and(|s| {
                            p.link()
                                .is_some_and(|l| l.observe_output(s.received_output))
                        });
                    chosen
                        || p.opening.is_some()
                        || snap.as_ref().is_none_or(|s| p.stage != s.stage)
                }),
                _ => true,
            };
            self.handle(work).await;
            self.refresh().await;
            if changed {
                self.remember_window();
            }
        }
        // A save accepted just before shutdown may not have reached its writer yet.
        while let Ok(work) = rx.try_recv() {
            if let Work::Command(c) = work {
                match c.op {
                    Op::SaveHost => self.directory(c, None),
                    op if op.is_preference_write() => self.settings(c),
                    _ => (),
                }
            }
        }
    }

    async fn handle(&mut self, work: Work) {
        let events = &self.shared.events;
        match work {
            Work::Check => {}
            Work::Appearance(dark, system_high) => {
                let old = self.colors();
                self.look = Some((dark, system_high));
                self.recolor(old).await;
                for (view, id, found) in std::mem::take(&mut self.prepared) {
                    self.found(view, id, found).await;
                }
            }
            Work::Chosen(id, outcome) => self.chosen(id, outcome).await,
            Work::Default(view, id, target, found) => {
                self.default_ready(view, id, target, found).await
            }
            Work::Found(view, id, found) => self.found(view, id, found).await,
            Work::Settings(id, data) => {
                let old = self.colors();
                self.options.data = data.clone();
                self.recolor(old).await;
                events.complete(id, Ok(Some(data)));
            }
            Work::Prepared(focus, cancel, paste) => self.prepared(focus, cancel, paste).await,
            Work::Pasted(focus, cancel, sent) => {
                self.finish_input(focus.view, paste::End::Sent(focus, cancel, sent))
                    .await
            }
            Work::Presented(binding, serial) => {
                let mut ack = self.shared.presented.lock().unwrap();
                if ack.is_none_or(|a| a < (binding, serial)) {
                    *ack = Some((binding, serial));
                }
            }
            Work::Surface(focus, size) => {
                if self.hidden.contains_key(&focus.view) {
                    return;
                }
                if focus.view != self.active.view || focus.binding != self.active.binding {
                    if focus.view != 0 && focus.binding <= self.active.binding {
                        return;
                    }
                    self.finish_input(self.active.view, paste::End::Stop).await;
                    if let Some(p) = self.panes.get_mut(&self.active.view) {
                        if focus.view != self.active.view && (focus.view != 0 || p.context.visible)
                        {
                            p.session.moved_on();
                        }
                        p.composing = false;
                        p.close_find(self.active.binding, events).await;
                        p.show(false, self.active.binding, self.size).await;
                    }
                    self.clear_screen();
                }
                self.active = focus;
                // Detaching hides the surface. The next shell still needs the
                // last measured grid, even if it opens before another layout.
                if focus.view == 0 {
                    return;
                }
                if self.size != size {
                    self.clear_screen();
                }
                self.layout.selected = focus.view;
                self.layout.pending = false;
                self.size = size;
                self.activate(focus.view).await;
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
                let control = (op == Op::ControlLogin).then(|| Arc::downgrade(&c.cancel));
                let reference = c.args.get("host").cloned().unwrap_or_default();
                let result = if c.cancel.load(Ordering::Acquire) {
                    Err("cancelled")
                } else {
                    self.execute(c).await
                };
                match result {
                    Ok(Reply::Later) => {
                        if let Some(cancel) = control
                            && let Some(p) = self.panes.get_mut(&view)
                        {
                            p.control_request = Some((id, cancel));
                        }
                    }
                    Ok(Reply::Now(data)) => events.complete(id, Ok(data)),
                    Err(code) if matches!(op, Op::Open | Op::Restart) => {
                        self.refused(view, id, op, reference, code.into()).await;
                    }
                    Err(code) if matches!(op, Op::RemoteCreate | Op::RemoteRename) => {
                        events.reject_management(id, code)
                    }
                    Err(code) => events.complete(id, Err(code)),
                }
            }
            Work::Sampled(view, attempt, found) => {
                if let Some(p) = self.panes.get_mut(&view).filter(|p| p.attempt == attempt) {
                    if found.directory.is_some() {
                        p.last_directory.clone_from(&found.directory);
                    }
                    p.sampled(&self.tx, found);
                }
            }
            Work::Update(view, attempt, snap, ack) => {
                if let Some(p) = self.panes.get_mut(&view).filter(|p| p.attempt == attempt) {
                    let opened = p.stage != Stage::Ready;
                    if snap
                        .as_ref()
                        .is_some_and(|s| s.failure_key == "RemoteUnsupported")
                        && let Some(link) = p.link()
                    {
                        link.remember_server(&p.session).await;
                    }
                    p.update(events, snap.as_deref());
                    if opened
                        && p.stage == Stage::Ready
                        && let Some((login, _)) = &p.remote
                    {
                        let card = login.host.card.clone();
                        let catalog = self.desktop.catalog.clone();
                        let files = self.options.files.clone();
                        let shared = self.shared.clone();
                        tokio::spawn(async move {
                            if card["source"] != "config" {
                                let _ = catalog.touch(&card).await;
                            } else if let Some(id) = card["id"].as_str().map(str::to_owned) {
                                let _ =
                                    tokio::task::spawn_blocking(move || files.touch_config(&id))
                                        .await;
                            }
                            shared.events.notify(0, "recentChanged", Value::Null);
                        });
                    }
                    if let Some(s) = snap.as_ref() {
                        p.program_copy(self.shared, self.active, s).await;
                        let (remote, seen) = (p.remote.is_some(), p.seen());
                        if p.status.observe(s, remote, seen) || opened {
                            p.inspect(&self.tx);
                        }
                    }
                }
                let _ = ack.send(());
            }
            Work::Composing(f, on) => {
                if self.target(f).is_ok()
                    && let Some(p) = self.panes.get_mut(&f.view)
                {
                    p.composing = on;
                    if on {
                        p.session.moved_on();
                    }
                }
            }
            Work::Loaded(f, cancel, result) => {
                self.finish_input(f.view, paste::End::Read(f, cancel, result))
                    .await
            }
            Work::Read(..) | Work::Drop(..) | Work::Key(..) | Work::Text(..) => {
                let _ = self.typed(work).await;
            }
        }
    }

    /// The picture on its way belongs to a pane, a size or a place that is no more.
    fn clear_screen(&mut self) {
        self.pending = None;
        self.shared.image.lock().unwrap().take();
    }

    async fn execute(&mut self, c: Command) -> Result<Reply> {
        let view = c.view;
        if c.op != Op::Undo && self.hidden.contains_key(&view) {
            return Err("closed");
        }
        match c.op {
            Op::TelnetCoding => self.telnet_coding(&c),
            Op::ControlLogin => self.login_control(c),
            Op::TransportEvent => self.transport_event(&c).await,
            Op::NetworkOpen
            | Op::NetworkClose
            | Op::NetworkStatus
            | Op::NetworkList
            | Op::NetworkSave
            | Op::NetworkDelete
            | Op::NetworkLogout
            | Op::NetworkDevices
            | Op::NetworkWatch
            | Op::NetworkLoginUrl
            | Op::NetworkCancel => {
                self.network(c);
                Ok(Reply::Later)
            }
            Op::RestoreWindow => self.restore_window(&c).await,
            Op::Open | Op::Restart => self.begin(c).map(|()| Reply::Later),
            Op::Rename => {
                let p = self.panes.get_mut(&view).ok_or("missing")?;
                if c.args.get("attempt").is_some_and(|a| *a != p.attempt) {
                    return Err("stale");
                }
                p.rename(&c.args)?;
                self.labels();
                Ok(Reply::Now(None))
            }
            Op::Settings
            | Op::Set
            | Op::Shells
            | Op::Crashes
            | Op::CrashNotice
            | Op::DeleteCrash => {
                self.settings(c);
                Ok(Reply::Later)
            }
            Op::Hosts
            | Op::SaveHost
            | Op::DuplicateHost
            | Op::DeleteHost
            | Op::Keys
            | Op::SaveKey
            | Op::DeleteKey
            | Op::ImportPreview
            | Op::Import
            | Op::UseKey => {
                self.directory(c, None);
                Ok(Reply::Later)
            }
            Op::ClearFingerprint => {
                let pane = self
                    .panes
                    .get(&view)
                    .filter(|p| p.opening.is_none())
                    .filter(|_| !self.starting.contains_key(&view))
                    .ok_or("stale")?;
                let (login, _) = pane.remote.as_ref().ok_or("stale")?;
                self.directory(c, Some(login.clone()));
                Ok(Reply::Later)
            }
            Op::RemoteRefresh
            | Op::RemoteSelect
            | Op::RemoteCreate
            | Op::RemoteRename
            | Op::RemoteShell => {
                let data = self.choose(c).await?;
                Ok(data.map_or(Reply::Later, |data| Reply::Now(Some(data))))
            }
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
                Ok(Reply::Now(Some(data)))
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
                    return Ok(Reply::Now(None));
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
                Ok(Reply::Now(None))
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
                Ok(Reply::Now(None))
            }
            Op::DropFiles => self.drop_files(c).await,
            Op::Upload => self.upload_command(&c).await,
            Op::Link | Op::CopyLink => self.link_command(&c).await.map(Reply::Now),
            Op::SelectAll | Op::Copy | Op::CopyDone => self.copy_command(&c).await.map(Reply::Now),
            Op::Foreground => self.foreground(&c).map(|()| Reply::Later),
            Op::Close => self.close_tab(c).await,
            Op::Undo => self.undo_close(view),
            Op::PasteDecision => self.decide_paste(&c).await.map(|()| Reply::Now(None)),
            _ => Err("unsupported"),
        }
    }

    fn target(&self, f: Focus) -> Result<&Pane> {
        let p = self.panes.get(&f.view).ok_or("stale")?;
        if (self.active.view, self.active.binding) != (f.view, f.binding)
            || p.remote
                .as_ref()
                .is_some_and(|(login, _)| login.controlling())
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

    async fn refresh(&mut self) {
        while self.ending.try_join_next().is_some() {}
        self.expire_tabs().await;
        self.give_up().await;
        let active = self.active;
        self.activate(active.view).await;
        let sample = self.panes.get(&active.view).map(|p| p.context.sample);
        if !self.choices.is_empty()
            || self
                .panes
                .values()
                .any(|p| p.link().is_some_and(|l| l.enabled))
        {
            self.sync_remote().await;
        } else {
            self.arrange();
        }
        self.settle().await;
        self.labels();
        if self.panes.get(&active.view).is_some_and(|p| {
            (p.asks() && p.stage != Stage::Ready) || sample != Some(p.context.sample)
        }) {
            self.finish_input(active.view, paste::End::Stop).await;
        }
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
        if let Some((_, screen)) = self
            .pending
            .take_if(|(serial, _)| ack == Some((active.binding, *serial)))
        {
            if let Some(screen) = screen {
                let stamp = screen.proof.stamp.clone();
                if matches!(p.session.turn(move |d| d.confirm(stamp)).await, Ok(Ok(()))) {
                    p.present(screen, &self.shared.events).await;
                } else {
                    p.find.unconfirmed(moke_vt::Error::Stale);
                    p.find.publish(&self.shared.events, p.view);
                    p.mouse.reset();
                    p.dirty = true;
                }
            } else {
                p.mouse.reset();
                if p.find.publish(&self.shared.events, p.view) {
                    p.find_retry = Some(Instant::now() + Duration::from_millis(16));
                }
            }
        }
        if self.shared.covered()
            || !p.dirty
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
                self.pending = Some((self.issued, screen));
                *self.shared.image.lock().unwrap() = Some(image);
                self.shared.events.wake.signal();
            }
            Err(code) => {
                if p.find.publish(&self.shared.events, p.view) {
                    p.find_retry = Some(Instant::now() + Duration::from_millis(16));
                } else {
                    self.shared.events.notify(p.view, "error", json!(code));
                }
            }
        }
    }

    /// Takes a view away. False if there is none. The command is answered when nothing is left.
    async fn remove(&mut self, view: u64, why: &str, command: Option<u64>) -> bool {
        self.layout.kept.remove(&view);
        self.layout.pending = false;
        self.hidden.remove(&view);
        if let Some(slot) = self.uploads.remove(&view) {
            crate::remote::upload::Uploads::finish(&[slot.uploads]).await;
        }
        let starting = self.starting.remove(&view);
        let failed = self.failed.remove(&view).is_some();
        self.finish_input(view, paste::End::Stop).await;
        let mut pane = self.panes.remove(&view);
        if starting.is_none() && !failed && pane.is_none() {
            return false;
        }
        let events = &self.shared.events;
        if let Some(pane) = &mut pane {
            pane.close_find(self.active.binding, events).await;
        }
        events.forget(view);
        events.notify(view, "exit", Value::Null);
        if let Some(s) = starting {
            s.cancel.store(true, Ordering::Release);
            events.finish(s.id, Err(why));
        }
        if self.active.view == view {
            self.clear_screen();
        }
        let Some(pane) = pane else {
            if let Some(id) = command {
                events.complete(id, Ok(Some(json!({"undo":false}))));
            }
            return true;
        };
        if let Some((id, _)) = pane.opening.as_ref() {
            events.finish(*id, Err(why));
        }
        self.retire(pane, command);
        true
    }

    /// Everything ends side by side, and whoever does not by the deadline is left behind.
    async fn close(&mut self) {
        // Also when it ended by itself.
        self.shared.shut();
        // Refuse new connections now, but keep the live ones and the
        // helper until their uploads have had a chance to clean up.
        self.desktop.networks.seal();
        self.layout.finish().await;
        self.cancel_choices(true).await;
        for s in self.starting.values() {
            s.cancel.store(true, Ordering::Release);
        }
        let uploads: Vec<_> = self.uploads.drain().map(|(_, slot)| slot.uploads).collect();
        crate::remote::upload::Uploads::finish(&uploads).await;
        for view in self.panes.keys().copied().collect::<Vec<_>>() {
            self.finish_input(view, paste::End::Stop).await;
            if let Some(pane) = self.panes.remove(&view) {
                self.retire(pane, None);
            }
        }
        let runtime = self.desktop.handle();
        let settings = std::mem::replace(&mut self.settings, work::Line::new(runtime));
        let directory = std::mem::replace(&mut self.directory, work::Line::new(runtime));
        let network = std::mem::replace(&mut self.network_jobs, network::Jobs::new(runtime));
        let sessions = async {
            while self.ending.join_next().await.is_some() {}
            self.desktop.finish_guards().await;
            self.desktop.sessions.finish().await;
        };
        let hosts = async {
            tokio::join!(directory.finish(), network.finish());
            self.desktop.catalog.finish().await;
        };
        tokio::join!(sessions, hosts, settings.finish());
        let _ = self.desktop.networks.close(self.shared.deadline()).await;
    }
}

#[cfg(test)]
#[path = "../../../moke-app/tests/support/paste_order.rs"]
mod model;
#[cfg(test)]
mod tests;
