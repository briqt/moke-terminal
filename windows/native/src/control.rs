// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! One reader acknowledges every control batch. Requests run separately so
//! a pending login never holds up a disk request or another pane.
use moke_desktop::{
    remote::{Catalog, Login, sessions::Sessions},
    windows::storage::Storage,
};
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
    pub fn new() -> Self {
        let mut kernel = Kernel::new();
        kernel.port = kernel
            .port
            .clone()
            .with_interactive_credential_timeout(Duration::from_secs(100));
        let catalog = Catalog::open_with_profile(&kernel, crate::preferences::test_home());
        let sessions = Sessions::new(kernel.port.clone(), catalog.clone());
        let (tick, progress) = watch::channel(0);
        let routes = Arc::new(Mutex::new(Routes::default()));
        let reader = kernel.handle().spawn(drain(
            kernel.port.clone(),
            routes.clone(),
            tick,
            catalog.clone(),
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

struct Disk {
    adapter: Mutex<Option<Storage>>,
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
        *store = match crate::preferences::test_home() {
            Some(profile) => Storage::open_profile(&profile),
            None => Storage::open(),
        }
        .ok();
    }
    let Some(store) = store.as_ref() else {
        return StoreReply::Io;
    };
    let hosts = matches!(
        call,
        StoreCall::Write {
            name: Block::Hosts,
            ..
        }
    );
    let write = hosts.then(|| disk.catalog.host_write());
    let answer = store.answer(call, |waiter| {
        let table = routes.lock().unwrap();
        table
            .pending
            .iter()
            .any(|(id, login)| id.serial == waiter && login.claim(waiter))
    });
    match write {
        Some(write) => write.finish(answer.reply),
        None => answer.reply,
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
    catalog: Arc<Catalog>,
    sessions: Arc<Sessions>,
) {
    let disk = Arc::new(Disk {
        adapter: Mutex::default(),
        catalog,
    });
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
fn a_concurrent_edit_does_not_delete_or_replace_a_new_target() {
    use serde_json::json;
    use std::sync::atomic::AtomicBool;
    let kernel = Kernel::new();
    let catalog = Catalog::open(&kernel);
    let dir = std::env::temp_dir().join(format!("moke-hosts-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    {
        let disk = Arc::new(Disk {
            adapter: Mutex::new(Some(Storage::open_profile(&dir).unwrap())),
            catalog: catalog.clone(),
        });
        let other = Storage::open_profile(&dir).unwrap();
        let mut version = 0;
        let mut ordinal = 0;
        let mut replace = |name: &str| {
            ordinal += 1;
            let bytes = json!([{"id":"sample","host":name,"username":"user","port":22}])
                .to_string()
                .into_bytes();
            let call = StoreCall::Write {
                name: Block::Hosts,
                round: 1,
                commit: ordinal,
                expected: version,
                bytes: Some(bytes.into()),
                waiter: None,
            };
            let StoreReply::Durable { version: next } = other.answer(call, |_| false).reply else {
                panic!("could not stage competing revision")
            };
            version = next;
        };
        replace("first");
        let port = &kernel.port;
        kernel.handle().block_on(async {
            let steps = async {
                let mut turn = 0;
                let serve = async {
                    loop {
                        let batch = port.next_control().await.unwrap();
                        assert!(port.ack(batch.instance, batch.sequence).await.unwrap());
                        for item in batch.items {
                            let Notice::Request { id, .. } = item else {
                                continue;
                            };
                            let (HostRequest::Storage { call }, _) =
                                port.host_request(id).await.unwrap().unwrap()
                            else {
                                panic!("unexpected request")
                            };
                            if matches!(
                                call,
                                StoreCall::Write {
                                    name: Block::Hosts,
                                    ..
                                }
                            ) {
                                turn += 1;
                                assert!(turn <= 2, "unexpected automatic retry");
                                // A second adapter commits after the form check but before
                                // the original adapter can acquire the file lock.
                                replace(if turn == 1 { "second" } else { "third" });
                            }
                            let reply = answer_store(disk.clone(), Default::default(), call);
                            port.host_answer(id, HostAnswer::Storage { reply })
                                .await
                                .unwrap();
                        }
                    }
                };
                let edit = async {
                    let cancel = AtomicBool::new(false);
                    let first = catalog.list().await.unwrap()["hosts"][0].clone();
                    assert_eq!(first["address"], "first");
                    assert_eq!(catalog.delete(&first, &cancel).await, Err("conflict"));
                    let mut next = catalog.list().await.unwrap()["hosts"][0].clone();
                    assert_eq!(next["address"], "second");
                    next.as_object_mut().unwrap().remove("last");
                    next["address"] = "replacement".into();
                    assert!(matches!(
                        catalog.save(&next, &cancel).await,
                        Err("conflict")
                    ));
                    assert_eq!(
                        catalog.list().await.unwrap()["hosts"][0]["address"],
                        "third"
                    );
                    catalog.finish().await;
                };
                tokio::select! { _=serve=>unreachable!(), _=edit=>() }
            };
            tokio::time::timeout(Duration::from_secs(15), steps)
                .await
                .unwrap();
        });
    }
    std::fs::remove_dir_all(dir).unwrap();
}
