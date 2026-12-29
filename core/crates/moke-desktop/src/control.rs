// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! One reader acknowledges every control batch. Requests run separately so
//! a pending login never holds up a disk request or another pane.
use crate::remote::{Catalog, Login, sessions::Sessions};
use moke_kernel::{
    Kernel,
    control::{Notice, OperationId, RequestId},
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
}

impl Routes {
    fn deliver(&mut self, item: Notice) {
        let serial = match item {
            Notice::Tmux { .. } => 0,
            Notice::Request { id, source } => {
                self.parent.insert(id.owner, source);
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
        self.mail.entry(serial).or_default().push_back(item);
    }
}

pub struct Desktop {
    pub kernel: Kernel,
    pub catalog: Arc<Catalog>,
    pub sessions: Arc<Sessions>,
    routes: Arc<Mutex<Routes>>,
    progress: watch::Receiver<u64>,
    reader: tokio::task::JoinHandle<()>,
}
impl Desktop {
    /// Bind one catalog and one lazy storage adapter to this kernel.
    /// Opening and using the adapter both run on blocking workers.
    pub fn new(
        open_catalog: impl FnOnce(&Kernel) -> Arc<Catalog>,
        open_store: impl Fn() -> Option<Store> + Send + Sync + 'static,
    ) -> Self {
        let mut kernel = Kernel::new();
        kernel.port = kernel
            .port
            .clone()
            .with_interactive_credential_timeout(Duration::from_secs(100));
        let catalog = open_catalog(&kernel);
        let sessions = Sessions::new(kernel.port.clone(), catalog.clone());
        let (tick, progress) = watch::channel(0);
        let routes = Arc::new(Mutex::new(Routes::default()));
        let reader = kernel.handle().spawn(drain(
            kernel.port.clone(),
            routes.clone(),
            tick,
            Arc::new(Disk {
                adapter: Mutex::default(),
                open: Box::new(open_store),
                catalog: catalog.clone(),
            }),
            sessions.clone(),
        ));
        Self {
            kernel,
            catalog,
            sessions,
            routes,
            progress,
            reader,
        }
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
    pub async fn next(&self, owner: OperationId) -> Option<Notice> {
        if owner.instance != self.port.instance() {
            return None;
        }
        let mut changed = self.progress.clone();
        loop {
            changed.borrow_and_update();
            {
                let mut routes = self.routes.lock().unwrap();
                if let Some(inbox) = routes.mail.get_mut(&owner.serial)
                    && let Some(item) = inbox.pop_front()
                {
                    if inbox.is_empty() {
                        routes.mail.remove(&owner.serial);
                    }
                    return Some(item);
                }
            }
            changed.changed().await.ok()?;
        }
    }
}
impl std::ops::Deref for Desktop {
    type Target = Kernel;
    fn deref(&self) -> &Kernel {
        &self.kernel
    }
}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// The adapter must call the supplied claim only at the commit point
/// of a fingerprint write, after checking the stored version.
pub type Store = Box<dyn FnMut(StoreCall, &dyn Fn(u64) -> bool) -> StoreReply + Send>;

struct Disk {
    adapter: Mutex<Option<Store>>,
    open: Box<dyn Fn() -> Option<Store> + Send + Sync>,
    catalog: Arc<Catalog>,
}

fn answer_store(disk: Arc<Disk>, routes: Arc<Mutex<Routes>>, call: StoreCall) -> StoreReply {
    let Ok(mut store) = disk.adapter.lock() else {
        return StoreReply::Io;
    };
    if store.is_none() {
        if matches!(call, StoreCall::Seal { .. }) {
            return StoreReply::Sealed;
        }
        *store = (disk.open)();
    }
    let Some(store) = store.as_mut() else {
        return StoreReply::Io;
    };
    let hosts = matches!(
        call,
        StoreCall::Write {
            name: Block::Hosts | Block::Keys,
            ..
        }
    );
    let write = hosts.then(|| disk.catalog.host_write());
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
    login: Option<Arc<Login>>,
    disk: Arc<Disk>,
    routes: Arc<Mutex<Routes>>,
) {
    let answer = match port.host_request(id).await {
        Ok(Some((HostRequest::Storage { call }, _))) => {
            let reply = tokio::task::spawn_blocking(move || answer_store(disk, routes, call))
                .await
                .unwrap_or(StoreReply::Io);
            HostAnswer::Storage { reply }
        }
        Ok(Some((request, deadline))) => match login {
            Some(login) => login.reply(id, request, deadline).await,
            None => HostAnswer::Failed,
        },
        _ => HostAnswer::Failed,
    };
    let _ = port.host_answer(id, answer).await;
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
                        login.stop()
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
                    let login = {
                        let mut table = routes.lock().unwrap();
                        let login = table.logins.get(&source).cloned();
                        if let Some(l) = &login {
                            table.pending.insert(id.owner, l.clone());
                        }
                        login
                    };
                    tokio::spawn(respond(
                        port.clone(),
                        id,
                        login,
                        disk.clone(),
                        routes.clone(),
                    ));
                }
                Notice::Interrupt { id } if id.owner.serial >= 1 << 63 => {
                    if let Some(login) = routes.lock().unwrap().pending.get(&id.owner) {
                        login.interrupt(id);
                    }
                }
                Notice::Terminal { op, .. } if op.serial >= 1 << 63 => {
                    routes.lock().unwrap().pending.remove(&op);
                    let _ = port.dispose(op).await;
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
