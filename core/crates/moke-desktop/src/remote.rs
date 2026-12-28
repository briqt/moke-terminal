// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saved SSH destinations. A card, edit and reconnect all refer to the
//! record the user saw, never a fresh lookup by display name.
use moke_domain::{
    EffectiveTarget, SshConfigContext, SshConfigDirectory, SshConfigFile, form_host, form_username,
    ssh_config_directory, store::*,
};
use moke_kernel::{
    Kernel,
    control::{Admission, OperationId},
    store::{Block, ReadState, Storage, StoreEdit, StoreStatus},
};
use moke_ssh::keys::storage_id;
use sha2::{Digest, Sha256};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{Mutex, MutexGuard, watch};

mod config;
mod login;
pub mod sessions;
pub use config::ConfigLogin;
pub use login::{Login, Prompt};

pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Default, PartialEq)]
pub struct Directory {
    saved: Groups,
    persistent: std::collections::HashSet<String>,
    configured: Groups,
}
type Groups = std::collections::HashMap<String, (String, moke_domain::RouteHost)>;

impl Directory {
    fn remember(&mut self, h: &RestoreHost) {
        let label = if h.label.is_empty() {
            &h.host
        } else {
            &h.label
        };
        if supported(h) && h.persistence == RestoreSessionPersistence::Tmux {
            self.persistent.insert(h.id.clone());
        } else {
            self.persistent.remove(&h.id);
        }
        self.saved
            .insert(h.id.clone(), (label.clone(), route_host(h)));
    }
    pub fn group(&self, host: &moke_domain::RouteHost) -> (Option<&str>, bool) {
        match self
            .saved
            .get(&host.id)
            .or_else(|| self.configured.get(&host.id))
        {
            Some((label, live)) => (Some(label), live != host),
            None => (None, true),
        }
    }
}

pub struct Catalog {
    directory: watch::Sender<Directory>,
    config: Option<config::Source>,
    changes: watch::Sender<u64>,
    store: Storage,
    root: OperationId,
    // Keep the last read, original record check and submit together. The
    // block adapter also checks for a concurrent write by another process.
    writes: Mutex<u64>,
    // The platform must decline a stale write without triggering automatic
    // retry. Tie the reason to this submission, including late disk replies.
    conflict: std::sync::Mutex<Arc<AtomicBool>>,
}

#[derive(Clone)]
pub struct Host {
    pub card: Value,
    pub target: EffectiveTarget,
    pub lineage: u64,
    pub config: Option<Arc<ConfigLogin>>,
    pub remembered: Option<String>,
}

fn invalid_id() -> std::result::Result<String, Error> {
    Err(Error::Unreadable)
}

fn encoded(record: &Stored<RestoreHost>) -> moke_kernel::store::StoreBytes {
    record.value().to_string().into_bytes().into()
}

fn supported(h: &RestoreHost) -> bool {
    h.host_protocol == RestoreHostProtocol::Ssh
        && h.auth_type == RestoreAuthType::Password
        && !h.use_mosh
        && [
            &h.network_id,
            &h.jump_host_id,
            &h.key_id,
            &h.password,
            &h.private_key_pem,
            &h.passphrase,
            &h.startup_command,
            &h.login_command,
            &h.forward_ports,
        ]
        .iter()
        .all(|s| s.is_empty())
        && h.ssh_config.is_none()
}

fn card(h: &RestoreHost) -> Value {
    // Timestamps change on connection and do not invalidate an open form.
    // Neither secrets nor a digest derived from them belong in a card.
    let mut fields = json!({"source":"saved","id":h.id,"name":h.label,"group":h.group,
        "user":h.username,"address":h.host,"port":h.port,
        "tmux":h.persistence == RestoreSessionPersistence::Tmux,
        "auth":if supported(h) {"password"}else{"unsupported"}});
    fields["revision"] = format!("{:x}", Sha256::digest(fields.to_string())).into();
    fields["last"] = h.last_connected_at.into();
    fields
}

