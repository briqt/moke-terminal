// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Host integration for the file panel. The window observes sessions and
//! owns native requests. Listing, file operations and encoding run elsewhere.
mod bridge;
mod closing;
pub(crate) mod copies;
mod operations;
mod provider;
mod records;
mod trees;
#[cfg(unix)]
use crate::unix::storage::Storage;
#[cfg(windows)]
use crate::windows::storage::Storage;

use crate::{
    control::Desktop,
    disk::{self, grant::Grant},
    file_panel::{self as panel, Application, Job, NativeRequest, Panel, Work as Task},
    local_shell::PasteShell,
    protocol::{Events, Wake},
    remote::Login,
};
pub use moke_app::files::Content;
use moke_app::files::{self, Binding, Connection, Context, Link as LinkState, Path, Scope};
use moke_kernel::{
    control::OperationId,
    files::{Registry, queue::Own, transfer::Transfers},
    session::Session,
};
use provider::Provider;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::Instant,
};

type Result<T> = std::result::Result<T, &'static str>;

/// One platform event outlet per window. The outer UI object stays on
/// its own thread. A worker only holds the shared protocol endpoint.
pub trait Sink: Send + Sync + 'static {
    type Wake: Wake + Send + Sync + 'static;
    fn events(&self) -> &Events<Self::Wake>;
}

/// A ready operation must come from this pane’s terminal.
pub enum Source<'a> {
    Local {
        home: Option<&'a str>,
    },
    Disconnected(&'a str),
    Remote {
        login: &'a Login,
        disconnected: bool,
        ready: Option<(OperationId, &'a Session)>,
    },
}

/// Snapshot of the terminal state used by the panel. The native host
/// supplies only trusted directory reports, never a parsed title.
pub struct Observation<'a> {
    pub view: u64,
    pub label: &'a str,
    pub cwd: &'a str,
    pub busy: bool,
    pub shell: Option<PasteShell>,
    pub source: Source<'a>,
}

pub enum Reply {
    Now(Option<Value>),
    Later,
}
use Reply as CommandReply;

struct Command {
    id: u64,
    view: u64,
    args: Value,
    cancel: Arc<AtomicBool>,
}
#[cfg(all(test, unix))]
#[derive(Default)]
pub(crate) struct TestDisk {
    pub(crate) reads: std::sync::atomic::AtomicUsize,
    pub(crate) pages: std::sync::atomic::AtomicUsize,
    pub(crate) hold: Mutex<Option<(std::sync::mpsc::Sender<()>, oneshot::Receiver<()>)>>,
}

#[derive(Clone)]
pub struct Data {
    #[cfg(all(test, unix))]
    pub(crate) disk: Arc<TestDisk>,
    app: Arc<Application>,
    copies: Arc<copies::Copies>,
}

impl Data {
    pub fn content(&self, view: u64, id: u64) -> Option<Content> {
        self.app.content(view, id)
    }
    pub fn copy(&self, view: u64, token: u64) -> Option<PathBuf> {
        self.copies.path(view, token)
    }
    #[cfg(all(test, unix))]
    pub(crate) fn enqueue(&self, row: moke_kernel::files::queue::Row) {
        self.app.enqueue(row);
    }
}

/// The platform pumps these opaque messages on the terminal worker.
pub struct Message(Event);
enum Event {
    Jobs(Vec<Job>, Option<std::time::Instant>),
    Server(
        u64,
        OperationId,
        u64,
        Box<moke_domain::EffectiveTarget>,
        Option<moke_ssh::HostKeys>,
    ),
    Home(u64, OperationId, String),
    Checked(u64, disk::Result<()>),
}

struct Seen {
    session: Option<(OperationId, Session)>,
    binding: Binding,
    label: String,
    home: Option<String>,
    shell: Option<crate::local_shell::PasteShell>,
    cwd: String,
    running: bool,
    epoch: u64,
}

pub struct Reaper(mpsc::UnboundedReceiver<OperationId>);

pub struct Bridge<S> {
    shared: Arc<S>,
    tx: mpsc::Sender<Message>,
    rx: tokio::sync::Mutex<mpsc::Receiver<Message>>,
    current: Option<u64>,
    #[cfg(all(test, unix))]
    disk: Arc<TestDisk>,
    panel: Arc<Panel>,
    provider: Arc<Provider>,
    queue: Arc<Transfers>,
    app: Arc<Application>,
    records: Arc<records::Records>,
    turn: Arc<tokio::sync::Semaphore>,
    seen: HashMap<u64, Seen>,
    visible: bool,
    showing: Option<u64>,
    zh: bool,
    active_window: u64,
    clock: Option<JoinHandle<()>>,
    transfers: JoinHandle<()>,
    reader: Option<(Scope, JoinHandle<()>)>,
    actions: Arc<Mutex<HashMap<u64, oneshot::Sender<()>>>>,
    native: HashMap<u64, (u64, NativeRequest, bool)>,
    retiring: mpsc::UnboundedSender<OperationId>,
    reaper: Option<mpsc::UnboundedReceiver<OperationId>>,
    closing: closing::Closing,
    unavailable: bool,
}

