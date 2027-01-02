// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One reader acknowledges every control batch. Requests run separately so
//! a pending login never holds up a disk request or another pane.
use crate::catalog::{Catalog, Login, sessions::Sessions};
use moke_kernel::network::bridge::NetCall;
use moke_kernel::{
    Kernel,
    control::{Decision, Notice, OperationId, RequestId},
    platform::{HostAnswer, HostRequest},
    port::Port,
    store::{Block, StoreCall, StoreReply},
};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::watch;

#[derive(Default)]
struct Routes {
    parent: HashMap<OperationId, u64>,
    logins: HashMap<u64, Arc<Login>>,
    pending: HashMap<OperationId, Arc<Login>>,
    mail: HashMap<u64, VecDeque<Notice>>,
    file_host: Option<Arc<FileHost>>,
    sync_host: Option<Arc<FileHost>>,
    interrupts: HashMap<OperationId, tokio::sync::oneshot::Sender<()>>,
}

impl Routes {
    fn deliver(&mut self, item: Notice) {
        let serial = match item {
            Notice::Tmux { .. } => 0,
            Notice::Request { id, source } => {
                if self.mail.contains_key(&source) {
                    self.parent.insert(id.owner, source);
                }
                source
            }
            Notice::Interrupt { id } | Notice::Handoff { id, .. } | Notice::Release { id, .. } => {
                self.parent
                    .get(&id.owner)
                    .copied()
                    .unwrap_or(id.owner.serial)
            }
            Notice::Result { op, .. } => self.parent.get(&op).copied().unwrap_or(op.serial),
            Notice::Terminal { op, .. } => self.parent.remove(&op).unwrap_or(op.serial),
        };
        if let Some(mail) = self.mail.get_mut(&serial) {
            mail.push_back(item);
        }
    }
}

pub struct Control {
    _reader: Reader,
    routes: Arc<Mutex<Routes>>,
    progress: watch::Receiver<u64>,
    instance: u64,
}

type Reply = std::pin::Pin<Box<dyn Future<Output = HostAnswer> + Send>>;
type Answer = dyn Fn(u64, NetCall, u64) -> Reply + Send + Sync;
type FileHost = dyn Fn(u64, HostRequest, u64) -> Reply + Send + Sync;

impl Control {
    pub fn kernel() -> Kernel {
        let mut kernel = Kernel::new();
        kernel.port = kernel
            .port
            .clone()
            .with_interactive_credential_timeout(Duration::from_secs(100))
            .with_password_retries();
        kernel
            .port
            .set_default_control(crate::catalog::DEFAULT_CONTROL.into());
        kernel
    }

    pub fn start(
        kernel: &Kernel,
        catalog: Arc<Catalog>,
        sessions: Arc<Sessions>,
        open_store: impl Fn() -> Option<Store> + Send + Sync + 'static,
        answer: impl Fn(u64, NetCall, u64) -> Reply + Send + Sync + 'static,
        terminate: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (tick, progress) = watch::channel(0);
        let routes = Arc::new(Mutex::new(Routes::default()));
        let reader = kernel.handle().spawn(drain(
            kernel.port.clone(),
            routes.clone(),
            tick,
            Arc::new(Disk {
                answer: Box::new(answer),
                adapter: Mutex::default(),
                open: Box::new(open_store),
                catalog,
            }),
            sessions,
        ));
        Self {
            _reader: Reader {
                task: reader,
                terminate: Box::new(terminate),
            },
            routes,
            progress,
            instance: kernel.port.instance(),
        }
    }

    pub async fn finish_guards(&self) {
        let mut changed = self.progress.clone();
        let drain = async {
            loop {
                changed.borrow_and_update();
                if !self
                    .routes
                    .lock()
                    .unwrap()
                    .logins
                    .values()
                    .any(|l| l.cleanup)
                    || changed.changed().await.is_err()
                {
                    return;
                }
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), drain).await;
    }

