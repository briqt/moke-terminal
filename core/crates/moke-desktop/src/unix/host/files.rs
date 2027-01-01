// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unix integration for the file panel. The window observes sessions and
//! owns native requests. Listing, file operations and encoding run elsewhere.
mod bridge;
mod closing;
mod copies;
mod operations;
mod provider;
#[cfg(test)]
mod tests;

use super::{Command, Desktop, Pane, Reply as CommandReply, Result, Shared, Wake, Window, Work};
use crate::{
    disk,
    file_panel::{self as panel, Application, Job, NativeRequest, Panel, Work as Task},
};
use moke_app::files::{self, Binding, Connection, Context, Link as LinkState, Path, Scope};
use moke_kernel::{
    control::OperationId,
    files::{Registry, transfer::Transfers},
    rules::Stage,
};
use provider::Provider;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::Instant,
};

#[cfg(test)]
#[derive(Default)]
struct TestDisk {
    reads: std::sync::atomic::AtomicUsize,
    pages: std::sync::atomic::AtomicUsize,
    hold: Mutex<Option<(std::sync::mpsc::Sender<()>, oneshot::Receiver<()>)>>,
}

pub(super) struct Data {
    #[cfg(test)]
    disk: TestDisk,
    app: Arc<Application>,
    copies: Arc<copies::Copies>,
}

pub(super) enum Message {
    Jobs(Vec<Job>, Option<std::time::Instant>),
    Server(u64, u64, Option<moke_ssh::HostKeys>),
    Home(u64, OperationId, String),
    Checked(u64, disk::Result<()>),
}

struct Seen {
    attempt: u64,
    binding: Binding,
    label: String,
    home: Option<String>,
    shell: Option<crate::local_shell::PasteShell>,
    cwd: String,
    running: bool,
    asked: bool,
    epoch: u64,
}

pub(super) struct Bridge {
    pub(super) panel: Arc<Panel>,
    provider: Arc<Provider>,
    queue: Arc<Transfers>,
    app: Arc<Application>,
    seen: HashMap<u64, Seen>,
    visible: bool,
    pub(super) showing: Option<u64>,
    zh: bool,
    active_window: u64,
    clock: Option<JoinHandle<()>>,
    transfers: JoinHandle<()>,
    reader: Option<(Scope, JoinHandle<()>)>,
    actions: Arc<Mutex<HashMap<u64, oneshot::Sender<()>>>>,
    native: HashMap<u64, (u64, NativeRequest, bool)>,
    retiring: mpsc::UnboundedSender<OperationId>,
    pub(super) reaper: Option<mpsc::UnboundedReceiver<OperationId>>,
    closing: closing::Closing,
    pub(super) unavailable: bool,
}