impl<S> Drop for Bridge<S> {
    fn drop(&mut self) {
        for &pane in self.seen.keys() {
            self.app.interrupt(pane);
        }
        self.transfers.abort();
        if let Some(clock) = self.clock.take() {
            clock.abort();
        }
        if let Some((_, read)) = self.reader.take() {
            read.abort();
        }
        self.actions.lock().unwrap().clear();
    }
}

pub async fn next<S: Sink>(host: &Option<Box<Bridge<S>>>) -> Message {
    if let Some(bridge) = host
        && let Some(message) = bridge.rx.lock().await.recv().await
    {
        return message;
    }
    std::future::pending().await
}

pub async fn reap(d: &Desktop, rx: Option<Reaper>) {
    if let Some(Reaper(mut rx)) = rx {
        while let Some(id) = rx.recv().await {
            while d.files.lookup(id).is_some() && !d.files_drain(id).await {
                tokio::task::yield_now().await;
            }
        }
    }
    std::future::pending::<()>().await;
}

impl<S: Sink> Bridge<S> {
    pub fn start(
        d: &mut Desktop,
        shared: &Arc<S>,
        isolated: Option<PathBuf>,
        zh: bool,
        downloads: impl FnOnce() -> PathBuf,
        folder_store: impl Fn() -> Option<Arc<Storage>> + Send + Sync + 'static,
    ) -> Option<Box<Self>> {
        if !panel::enabled() {
            return None;
        }
        let downloads = isolated
            .as_ref()
            .map(|p| p.join("Downloads"))
            .unwrap_or_else(downloads);
        let (tx, rx) = mpsc::channel(256);
        let notices = Arc::downgrade(shared);
        let provider = Provider::new(d, isolated, downloads, zh, move |value| {
            if let Some(shared) = notices.upgrade() {
                shared.events().notify(0, "files", value);
            }
        });
        let callback = provider.clone();
        let binding = d.catalog.store_binding();
        d.files.rebind(binding);
        let root = OperationId {
            instance: d.port.instance(),
            serial: provider.next(),
        };
        // A grant names the file it created by more than its path. What is
        // downloaded to replace another one goes its own way.
        let own = Own::File(|uri| Grant::decode(uri).is_ok_and(|file| !file.staged()));
        let queue = d.start_files(root, own, move |source, request, _| {
            callback.clone().reply(source, request)
        })?;
        let app = Application::new(d.files.clone(), queue.run);
        provider.cleanup(d.handle(), &app);
        provider.app.set(app.clone()).ok()?;
        let records = records::Records::new(folder_store);
        let receiver = Arc::downgrade(shared);
        records.restore(
            d.handle(),
            app.clone(),
            move |value| {
                if let Some(shared) = receiver.upgrade() {
                    shared.events().notify(0, "files", value);
                }
            },
            zh,
        );
        let mut updates = app.take_updates()?;
        let reply = tx.clone();
        let sink = Arc::downgrade(shared);
        let panel = Arc::new(
            Panel::start(app.clone(), zh, move |delivery| {
                if let Some(shared) = sink.upgrade() {
                    let (jobs, deadline) = delivery.publish(shared.events());
                    let _ = reply.blocking_send(Message(Event::Jobs(jobs, deadline)));
                }
            })
            .ok()??,
        );
        let client = Arc::downgrade(&panel);
        let mut changes = d.files.changes();
        let transfers = d.handle().spawn(async move {
            loop {
                changes.borrow_and_update();
                let Ok((next, Ok((batch, deadline)))) = tokio::task::spawn_blocking(move || {
                    let result = updates.update();
                    (updates, result)
                })
                .await
                else {
                    break;
                };
                updates = next;
                if !batch.is_empty()
                    && client
                        .upgrade()
                        .is_none_or(|p| p.submit(panel::Input::Transfers(batch)).is_err())
                {
                    break;
                }
                tokio::select! {
                    reply = changes.changed() => if reply.is_err() { break },
                    _ = async {
                        if let Some(at) = deadline { tokio::time::sleep_until(at.into()).await }
                    }, if deadline.is_some() => (),
                }
            }
        });
        let (retiring, reaper) = mpsc::unbounded_channel();
        Some(Box::new(Self {
            shared: shared.clone(),
            tx,
            rx: tokio::sync::Mutex::new(rx),
            current: None,
            #[cfg(all(test, unix))]
            disk: Arc::default(),
            panel,
            provider,
            queue,
            records,
            turn: Arc::new(tokio::sync::Semaphore::new(1)),
            app,
            transfers,
            seen: HashMap::new(),
            showing: None,
            visible: false,
            zh,
            active_window: 0,
            clock: None,
            reader: None,
            actions: Default::default(),
            native: HashMap::new(),
            retiring,
            reaper: Some(reaper),
            closing: Default::default(),
            unavailable: false,
        }))
    }