    /// Install the file provider on the one control reader, before starting
    /// a queue. Responses still cross the normal ownership ledger.
    ///
    /// Once its request has ended, the future of an answer is dropped without
    /// further notice, and a finished answer goes unused. A provider removes
    /// by itself what it made for either, such as the file of a `FileCreate`.
    /// Only a deletion runs to its end, see [HostRequest::outlasts_close].
    pub fn file_host<F>(&self, answer: impl Fn(u64, HostRequest, u64) -> F + Send + Sync + 'static)
    where
        F: Future<Output = HostAnswer> + Send + 'static,
    {
        self.routes.lock().unwrap().file_host = Some(Arc::new(move |source, request, deadline| {
            Box::pin(answer(source, request, deadline))
        }));
    }

    pub fn sync_host<F>(
        &self,
        answer: impl Fn(moke_kernel::store::SyncCall) -> F + Send + Sync + 'static,
    ) where
        F: Future<Output = HostAnswer> + Send + 'static,
    {
        self.routes.lock().unwrap().sync_host = Some(Arc::new(move |_, request, _| {
            let HostRequest::Sync { call } = request else {
                unreachable!()
            };
            Box::pin(answer(call))
        }));
    }

    pub fn register(&self, login: Arc<Login>) {
        self.routes
            .lock()
            .unwrap()
            .logins
            .insert(login.attempt, login);
    }
    pub fn unregister(&self, attempt: u64) {
        if let Some(login) = self.routes.lock().unwrap().logins.remove(&attempt) {
            login.stop()
        }
    }
    /// Unregister the login of an operation that has its result.
    pub fn finish_login(&self, attempt: u64) {
        if let Some(login) = self.routes.lock().unwrap().logins.remove(&attempt) {
            login.finish()
        }
    }
    /// Subscribe before opening a session so even an immediate exit is observed.
    pub fn listen(&self, owner: OperationId) -> Option<Inbox> {
        if owner.instance != self.instance {
            return None;
        }
        let mut routes = self.routes.lock().unwrap();
        let std::collections::hash_map::Entry::Vacant(slot) = routes.mail.entry(owner.serial)
        else {
            return None;
        };
        slot.insert(VecDeque::new());
        Some(Inbox {
            owner,
            routes: self.routes.clone(),
            progress: self.progress.clone(),
        })
    }
}

/// The shell owns its subscription through the last close notification.
pub struct Inbox {
    owner: OperationId,
    routes: Arc<Mutex<Routes>>,
    progress: watch::Receiver<u64>,
}
impl Inbox {
    pub fn owner(&self) -> OperationId {
        self.owner
    }
    pub async fn next(&self) -> Option<Notice> {
        let mut changed = self.progress.clone();
        loop {
            changed.borrow_and_update();
            if let Some(item) = self
                .routes
                .lock()
                .unwrap()
                .mail
                .get_mut(&self.owner.serial)?
                .pop_front()
            {
                return Some(item);
            }
            changed.changed().await.ok()?;
        }
    }
}
impl Drop for Inbox {
    fn drop(&mut self) {
        let mut routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        routes.mail.remove(&self.owner.serial);
        routes
            .parent
            .retain(|_, source| *source != self.owner.serial);
    }
}
struct Reader {
    task: tokio::task::JoinHandle<()>,
    terminate: Box<dyn Fn() + Send + Sync>,
}
impl Drop for Reader {
    fn drop(&mut self) {
        (self.terminate)();
        self.task.abort();
    }
}

/// The adapter must call the supplied claim only at the commit point
/// of a fingerprint write, after checking the stored version.
pub type Store = Box<dyn FnMut(StoreCall, &dyn Fn(u64) -> bool) -> StoreReply + Send>;

struct Disk {
    answer: Box<Answer>,
    adapter: Mutex<Option<Store>>,
    open: Box<dyn Fn() -> Option<Store> + Send + Sync>,
    catalog: Arc<Catalog>,
}

fn answer_store(disk: Arc<Disk>, routes: Arc<Mutex<Routes>>, call: StoreCall) -> StoreReply {
    let Ok(mut store) = disk.adapter.lock() else {
        return StoreReply::Io;
    };
    if store.is_none() {
        if matches!(
            call,
            StoreCall::Seal { .. }
                | StoreCall::Transfers {
                    op: moke_kernel::store::TransferBlock::Seal,
                    ..
                }
        ) {
            return StoreReply::Sealed;
        }
        *store = (disk.open)();
    }
    let Some(store) = store.as_mut() else {
        return StoreReply::Io;
    };
    let checked = matches!(
        call,
        StoreCall::Write {
            name: Block::Hosts | Block::Keys,
            ..
        } | StoreCall::Write {
            name: Block::Trust,
            waiter: Some(_),
            ..
        }
    );
    let write = checked.then(|| disk.catalog.host_write());
    let answer = store(call, &|waiter| {
        let table = routes.lock().unwrap();
        table
            .pending
            .iter()
            .any(|(id, login)| id.serial == waiter && login.claim(waiter))
    });
    match write {
        Some(write) => write.finish(answer),
        None => answer,
    }
}

async fn respond(
    port: Port,
    id: RequestId,
    source: u64,
    login: Option<Arc<Login>>,
    interrupt: Option<tokio::sync::oneshot::Receiver<()>>,
    disk: Arc<Disk>,
    routes: Arc<Mutex<Routes>>,
) {
    let answer = match port.host_request(id).await {
        Ok(Some((HostRequest::Net { call }, until))) => (disk.answer)(source, call, until).await,
        Ok(Some((HostRequest::NetworkRevoked { network, epoch }, _))) => {
            let input = moke_domain::tmux_machine::TmuxInput::NetworkInvalidated {
                network_id: network,
                before_epoch: Some(epoch as i64),
            };
            if port.tmux_fact(input).await.is_ok() {
                HostAnswer::Done
            } else {
                HostAnswer::Failed
            }
        }
        Ok(Some((HostRequest::Storage { call }, _))) => {
            let reply = tokio::task::spawn_blocking(move || answer_store(disk, routes, call))
                .await
                .unwrap_or(StoreReply::Io);
            HostAnswer::Storage { reply }
        }
        Ok(Some((
            request @ (HostRequest::Sync { .. }
            | HostRequest::FileOpen { .. }
            | HostRequest::FileCreate { .. }
            | HostRequest::FileStat { .. }
            | HostRequest::FileFinish { .. }
            | HostRequest::Transfer { .. }),
            deadline,
        ))) => {
            let host = {
                let routes = routes.lock().unwrap();
                if matches!(request, HostRequest::Sync { .. }) {
                    routes.sync_host.clone()
                } else {
                    routes.file_host.clone()
                }
            };
            match (host, interrupt) {
                (Some(answer), _) if request.outlasts_close() => {
                    answer(source, request, deadline).await
                }
                (Some(answer), Some(interrupted)) => tokio::select! {
                    biased;
                    _=interrupted=>HostAnswer::Failed,
                    result=answer(source,request,deadline)=>result,
                },
                _ => HostAnswer::Failed,
            }
        }
        Ok(Some((request, deadline))) => match &login {
            Some(login) => login.reply(id, request, deadline).await,
            None => HostAnswer::Failed,
        },
        _ => HostAnswer::Failed,
    };
    let taken = port.host_answer(id, answer).await;
    if let Some(login) = login {
        login.settled(id, matches!(taken, Ok(Decision::Accepted)));
    }
    // Cancellation can deliver Terminal before this reply. Whichever
    // finishes second can dispose the reclaimed child.
    let _ = port.dispose(id.owner).await;
}

async fn drain(
    port: Port,
    routes: Arc<Mutex<Routes>>,
    tick: watch::Sender<u64>,
    disk: Arc<Disk>,
    sessions: Arc<Sessions>,
) {
    while let Ok(batch) = port.next_control().await {
        for item in &batch.items {
            if let Notice::Tmux { sequence } = item {
                let Ok(Some(delivery)) = port.tmux_delivery(*sequence).await else {
                    return;
                };
                for resource in &delivery.resources {
                    if let moke_kernel::tmux::TmuxResource::Finished { root } = resource
                        && let Some(login) = routes.lock().unwrap().logins.remove(&root.serial)
                    {
                        login.finish()
                    }
                }
                sessions.deliver(delivery);
            }
        }
        if port.ack(batch.instance, batch.sequence).await != Ok(true) {
            break;
        }
        for item in batch.items {
            match item {
                Notice::Request { id, source } if id.owner.serial >= 1 << 63 => {
                    let (login, interrupt) = {
                        let mut table = routes.lock().unwrap();
                        let login = table.logins.get(&source).cloned();
                        let interrupt = if table.file_host.is_some() || table.sync_host.is_some() {
                            let (tx, rx) = tokio::sync::oneshot::channel();
                            table.interrupts.insert(id.owner, tx);
                            Some(rx)
                        } else {
                            None
                        };
                        if let Some(l) = &login {
                            table.pending.insert(id.owner, l.clone());
                        }
                        (login, interrupt)
                    };
                    tokio::spawn(respond(
                        port.clone(),
                        id,
                        source,
                        login,
                        interrupt,
                        disk.clone(),
                        routes.clone(),
                    ));
                }
                Notice::Interrupt { id } if id.owner.serial >= 1 << 63 => {
                    let mut table = routes.lock().unwrap();
                    table.interrupts.remove(&id.owner);
                    if let Some(login) = table.pending.get(&id.owner) {
                        login.interrupt(id);
                    }
                }
                Notice::Terminal { op, .. } if op.serial >= 1 << 63 => {
                    {
                        let mut table = routes.lock().unwrap();
                        table.pending.remove(&op);
                        table.interrupts.remove(&op);
                    }
                    let _ = port.dispose(op).await;
                }
                Notice::Terminal { op, .. } => {
                    let cleanup = {
                        let mut table = routes.lock().unwrap();
                        if table.logins.get(&op.serial).is_some_and(|l| l.cleanup) {
                            table.logins.remove(&op.serial)
                        } else {
                            table.deliver(item);
                            None
                        }
                    };
                    if let Some(login) = cleanup {
                        login.stop();
                        let _ = port.dispose(op).await;
                    }
                }
                Notice::Result { op, .. } if op.serial >= 1 << 63 => (),
                Notice::Tmux { .. } => (),
                _ => routes.lock().unwrap().deliver(item),
            }
        }
        tick.send_replace(batch.sequence);
    }
}

#[test]
fn a_failed_open_can_retry_and_then_reuses_the_same_store() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let opens = Arc::new(AtomicUsize::new(0));
    let attempts = opens.clone();
    let desktop = Desktop::new(Catalog::open, move || {
        if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
            return None;
        }
        Some(Box::new(|call, _| match call {
            StoreCall::Read {
                name: Block::Hosts, ..
            } => StoreReply::Missing { version: 0 },
            StoreCall::Seal { .. } => StoreReply::Sealed,
            _ => StoreReply::Refused,
        }))
    });
    desktop.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            assert_eq!(desktop.catalog.list().await, Err("read"));
            for _ in 0..2 {
                let list = desktop.catalog.list().await.unwrap();
                assert_eq!(list["hosts"], serde_json::json!([]));
            }
            desktop.catalog.finish().await;
        })
        .await
        .unwrap();
    });
    assert_eq!(opens.load(Ordering::SeqCst), 2);
}