fn selected(mut rows: Vec<Stored<RestoreHost>>, reference: &Value) -> Result<Stored<RestoreHost>> {
    if reference["source"] != "saved" {
        return Err("unsupported");
    }
    let id = reference["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("invalid")?;
    let i = rows
        .iter()
        .position(|h| h.record.id == id)
        .ok_or("missing")?;
    let chosen = rows.swap_remove(i);
    if rows.iter().any(|h| h.record.id == id)
        || card(&chosen.record)["revision"] != reference["revision"]
    {
        return Err("conflict");
    }
    if !supported(&chosen.record) {
        return Err("unsupported");
    }
    Ok(chosen)
}

fn draft(args: &Value, id: String) -> Result<Stored<RestoreHost>> {
    let text = |key: &str| args[key].as_str().unwrap_or("").trim();
    let port = args
        .get("port")
        .map_or(Some(22), Value::as_u64)
        .filter(|p| (1..=65535).contains(p))
        .ok_or("invalid")?;
    if !form_host(text("address"))
        || !form_username(text("user"))
        || ["address", "name", "group", "user"]
            .iter()
            .any(|k| text(k).chars().any(char::is_control))
    {
        return Err("invalid");
    }
    if args.as_object().ok_or("invalid")?.keys().any(|k| {
        !matches!(
            k.as_str(),
            "op" | "source"
                | "id"
                | "revision"
                | "address"
                | "port"
                | "name"
                | "user"
                | "group"
                | "auth"
                | "tmux"
        )
    }) || args.get("auth").is_some_and(|v| v != "password")
    {
        return Err("unsupported");
    }
    let tmux = args
        .get("tmux")
        .map_or(Some(false), Value::as_bool)
        .ok_or("invalid")?;
    Stored::decode(
        json!({"id":id,"label":text("name"),"group":text("group"),"host":text("address"),
        "username":text("user"),"port":port,
        "persistence":if tmux { "TMUX" } else { "NONE" }}),
        storage_id,
        invalid_id,
    )
    .map_err(|_| "invalid")
}

pub struct HostWrite(Arc<AtomicBool>);
impl HostWrite {
    pub fn finish(self, reply: moke_kernel::store::StoreReply) -> moke_kernel::store::StoreReply {
        use moke_kernel::store::StoreReply;
        if matches!(reply, StoreReply::Conflict) {
            self.0.store(true, Ordering::Release);
            StoreReply::Refused
        } else {
            reply
        }
    }
}

impl Catalog {
    pub fn open(kernel: &Kernel) -> Arc<Self> {
        Self::start(kernel, None)
    }
    /// An isolated profile is a complete replacement for the user and system roots.
    pub fn open_with_profile(kernel: &Kernel, test_home: Option<std::path::PathBuf>) -> Arc<Self> {
        Self::start(kernel, Some(config::Source::new(test_home)))
    }
    pub fn config_changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
    fn start(kernel: &Kernel, config: Option<config::Source>) -> Arc<Self> {
        let root = OperationId {
            instance: kernel.port.instance(),
            serial: 1 << 62,
        };
        assert_eq!(kernel.store.open(&kernel.port, root), Admission::Accepted);
        Arc::new(Self {
            store: kernel.store.clone(),
            root,
            writes: Mutex::new(root.serial),
            conflict: Default::default(),
            directory: watch::channel(Directory::default()).0,
            changes: watch::channel(0).0,
            config,
        })
    }
    pub fn directory(&self) -> watch::Receiver<Directory> {
        self.directory.subscribe()
    }
    pub async fn finish(&self) {
        self.store.finish(self.root).await;
    }
    async fn read(&self, name: Block) -> Result<(moke_kernel::store::StoreBytes, u64)> {
        let mut view = self
            .store
            .view(self.root, vec![name], false, true)
            .await
            .ok_or("read")?;
        let b = view.blocks.pop().ok_or("read")?;
        let bytes = match b.state {
            ReadState::Values => b.bytes.ok_or("read")?,
            ReadState::Missing => if name == Block::Trust {
                b"{}".to_vec()
            } else {
                b"[]".to_vec()
            }
            .into(),
            _ => return Err("read"),
        };
        Ok((bytes, view.lineage))
    }
    // A forced refresh can replace the physical version that a pending
    // edit has already checked. Even read-only projections take the guard.
    async fn hosts(&self, _guard: &MutexGuard<'_, u64>) -> Result<(Vec<Stored<RestoreHost>>, u64)> {
        let (bytes, lineage) = self.read(Block::Hosts).await?;
        let records = rows(bytes.as_ref(), storage_id, invalid_id).map_err(|_| "read")?;
        let mut directory = Directory::default();
        for row in &records {
            directory.remember(&row.record)
        }
        self.directory.send_if_modified(|known| {
            if known.saved == directory.saved && known.persistent == directory.persistent {
                return false;
            }
            known.saved = directory.saved;
            known.persistent = directory.persistent;
            true
        });
        Ok((records, lineage))
    }
    /// The caller takes a token before starting a physical host write.
    pub fn host_write(&self) -> HostWrite {
        HostWrite(self.conflict.lock().unwrap().clone())
    }
    async fn submit(&self, next: &mut u64, edit: StoreEdit, cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        *next += 1;
        let id = OperationId {
            serial: *next,
            ..self.root
        };
        let conflict = Arc::new(AtomicBool::new(false));
        *self.conflict.lock().unwrap() = conflict.clone();
        if self.store.submit(self.root, id, edit) != Admission::Accepted {
            return Err("busy");
        }
        let result = self.store.result(self.root, id).await.ok_or("write")?;
        use StoreStatus::*;
        match result.status {
            Saved | Unchanged | AlreadyDone => Ok(()),
            Missing => Err("missing"),
            Conflict => Err("conflict"),
            Cancelled if conflict.load(Ordering::Acquire) => Err("conflict"),
            Invalid => Err("invalid"),
            Unreadable => Err("read"),
            _ => Err("write"),
        }
    }
    pub async fn list(&self) -> Result<Value> {
        let hosts = {
            let guard = self.writes.lock().await;
            self.hosts(&guard).await?.0
        };
        let mut out = json!({"hosts":hosts.iter().map(|h|card(&h.record)).collect::<Vec<_>>() });
        if let Some(source) = &self.config {
            out["config"] = json!([]);
            if let Err(code) = source.list(self, hosts, &mut out).await {
                out["configError"] = code.into();
            }
        }
        Ok(out)
    }
    /// Project a single authorized source against the current saved hosts.
    /// Its file names are metadata only. They are never opened by the catalog.
    pub async fn configured_hosts(
        &self,
        files: Vec<SshConfigFile>,
        context: SshConfigContext,
        system_directory: String,
    ) -> Result<SshConfigDirectory> {
        let saved = {
            let guard = self.writes.lock().await;
            self.hosts(&guard).await?.0
        };
        tokio::task::spawn_blocking(move || {
            ssh_config_directory(&files, &context, &system_directory, &saved)
        })
        .await
        .map_err(|_| "read")?
        .map_err(|_| "too_large")
    }

    pub async fn resolve(&self, reference: &Value) -> Result<Host> {
        if reference["source"] == "config" {
            let source = self.config.as_ref().ok_or("unsupported")?;
            let (saved, lineage) = {
                let guard = self.writes.lock().await;
                self.hosts(&guard).await?
            };
            return source.resolve(saved, lineage, reference).await;
        }
        let guard = self.writes.lock().await;
        self.resolve_locked(&guard, reference).await
    }
    /// An existing connection remains bound to the actual route. A new
    /// open or an edit must still match the entire card revision.
    pub async fn reconnect(&self, previous: &Host) -> Result<Host> {
        if previous.card["tmux"] != true || previous.config.is_some() {
            return self.resolve(&previous.card).await;
        }
        let guard = self.writes.lock().await;
        self.reconnect_locked(&guard, previous).await
    }
    async fn reconnect_locked(&self, guard: &MutexGuard<'_, u64>, previous: &Host) -> Result<Host> {
        if previous.card["tmux"] != true || previous.config.is_some() {
            return self.resolve_locked(guard, &previous.card).await;
        }
        let (hosts, lineage) = self.hosts(guard).await?;
        let mut rows = hosts
            .into_iter()
            .filter(|r| r.record.id == previous.target.host.id);
        let row = rows.next().ok_or("missing")?.record;
        if rows.next().is_some()
            || !supported(&row)
            || row.persistence != RestoreSessionPersistence::Tmux
            || route_host(&row) != previous.target.host
            || previous.target.jump.is_some()
            || previous.target.network.is_some()
        {
            return Err("conflict");
        }
        Self::saved(row, lineage)
    }
    async fn resolve_locked(&self, guard: &MutexGuard<'_, u64>, reference: &Value) -> Result<Host> {
        let (hosts, lineage) = self.hosts(guard).await?;
        Self::saved(selected(hosts, reference)?.record, lineage)
    }
    fn saved(h: RestoreHost, lineage: u64) -> Result<Host> {
        if !form_host(&h.host) || !form_username(&h.username) || !(1..=65535).contains(&h.port) {
            return Err("invalid");
        }
        Ok(Host {
            card: card(&h),
            config: None,
            remembered: (h.persistence == RestoreSessionPersistence::Tmux
                && !h.tmux_session_name.is_empty()
                && h.tmux_target_stamp
                    == moke_domain::tmux_target_stamp(&route_host(&h), None, None))
            .then(|| h.tmux_session_name.clone()),
            target: EffectiveTarget {
                host: route_host(&h),
                jump: None,
                network: None,
            },
            lineage,
        })
    }
    pub async fn save(&self, args: &Value, cancel: &AtomicBool) -> Result<Value> {
        let mut next = self.writes.lock().await;
        let (id, base) = if args.get("id").is_some() {
            let existing = selected(self.hosts(&next).await?.0, args)?;
            if existing.record.persistence == RestoreSessionPersistence::Tmux
                && args.get("tmux").is_none()
            {
                return Err("unsupported");
            }
            (existing.record.id.clone(), Some(encoded(&existing)))
        } else {
            if args.get("revision").is_some() || args.get("source").is_some_and(|v| v != "saved") {
                return Err("invalid");
            }
            (
                crate::windows::storage::new_id().map_err(|_| "write")?,
                None,
            )
        };
        let entry = draft(args, id)?;
        let edit = StoreEdit::HostPut {
            entry: encoded(&entry),
            editing: base.is_some(),
            base,
        };
        self.submit(&mut next, edit, cancel).await?;
        self.directory.send_modify(|d| d.remember(&entry.record));
        Ok(card(&entry.record))
    }
    pub async fn delete(&self, reference: &Value, cancel: &AtomicBool) -> Result<()> {
        let mut next = self.writes.lock().await;
        let row = selected(self.hosts(&next).await?.0, reference)?;
        self.submit(
            &mut next,
            StoreEdit::HostDelete {
                id: row.record.id.clone(),
            },
            cancel,
        )
        .await?;
        self.directory.send_modify(|d| {
            d.saved.remove(&row.record.id);
            d.persistent.remove(&row.record.id);
        });
        Ok(())
    }
    pub async fn touch(&self, reference: &Value) -> Result<()> {
        if reference["source"] != "saved" {
            return Err("unsupported");
        }
        let mut next = self.writes.lock().await;
        let host = self.resolve_locked(&next, reference).await?;
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "write")?
            .as_millis() as i64;
        self.submit(
            &mut next,
            StoreEdit::HostTouch {
                id: host.target.host.id,
                at,
            },
            &AtomicBool::new(false),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persistence_is_part_of_the_card_revision_but_memory_is_private() {
        let mut fields = json!({"name":"box","user":"user","address":"node"});
        let plain = draft(&fields, "id".into()).unwrap();
        fields["tmux"] = true.into();
        let mut enabled = draft(&fields, "id".into()).unwrap();
        let host = card(&enabled.record);
        assert_eq!(host["tmux"], true);
        assert!(matches!(selected(vec![plain], &host), Err("conflict")));
        enabled.record.tmux_session_name = "private".into();
        enabled.record.tmux_target_stamp = "target".into();
        assert_eq!(card(&enabled.record), host);
        fields["tmux"] = "yes".into();
        assert!(matches!(draft(&fields, "id".into()), Err("invalid")));
    }

    #[test]
    fn a_card_cannot_be_reused_after_an_edit() {
        let fields = json!({"name":"a","user":"person","address":"first"});
        let mut row = draft(&fields, "id".into()).unwrap();
        let saved = card(&row.record);
        let frozen = route_host(&row.record);
        let mut directory = Directory::default();
        directory.remember(&row.record);
        assert_eq!(directory.group(&frozen), (Some("a"), false));
        row.record.last_connected_at = 123;
        assert!(selected(vec![row.clone()], &saved).is_ok());
        row.record.label = "new name".into();
        directory.remember(&row.record);
        assert_eq!(directory.group(&frozen), (Some("new name"), false));
        row.record.host = "second".into();
        directory.remember(&row.record);
        assert_eq!(directory.group(&frozen), (Some("new name"), true));
        assert!(matches!(
            selected(vec![row.clone()], &saved),
            Err("conflict")
        ));
        row.record.network_id = "other".into();
        assert!(matches!(
            selected(vec![row.clone()], &card(&row.record)),
            Err("unsupported")
        ));
    }

    #[test]
    fn refreshing_the_host_snapshot_waits_for_the_commit() {
        use std::task::{Context, Waker};
        // An unbound store rejects reads synchronously. If a refresh ever gets
        // through the held edit guard it therefore completes on the first poll.
        let catalog = Catalog {
            store: Storage::default(),
            root: OperationId {
                instance: 1,
                serial: 1,
            },
            writes: Mutex::new(1),
            conflict: Default::default(),
            directory: watch::channel(Directory::default()).0,
            changes: watch::channel(0).0,
            config: None,
        };
        let reference = json!({"source":"saved","id":"sample"});
        let mut cx = Context::from_waker(Waker::noop());
        let lock = catalog.writes.try_lock().unwrap();
        let mut list = std::pin::pin!(catalog.list());
        let mut resolve = std::pin::pin!(catalog.resolve(&reference));
        assert!(list.as_mut().poll(&mut cx).is_pending());
        assert!(resolve.as_mut().poll(&mut cx).is_pending());
        drop(lock);
        assert!(list.as_mut().poll(&mut cx).is_ready());
        assert!(resolve.as_mut().poll(&mut cx).is_ready());
    }

    #[test]
    fn directory_uses_the_saved_snapshot_without_importing_anything() {
        use moke_kernel::{
            control::Notice,
            platform::{HostAnswer, HostRequest},
            store::{StoreCall, StoreReply},
        };
        let kernel = Kernel::new();
        let catalog = Catalog::open(&kernel);
        let port = &kernel.port;
        kernel.handle().block_on(async {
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
                        let reply = match call {
                            StoreCall::Read {
                                name: Block::Hosts, ..
                            } => StoreReply::Present {
                                version: 2,
                                bytes: json!([{"id":"saved","host":"first","username":"demo"}])
                                    .to_string()
                                    .into_bytes()
                                    .into(),
                            },
                            StoreCall::Seal { .. } => StoreReply::Sealed,
                            _ => panic!("listing must not write or access another block"),
                        };
                        port.host_answer(id, HostAnswer::Storage { reply })
                            .await
                            .unwrap();
                    }
                }
            };
            let read = async {
                let files = vec![SshConfigFile {
                    name: r"C:\Desk\.ssh\config".into(),
                    content: b"Host first\nHost other\n".to_vec(),
                }];
                let context = SshConfigContext {
                    username: "demo".into(),
                    ..Default::default()
                };
                let result = catalog
                    .configured_hosts(files, context, r"C:\Site\ssh".into())
                    .await
                    .unwrap();
                assert_eq!(result.represented[0].0, "saved");
                assert_eq!(result.groups[0].1[0].names, ["other"]);
                catalog.finish().await;
            };
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::select! {_=serve=>unreachable!(),_=read=>()}
            })
            .await
            .unwrap()
        });
    }
}