    fn schedule(&mut self, deadline: Option<std::time::Instant>) {
        if let Some(clock) = self.clock.take() {
            clock.abort();
        }
        if let Some(at) = deadline {
            let panel = self.panel.clone();
            self.clock = Some(tokio::spawn(async move {
                tokio::time::sleep_until(at.into()).await;
                let _ = panel.submit(panel::Input::Wake);
            }));
        }
    }

    pub fn data(&self) -> Data {
        Data {
            app: self.app.clone(),
            copies: self.provider.copies.clone(),
            #[cfg(all(test, unix))]
            disk: self.disk.clone(),
        }
    }
    pub fn take_reaper(&mut self) -> Option<Reaper> {
        self.reaper.take().map(Reaper)
    }
    pub fn available(&self) -> bool {
        !self.unavailable
    }
    pub fn refresh(&self, view: u64) {
        let _ = self.panel.submit(panel::Input::Refresh(view));
    }
    pub fn foreground(&self) {
        if let Some(pane) = self.showing {
            self.refresh(pane);
        }
    }

    pub fn observe(&mut self, watch: Observation<'_>) {
        if self.unavailable {
            return;
        }
        let Observation {
            view: pane,
            label,
            cwd,
            busy: running,
            shell,
            source,
        } = watch;
        let (ready, epoch) = match &source {
            Source::Remote {
                login,
                disconnected: false,
                ready,
            } if !login.host.target.host.telnet && !login.host.local_ssh() => {
                (*ready, login.host.epoch)
            }
            _ => (None, 0),
        };
        let same = self
            .seen
            .get(&pane)
            .filter(|s| s.epoch == epoch && s.session.as_ref().map(|s| s.0) == ready.map(|r| r.0));
        let remote = !matches!(source, Source::Local { .. });
        let mut folder = match &source {
            Source::Local { home } => home.map(str::to_owned),
            _ => same.and_then(|s| s.home.clone()),
        };
        let binding = match source {
            Source::Local { .. } => Binding::Local(moke_domain::files::local_system()),
            Source::Disconnected(host) => Binding::Remote {
                host: host.into(),
                link: LinkState::Disconnected,
            },
            Source::Remote { login, .. } if login.host.local_ssh() => Binding::LocalSsh,
            Source::Remote { login, .. } if login.host.target.host.telnet => Binding::Telnet,
            Source::Remote {
                login,
                disconnected,
                ..
            } => {
                let link = if disconnected {
                    LinkState::Disconnected
                } else if let Some((owner, session)) = ready {
                    if same.is_none() {
                        let session = session.clone();
                        let target = Box::new(login.host.target.clone());
                        let tx = self.tx.clone();
                        tokio::spawn(async move {
                            let server = session.server_once_ready().await;
                            let _ = tx
                                .send(Message(Event::Server(pane, owner, epoch, target, server)))
                                .await;
                        });
                    }
                    self.provider
                        .ready
                        .lock()
                        .unwrap()
                        .get(&pane)
                        .filter(|c| c.link == LinkState::Ready(owner) && c.epoch == epoch)
                        .map_or(LinkState::Login, |c| c.link.clone())
                } else {
                    LinkState::Login
                };
                Binding::Remote {
                    host: login.host.target.host.id.clone(),
                    link,
                }
            }
        };
        let label = label.to_owned();
        let changed = same.is_none_or(|s| s.binding != binding);
        if changed {
            if !matches!(
                binding,
                Binding::Remote {
                    link: LinkState::Ready(_),
                    ..
                }
            ) {
                self.provider.ready.lock().unwrap().remove(&pane);
                if remote {
                    folder = None;
                }
            }
            self.provider.release_page(Some(pane));
        }
        let changed_session = changed
            || same.is_none_or(|s| s.shell != shell || s.label != label || s.home != folder);
        if !changed_session && same.is_some_and(|s| s.running == running && s.cwd == cwd) {
            return;
        }
        if changed_session {
            let connection = self
                .provider
                .ready
                .lock()
                .unwrap()
                .get(&pane)
                .cloned()
                .map(Box::new);
            let _ = self.panel.submit(panel::Input::Session {
                pane,
                binding: binding.clone(),
                label: label.clone(),
                home: folder.clone(),
                shell: shell.clone(),
                connection,
            });
        }
        if changed || same.is_none_or(|s| s.cwd != cwd) {
            let absolute = if remote {
                cwd.starts_with('/')
            } else {
                std::path::Path::new(cwd).is_absolute()
            };
            let path = absolute.then(|| {
                if remote {
                    Path::Remote(cwd.into())
                } else {
                    Path::Local(cwd.into())
                }
            });
            let _ = self.panel.submit(panel::Input::Terminal {
                pane,
                binding: binding.clone(),
                path,
            });
        }
        if !running && same.is_some_and(|s| s.running) {
            let _ = self.panel.submit(panel::Input::Refresh(pane));
        }
        self.seen.insert(
            pane,
            Seen {
                session: ready.map(|(id, s)| (id, s.clone())),
                binding,
                label,
                home: folder,
                shell,
                cwd: cwd.to_owned(),
                running,
                epoch,
            },
        );
    }
    /// Remember the selection even before a surface is attached. A hidden
    /// pane can request the panel but cannot start listing or borrowing.
    pub fn present(&mut self, current: Option<u64>, visible: bool, active: bool, zh: bool) {
        self.present_window(current, visible, u64::from(active), zh);
    }