impl Drop for Bridge {
    fn drop(&mut self) {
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

pub(super) async fn reap(d: &Desktop, rx: Option<mpsc::UnboundedReceiver<OperationId>>) {
    if let Some(mut rx) = rx {
        while let Some(id) = rx.recv().await {
            while d.files.lookup(id).is_some() && !d.files_drain(id).await {
                tokio::task::yield_now().await;
            }
        }
    }
    std::future::pending::<()>().await;
}

impl Bridge {
    pub(super) fn start<W: Wake + Send + Sync + 'static>(
        d: &mut Desktop,
        shared: &Arc<Shared<W>>,
        tx: &mpsc::Sender<Work>,
        downloads: PathBuf,
        isolated: Option<PathBuf>,
        zh: bool,
    ) -> Option<Box<Self>> {
        let notices = Arc::downgrade(shared);
        let provider = Provider::new(d, isolated, downloads, zh, move |value| {
            if let Some(shared) = notices.upgrade() {
                shared.events.notify(0, "files", value);
            }
        });
        let callback = provider.clone();
        let binding = d.catalog.store_binding();
        d.files.rebind(binding);
        let root = OperationId {
            instance: d.port.instance(),
            serial: provider.next(),
        };
        let queue = d.start_files(root, String::new(), move |source, request, _| {
            callback.clone().reply(source, request)
        })?;
        let app = Application::new(d.files.clone(), queue.run);
        provider.cleanup(d.handle(), &app);
        provider.app.set(app.clone()).ok()?;
        let mut updates = app.take_updates()?;
        let reply = tx.clone();
        let sink = Arc::downgrade(shared);
        let panel = Arc::new(
            Panel::start(app.clone(), zh, move |delivery| {
                if let Some(shared) = sink.upgrade() {
                    let (jobs, deadline) = delivery.publish(&shared.events);
                    let _ =
                        reply.blocking_send(Work::Files(Box::new(Message::Jobs(jobs, deadline))));
                }
            })
            .ok()??,
        );
        shared
            .files
            .set(Data {
                app: app.clone(),
                copies: provider.copies.clone(),
                #[cfg(test)]
                disk: TestDisk::default(),
            })
            .ok()?;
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
            panel,
            provider,
            queue,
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

    fn observe(&mut self, p: &Pane, tx: &mpsc::Sender<Work>, home: &str, can_input: bool) {
        let pane = p.view;
        let old = self.seen.get(&pane);
        let same = old.filter(|o| o.attempt == p.attempt);
        let epoch = p.remote.as_ref().map_or(0, |(login, _)| login.host.epoch);
        let mut asked = p.stage == Stage::Ready && same.is_some_and(|s| s.asked);
        let binding = match &p.remote {
            None => Binding::Local(moke_domain::files::local_system()),
            Some((login, _)) if login.host.target.host.telnet => Binding::Telnet,
            Some((login, _)) => {
                let link = if p.stage.terminal() {
                    LinkState::Disconnected
                } else if p.stage != Stage::Ready {
                    LinkState::Login
                } else {
                    if !asked {
                        asked = true;
                        let session = p.session.clone();
                        let tx = tx.clone();
                        let attempt = p.attempt;
                        tokio::spawn(async move {
                            let server = session.server_once_ready().await;
                            let result = Message::Server(pane, attempt, server);
                            let _ = tx.send(Work::Files(Box::new(result))).await;
                        });
                    }
                    self.provider
                        .ready
                        .lock()
                        .unwrap()
                        .get(&pane)
                        .filter(
                            |c| matches!(c.link, LinkState::Ready(id) if id.serial == p.attempt),
                        )
                        .map_or(LinkState::Login, |c| c.link.clone())
                };
                Binding::Remote {
                    host: login.host.target.host.id.clone(),
                    link,
                }
            }
        };
        let remote = p.remote.is_some();
        let cwd = if !remote {
            p.status.place()
        } else if !p.remote_name.is_empty() {
            p.row
                .pane
                .as_ref()
                .and_then(|r| r.path.as_deref())
                .unwrap_or("")
        } else {
            p.status.remote_place()
        };
        let shell = can_input.then(|| {
            p.paste_shell
                .clone()
                .unwrap_or(crate::local_shell::PasteShell::Posix)
        });
        let mut folder = if remote {
            same.and_then(|s| s.home.clone())
        } else {
            Some(home.to_owned())
        };
        let label = p.name.clone();
        let running = !p.status.program().is_empty();
        let changed = same.is_none_or(|s| s.binding != binding || s.epoch != epoch);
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
        if changed || same.is_none_or(|s| s.shell != shell || s.label != label || s.home != folder)
        {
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
            let path = std::path::Path::new(cwd).is_absolute().then(|| {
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
                attempt: p.attempt,
                binding,
                label,
                home: folder,
                shell,
                cwd: cwd.to_owned(),
                running,
                asked,
                epoch,
            },
        );
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn sync_files(&mut self) {
        let current = self.current;
        let input = self
            .input_target(current)
            .is_ok_and(|p| p.stage == Stage::Ready && !p.composing);
        let Some(files) = &mut self.files else { return };
        if files.unavailable {
            return;
        }
        let showing = (files.visible
            && !self.hidden.contains_key(&current.view)
            && self
                .panes
                .get(&current.view)
                .is_some_and(|p| p.context.visible))
        .then_some(current.view);
        for p in self.panes.values() {
            if p.view != crate::protocol::PREVIEW {
                files.observe(p, &self.tx, &self.home, p.view == current.view && input);
            }
        }
        let active = self.shared.activity.lock().unwrap().window;
        if active != files.active_window {
            files.active_window = active;
            if active != 0
                && showing == files.showing
                && let Some(pane) = showing
            {
                let _ = files.panel.submit(panel::Input::Refresh(pane));
            }
        }
        if files.showing != showing {
            files.cancel_read();
            files.provider.release_page(None);
            files.showing = showing;
            let _ = files.panel.submit(panel::Input::Show(showing));
        }
    }

    pub(super) fn file_message(&mut self, message: Message) {
        let Some(files) = &mut self.files else { return };
        match message {
            Message::Server(view, attempt, Some(server)) => {
                let Some(p) = self
                    .panes
                    .get(&view)
                    .filter(|p| p.attempt == attempt && p.stage == Stage::Ready)
                else {
                    return;
                };
                let Some((login, _)) = &p.remote else { return };
                let link = LinkState::Ready(OperationId {
                    instance: self.desktop.port.instance(),
                    serial: attempt,
                });
                let connection = Connection {
                    pane: view,
                    link,
                    server,
                    target: login.host.target.clone(),
                    label: p.name.clone(),
                    binding: self.desktop.catalog.store_binding(),
                    epoch: login.host.epoch,
                };
                files
                    .provider
                    .ready
                    .lock()
                    .unwrap()
                    .insert(view, connection);
            }
            Message::Server(view, attempt, None) => {
                if let Some(seen) = files.seen.get(&view)
                    && seen.attempt == attempt
                {
                    self.shared.events.notify(
                        view,
                        "files",
                        serde_json::json!({"kind":"status","reason":{"code":"files.disconnected",
                        "text":crate::message::text("files.disconnected",files.zh)}}),
                    );
                }
            }
            Message::Home(pane, id, home) => {
                if let Some(seen) = files.seen.get_mut(&pane)
                    && matches!(seen.binding,Binding::Remote{link:LinkState::Ready(current),..} if current==id)
                    && seen.home.as_ref() != Some(&home)
                {
                    self.shared.events.notify(
                        pane,
                        "files",
                        serde_json::json!({"kind":"home","path":home}),
                    );
                    seen.home = Some(home);
                    let connection = files
                        .provider
                        .ready
                        .lock()
                        .unwrap()
                        .get(&pane)
                        .cloned()
                        .map(Box::new);
                    let _ = files.panel.submit(panel::Input::Session {
                        pane,
                        binding: seen.binding.clone(),
                        label: seen.label.clone(),
                        home: seen.home.clone(),
                        shell: seen.shell.clone(),
                        connection,
                    });
                }
            }
            Message::Checked(id, checked) => {
                if let Some((pane, mut pending, trash)) = files.native.remove(&id) {
                    let result = checked.map_err(|e| e.message(Context::Read)).and_then(|_| {
                        (files.showing == Some(pane)
                            && files
                                .seen
                                .get(&pane)
                                .is_some_and(|s| matches!(s.binding, Binding::Local(_))))
                        .then_some(())
                        .ok_or("files.stale")
                    });
                    match result {
                        Ok(()) => {
                            pending.publish(&self.shared.events);
                            files.native.insert(id, (pane, pending, trash));
                        }
                        Err(code) => {
                            let _ = pending.complete(panel::Reply::Native(Err(code)));
                        }
                    }
                }
            }
            Message::Jobs(jobs, at) => {
                files.schedule(at);
                for job in jobs {
                    self.file_job(job);
                }
            }
        }
    }
}
