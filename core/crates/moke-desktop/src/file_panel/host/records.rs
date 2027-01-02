// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Directory download roots share the profile's encrypted block adapter.
//! Individual file checkpoints stay in the kernel's queue.
use super::*;
use crate::storage::Blocks;
#[cfg(unix)]
use crate::unix::storage::Storage;
#[cfg(windows)]
use crate::windows::storage::Storage;
use moke_app::files::folders::Root;
use moke_domain::{RouteEndpoint, TransferDestination};
use moke_kernel::store::StoreReply;
use moke_ssh::HostKeys;
use serde::{Deserialize, Serialize};
use serde_json::json;

const FILE: &str = "folder-transfers.bin";
const READ: &str = "files.recordsUnreadable";
const WRITE: &str = "files.recordsUnsaved";

#[derive(Serialize, Deserialize)]
#[serde(remote = "RouteEndpoint")]
struct Address {
    address: String,
    port: i32,
    username: String,
}
#[derive(Serialize, Deserialize)]
struct Hop(#[serde(with = "Address")] RouteEndpoint);
#[derive(Serialize, Deserialize)]
struct Record {
    host: String,
    label: String,
    name: String,
    local: String,
    remote: String,
    leads: String,
    server: String,
    jump_key: Option<String>,
    endpoint: Hop,
    jump: Option<Hop>,
    network_id: Option<String>,
    network_kind: Option<String>,
    network_revision: Option<i32>,
    proxy_type: Option<String>,
    proxy_host: Option<String>,
    proxy_port: Option<i32>,
    control_url: Option<String>,
    items: u64,
    bytes: u64,
}
impl Record {
    fn capture(root: &Root, items: u64, bytes: u64) -> Result<Self> {
        let d = root.destination.clone();
        Ok(Self {
            host: root.host.clone(),
            label: root.label.clone(),
            name: root.name.clone(),
            local: root.local.clone(),
            remote: root.remote.clone(),
            leads: root.leads.clone().ok_or(WRITE)?,
            server: root.server.target.clone(),
            jump_key: root.server.jump.clone(),
            endpoint: Hop(d.endpoint),
            jump: d.jump.map(Hop),
            network_id: d.network_id,
            network_kind: d.network_kind,
            network_revision: d.network_revision,
            proxy_type: d.proxy_type,
            proxy_host: d.proxy_host,
            proxy_port: d.proxy_port,
            control_url: d.control_url,
            items,
            bytes,
        })
    }
    fn restore(self, id: String) -> Result<Root> {
        let dir = disk::grant::Folder::decode(&self.local).map_err(|_| READ)?;
        let server = HostKeys {
            target: self.server,
            jump: self.jump_key,
        };
        if id.is_empty()
            || id.contains('/')
            || !self.remote.starts_with('/')
            || !self.leads.starts_with('/')
            || !server.complete(self.jump.is_some())
            || !moke_domain::safe_entry_name(&self.name)
        {
            return Err(READ);
        }
        Ok(Root {
            id,
            host: self.host,
            label: self.label,
            server,
            upload: false,
            name: self.name,
            remote: self.remote,
            leads: Some(self.leads),
            local: self.local,
            display: dir.path().to_string_lossy().into_owned(),
            merge: false,
            numbered: false,
            resume: true,
            destination: TransferDestination {
                endpoint: self.endpoint.0,
                jump: self.jump.map(|h| h.0),
                network_id: self.network_id,
                network_kind: self.network_kind,
                network_revision: self.network_revision,
                proxy_type: self.proxy_type,
                proxy_host: self.proxy_host,
                proxy_port: self.proxy_port,
                control_url: self.control_url,
            },
        })
    }
}

pub(super) struct Records {
    open: Box<dyn Fn() -> Option<Arc<Storage>> + Send + Sync>,
    lock: Mutex<()>,
}
impl Records {
    pub(super) fn new(
        open: impl Fn() -> Option<Arc<Storage>> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            open: Box::new(open),
            lock: Mutex::new(()),
        })
    }
    fn read(storage: &Storage) -> Result<(u64, HashMap<String, Record>)> {
        match storage.snapshot(FILE) {
            StoreReply::Missing { .. } => Ok((0, HashMap::new())),
            StoreReply::Present { version, bytes } => serde_json::from_slice(bytes.as_ref())
                .map(|m| (version, m))
                .map_err(|_| READ),
            _ => Err(READ),
        }
    }
    pub(super) fn restore(
        self: &Arc<Self>,
        runtime: &tokio::runtime::Handle,
        app: Arc<Application>,
        sink: impl Fn(serde_json::Value) + Send + 'static,
        zh: bool,
    ) {
        let store = self.clone();
        runtime.spawn_blocking(move || {
            let result = (|| {
                let _guard = store.lock.lock().unwrap();
                let Some(storage) = (store.open)() else {
                    return Ok(());
                };
                let (_, roots) = Self::read(&storage)?;
                for (id, row) in roots {
                    let (items, bytes) = (row.items, row.bytes);
                    let root = row.restore(id.clone())?;
                    let mut jobs = app.jobs.lock().unwrap();
                    if jobs.folder(&id).is_some() {
                        continue;
                    }
                    jobs.restore_folder(root)?;
                    jobs.folder_progress(
                        &id,
                        files::folders::Progress {
                            items,
                            ..Default::default()
                        },
                        0,
                        i64::try_from(bytes).ok(),
                    );
                }
                Ok::<_, &'static str>(())
            })();
            if let Err(code) = result {
                sink(json!({"kind":"notice","reason":panel::events::message(code,zh)}));
            }
            app.registry.notify();
        });
    }
    pub(super) async fn change(
        self: &Arc<Self>,
        id: String,
        record: Option<(&Root, u64, u64)>,
    ) -> Result<()> {
        let row = record
            .map(|(root, items, bytes)| Record::capture(root, items, bytes))
            .transpose()?;
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = store.lock.lock().unwrap();
            let Some(storage) = (store.open)() else {
                return Ok(());
            };
            let (ver, mut set) = Self::read(&storage)?;
            if let Some(row) = row {
                set.insert(id, row);
            } else if set.remove(&id).is_none() {
                return Ok(());
            }
            let response = if set.is_empty() {
                storage.remove_sync(FILE, ver)
            } else {
                let bytes = serde_json::to_vec(&set).map_err(|_| WRITE)?;
                storage.commit(FILE, ver, &bytes, None, None::<fn() -> bool>)
            };
            match response {
                StoreReply::Durable { .. } => Ok(()),
                StoreReply::Conflict => Err("files.recordsElsewhere"),
                _ => Err(WRITE),
            }
        })
        .await
        .map_err(|_| WRITE)?
    }
}