    // A new activation can supersede the last before the host observes
    // the inactive state between them.
    pub(crate) fn present_window(
        &mut self,
        current: Option<u64>,
        visible: bool,
        window: u64,
        zh: bool,
    ) {
        if self.unavailable {
            return;
        }
        self.current = current;
        let showing =
            current.filter(|pane| self.visible && visible && self.seen.contains_key(pane));
        if self.zh != zh {
            self.zh = zh;
            let _ = self.panel.submit(panel::Input::Language(zh));
        }
        if window != self.active_window {
            self.active_window = window;
            if window != 0 && showing == self.showing {
                self.foreground();
            }
        }
        if self.showing != showing {
            self.cancel_read();
            self.provider.release_page(None);
            self.showing = showing;
            let _ = self.panel.submit(panel::Input::Show(showing));
        }
    }

    /// Dispatch on the terminal worker. Only the platform can confirm
    /// the current input target. Return the panes it may now retire.
    pub fn handle(
        &mut self,
        desktop: &Desktop,
        message: Message,
        can_insert: impl Fn(u64) -> bool,
    ) -> Vec<u64> {
        let mut retired = Vec::new();
        match message.0 {
            Event::Server(view, owner, epoch, target, server) => {
                let Some(seen) = self.seen.get(&view).filter(|s| {
                    s.epoch == epoch && s.session.as_ref().is_some_and(|(id, _)| *id == owner)
                }) else {
                    return retired;
                };
                if let Some(server) = server {
                    let connection = Connection {
                        pane: view,
                        link: LinkState::Ready(owner),
                        server,
                        target: *target,
                        label: seen.label.clone(),
                        binding: desktop.catalog.store_binding(),
                        epoch,
                    };
                    self.provider.ready.lock().unwrap().insert(view, connection);
                } else {
                    self.shared.events().notify(
                        view,
                        "files",
                        serde_json::json!({"kind":"status","reason":{"code":"files.disconnected",
                        "text":crate::message::text("files.disconnected",self.zh)}}),
                    );
                }
            }
            Event::Home(pane, id, home) => {
                if let Some(seen) = self.seen.get_mut(&pane)
                    && matches!(seen.binding,Binding::Remote{link:LinkState::Ready(current),..} if current==id)
                    && seen.home.as_ref() != Some(&home)
                {
                    self.shared.events().notify(
                        pane,
                        "files",
                        serde_json::json!({"kind":"home","path":home}),
                    );
                    seen.home = Some(home);
                    let connection = self
                        .provider
                        .ready
                        .lock()
                        .unwrap()
                        .get(&pane)
                        .cloned()
                        .map(Box::new);
                    let _ = self.panel.submit(panel::Input::Session {
                        pane,
                        binding: seen.binding.clone(),
                        label: seen.label.clone(),
                        home: seen.home.clone(),
                        shell: seen.shell.clone(),
                        connection,
                    });
                }
            }
            Event::Checked(id, checked) => {
                if let Some((pane, mut pending, trash)) = self.native.remove(&id) {
                    let result = checked.map_err(|e| e.message(Context::Read)).and_then(|_| {
                        (self.showing == Some(pane)
                            && self
                                .seen
                                .get(&pane)
                                .is_some_and(|s| matches!(s.binding, Binding::Local(_))))
                        .then_some(())
                        .ok_or("files.stale")
                    });
                    match result {
                        Ok(()) => {
                            pending.publish(self.shared.events());
                            self.native.insert(id, (pane, pending, trash));
                        }
                        Err(code) => {
                            let _ = pending.complete(panel::Reply::Native(Err(code)));
                        }
                    }
                }
            }
            Event::Jobs(jobs, at) => {
                self.schedule(at);
                for job in jobs {
                    self.file_job(desktop, job, &can_insert, &mut retired);
                }
            }
        }
        retired
    }
}