#[test]
fn only_live_shells_receive_control_mail() {
    use moke_kernel::control::{Outcome, ReplyKind};
    let desktop = Desktop::new(Catalog::open, || None);
    let op = OperationId {
        instance: desktop.port.instance(),
        serial: 7,
    };
    let child = OperationId { serial: 8, ..op };
    let request = Notice::Request {
        id: RequestId {
            owner: child,
            generation: 1,
            expected: ReplyKind::Permission,
        },
        source: op.serial,
    };
    let done = |op| Notice::Terminal {
        op,
        outcome: Outcome::Succeeded,
    };
    let inbox = desktop.control.listen(op).unwrap();
    {
        let mut routes = desktop.control.routes.lock().unwrap();
        routes.deliver(done(OperationId {
            serial: 1 << 62,
            ..op
        }));
        routes.deliver(done(OperationId { serial: 9, ..op }));
        routes.deliver(request);
        assert_eq!(routes.mail.len(), 1);
        assert_eq!(routes.mail[&7].front(), Some(&request));
    }
    drop(inbox);
    let mut routes = desktop.control.routes.lock().unwrap();
    routes.deliver(done(child));
    routes.deliver(done(op));
    assert!(routes.mail.is_empty() && routes.parent.is_empty());
}

#[test]
fn dropping_control_terminates_the_network_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let kernel = Control::kernel();
    let catalog = Catalog::open(&kernel);
    let sessions = Sessions::new(kernel.port.clone(), catalog.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let stopped = calls.clone();
    let control = Control::start(
        &kernel,
        catalog,
        sessions,
        || None,
        |_, _, _| Box::pin(std::future::ready(HostAnswer::Failed)),
        move || {
            stopped.fetch_add(1, Ordering::SeqCst);
        },
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    drop(control);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[cfg(test)]
pub(crate) struct Desktop {
    pub control: Control,
    pub kernel: Kernel,
    pub catalog: Arc<Catalog>,
    pub sessions: Arc<Sessions>,
}
#[cfg(test)]
impl Desktop {
    pub fn new(
        open_catalog: impl FnOnce(&Kernel) -> Arc<Catalog>,
        open_store: impl Fn() -> Option<Store> + Send + Sync + 'static,
    ) -> Self {
        let kernel = Control::kernel();
        let catalog = open_catalog(&kernel);
        let sessions = Sessions::new(kernel.port.clone(), catalog.clone());
        let control = Control::start(
            &kernel,
            catalog.clone(),
            sessions.clone(),
            open_store,
            |_, _, _| Box::pin(std::future::ready(HostAnswer::Failed)),
            || {},
        );
        Self {
            control,
            kernel,
            catalog,
            sessions,
        }
    }
}
#[cfg(test)]
impl std::ops::Deref for Desktop {
    type Target = Kernel;
    fn deref(&self) -> &Kernel {
        &self.kernel
    }
}
