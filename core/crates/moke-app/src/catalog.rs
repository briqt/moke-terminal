// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saved terminal destinations. A card, edit and reconnect all refer to the
//! record the user saw, never a fresh lookup by display name.
use moke_domain::{
    EffectiveTarget, SshConfigContext, SshConfigDirectory, SshConfigFile, form_host, form_username,
    ssh_config_directory, store::*,
};
use moke_kernel::{
    Kernel,
    control::{Admission, OperationId},
    port::Port,
    store::{Block, ReadState, Storage, StoreEdit, StoreResult, StoreStatus},
};
use moke_ssh::keys::storage_id;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{Mutex, MutexGuard, Semaphore, watch};

// Keep the codes used by each classifier and the list for native hosts together.
macro_rules! failure_codes {
    ($name:ident, $codes:ident; $($variant:ident => $code:literal,)+) => {
        #[derive(Clone, Copy)]
        pub(super) enum $name { $($variant,)+ }
        impl $name {
            pub(super) fn code(self) -> &'static str {
                match self { $(Self::$variant => $code,)+ }
            }
        }
        pub const $codes: &[&str] = &[$($code,)+];
    };
}

mod commands;
mod presentation;
pub use presentation::Retry;
pub mod config;
pub mod defaults;
mod import;
mod keys;
mod login;
mod networks;
pub(crate) use networks::DEFAULT_CONTROL;
mod saved;
mod transport;
pub mod upload;
use saved::*;
pub use transport::mosh_wait;
pub mod sessions;
pub type InputText = zeroize::Zeroizing<String>;
pub use config::ConfigLogin;

pub use keys::{KeyInput, LIMIT as KEY_LIMIT};
pub use login::{LOGIN_FAILURES, Login, Prompt};

pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, PartialEq)]
struct Saved {
    group: (String, moke_domain::RouteHost),
    auth: &'static str,
    launch: Value,
}

#[derive(Clone, Default, PartialEq)]
pub struct Directory {
    saved: HashMap<String, Saved>,
    saved_loaded: bool,
    networks: Option<Vec<moke_domain::RouteNetwork>>,
    epochs: HashMap<String, u64>,
    keys: Option<Vec<moke_domain::RouteKey>>,
    config_routes: Option<HashMap<String, config::EntryRoute>>,
    pin_edits: HashMap<String, u64>,
    configured: Groups,
}
type Groups = HashMap<String, (String, moke_domain::RouteHost)>;

impl Directory {
    fn remember(&mut self, row: &Row) {
        let h = &row.record;
        let label = if h.label.is_empty() {
            &h.host
        } else {
            &h.label
        };
        let mut launch = json!({});
        launch_fields(&mut launch, h);
        self.saved.insert(
            h.id.clone(),
            Saved {
                group: (label.clone(), route_host(h)),
                auth: auth(row),
                launch,
            },
        );
    }
    fn known(&self, id: &str) -> Option<&(String, moke_domain::RouteHost)> {
        self.saved
            .get(id)
            .map(|s| &s.group)
            .or_else(|| self.configured.get(id))
    }
    pub fn label(&self, id: &str) -> Option<&str> {
        self.known(id).map(|(label, _)| label.as_str())
    }
    pub fn group(&self, host: &moke_domain::RouteHost) -> (Option<&str>, bool) {
        match self.known(&host.id) {
            Some((label, live)) => (Some(label), live != host),
            None => (None, true),
        }
    }
}

/// A host adapter may keep its own handle to the same catalog.
pub trait CatalogOwner {
    fn catalog(self: Arc<Self>) -> Arc<Catalog>;
}

impl CatalogOwner for Catalog {
    fn catalog(self: Arc<Self>) -> Arc<Catalog> {
        self
    }
}

pub struct Catalog {
    chinese: AtomicBool,
    // Per-process change tokens, never the passwords or a persistent digest.
    rejected_passwords: std::sync::Mutex<std::collections::HashMap<String, u64>>,
    // How often this process has replaced or cleared the password of a host.
    password_edits: std::sync::Mutex<std::collections::HashMap<String, u64>>,
    directory: watch::Sender<Directory>,
    comparisons: watch::Sender<()>,
    config: Option<Arc<dyn config::Source>>,
    agent: fn() -> moke_ssh::Agent,
    changes: watch::Sender<u64>,
    store: Storage,
    port: Port,
    root: OperationId,
    // Keep the last read, original record check and submit together. The
    // block adapter also checks for a concurrent write by another process.
    writes: Mutex<u64>,
    uploads: upload::ByNetwork,
    // The platform must decline a stale write without triggering automatic
    // retry. Tie the reason to this submission, including late disk replies.
    conflict: std::sync::Mutex<Arc<AtomicBool>>,
}

#[derive(Clone)]
pub struct Host {
    pub(crate) restoring: bool,
    pub card: Value,
    pub target: EffectiveTarget,
    pub epoch: u64,
    pub lineage: u64,
    pub config: Option<Arc<ConfigLogin>>,
    pub remembered: Option<String>,
}

fn invalid_id() -> std::result::Result<String, Error> {
    Err(Error::Unreadable)
}

fn encoded<T: Record>(record: &Stored<T>) -> moke_kernel::store::StoreBytes {
    json_bytes(record.value()).into()
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn written(status: StoreStatus) -> Result<()> {
    use StoreStatus::*;
    match status {
        Saved | Unchanged | AlreadyDone => Ok(()),
        Missing => Err("missing"),
        Conflict => Err("conflict"),
        Invalid => Err("invalid"),
        DuplicateName => Err("keyExists"),
        Busy => Err("busy"),
        Unreadable => Err("read"),
        _ => Err("write"),
    }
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
    pub fn set_chinese(&self, chinese: bool) {
        self.chinese.store(chinese, Ordering::Relaxed);
    }
    #[cfg(test)]
    pub(crate) fn open(kernel: &Kernel) -> Arc<Self> {
        Self::start(kernel, None, || moke_ssh::Agent::Disabled)
    }
    /// A wakeup only. Each window reads the current comparison when it publishes.
    pub fn comparison_changes(&self) -> watch::Receiver<()> {
        self.comparisons.subscribe()
    }
    pub fn config_changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
    pub fn start(
        kernel: &Kernel,
        config: Option<Arc<dyn config::Source>>,
        agent: fn() -> moke_ssh::Agent,
    ) -> Arc<Self> {
        let root = OperationId {
            instance: kernel.port.instance(),
            serial: 1 << 62,
        };
        assert_eq!(kernel.store.open(&kernel.port, root), Admission::Accepted);
        Arc::new(Self {
            store: kernel.store.clone(),
            port: kernel.port.clone(),
            root,
            chinese: AtomicBool::new(false),
            writes: Mutex::new(root.serial),
            uploads: Default::default(),
            conflict: Default::default(),
            rejected_passwords: Default::default(),
            password_edits: Default::default(),
            directory: watch::channel(Directory::default()).0,
            comparisons: watch::channel(()).0,
            changes: watch::channel(0).0,
            config,
            agent,
        })
    }
    /// Admission stamps for work using this profile share its network fence.
    pub fn store_binding(&self) -> OperationId {
        self.root
    }

    pub async fn backup_settings(&self) -> Option<moke_kernel::store::BlockView> {
        self.store
            .view(self.root, vec![Block::Sync], true, true)
            .await?
            .blocks
            .pop()
    }

    /// Allocate under the ordinary admission lock, but never keep a catalog
    /// writer waiting behind the network or the password derivation.
    pub async fn backup(
        &self,
        command: moke_kernel::store::BackupCommand,
        cancel: &AtomicBool,
    ) -> Result<StoreResult> {
        use moke_kernel::store::BackupCommand::*;
        let interruptible = matches!(
            command,
            Configure { .. }
                | Upload
                | Download { .. }
                | List
                | Open { .. }
                | Export { .. }
                | Preview { .. }
        );
        let id = {
            let mut next = self.writes.lock().await;
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled");
            }
            *next += 1;
            let id = OperationId {
                serial: *next,
                ..self.root
            };
            if self.store.backup(self.root, id, command) != Admission::Accepted {
                return Err("busy");
            }
            id
        };
        let result = self.store.result(self.root, id);
        tokio::pin!(result);
        let mut watching = interruptible;
        loop {
            tokio::select! {
                r = &mut result => return r.ok_or("unconfirmed"),
                _ = tokio::time::sleep(std::time::Duration::from_millis(40)), if watching => {
                    if cancel.load(Ordering::Acquire) {
                        self.store.cancel(self.root, id);
                        watching = false;
                    }
                }
            }
        }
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
    /// The fingerprints that are kept, by the names they are kept under.
    #[cfg(test)]
    pub(crate) async fn pins(&self) -> Value {
        parse(self.read(Block::Trust).await.unwrap().0.as_ref()).unwrap()
    }
    // A forced refresh can replace the physical version that a pending
    // edit has already checked. Even read-only projections take the guard.
    async fn hosts(&self, _guard: &MutexGuard<'_, u64>) -> Result<(Vec<Stored<RestoreHost>>, u64)> {
        let (bytes, lineage) = self.read(Block::Hosts).await?;
        let records =
            rows::<RestoreHost>(bytes.as_ref(), storage_id, invalid_id).map_err(|_| "read")?;
        {
            let mut rejected = self.rejected_passwords.lock().unwrap();
            if !rejected.is_empty() {
                let hasher = rejected.hasher().clone();
                rejected.retain(|id, tag| {
                    records.iter().any(|row| {
                        use std::hash::BuildHasher;
                        &row.record.id == id
                            && !row.record.password.is_empty()
                            && hasher.hash_one(&row.record.password) == *tag
                    })
                });
            }
        }
        let mut directory = Directory::default();
        for row in &records {
            directory.remember(row)
        }
        self.directory.send_if_modified(|known| {
            if known.saved_loaded && known.saved == directory.saved {
                return false;
            }
            known.saved_loaded = true;
            known.saved = directory.saved;
            true
        });
        Ok((records, lineage))
    }
    /// Preserve a physical version conflict even when the kernel cannot retry the edit.
    pub fn host_write(&self) -> HostWrite {
        HostWrite(self.conflict.lock().unwrap().clone())
    }
    async fn submit_status(
        &self,
        next: &mut u64,
        edit: StoreEdit,
        cancel: &AtomicBool,
    ) -> Result<StoreStatus> {
        let pin = match &edit {
            StoreEdit::TrustSet { key, .. } => Some(key.clone()),
            _ => None,
        };
        let done = self.submit_with(next, cancel, |id| self.store.submit(self.root, id, edit));
        let status = done.await?.status;
        if status == StoreStatus::Saved
            && let Some(key) = pin
        {
            self.directory.send_modify(|d| {
                d.pin_edits.insert(key, *next);
            });
        }
        Ok(status)
    }
    async fn submit_with(
        &self,
        next: &mut u64,
        cancel: &AtomicBool,
        send: impl FnOnce(OperationId) -> Admission,
    ) -> Result<StoreResult> {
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
        if send(id) != Admission::Accepted {
            return Err("busy");
        }
        let result = self.store.result(self.root, id).await.ok_or("write")?;
        if result.status == StoreStatus::Cancelled && conflict.load(Ordering::Acquire) {
            // The adapter compared physical versions after the kernel had
            // consumed any handshake proof. A second write is not authorized.
            return Err("conflict");
        }
        Ok(result)
    }
    async fn submit(&self, next: &mut u64, edit: StoreEdit, cancel: &AtomicBool) -> Result<()> {
        written(self.submit_status(next, edit, cancel).await?)
    }
    pub async fn list(&self) -> Result<Value> {
        self.list_sources(true).await
    }
    pub(crate) async fn list_sources(&self, include_config: bool) -> Result<Value> {
        let hosts = {
            let guard = self.writes.lock().await;
            self.hosts(&guard).await?.0
        };
        // A refresh can introduce a network absent from the open picker.
        // Resolve its display name from the same snapshot as the password route.
        let (entries, _) = self.networks().await.unwrap_or_default();
        let networks = entries
            .iter()
            .map(|n| route_network(&n.record))
            .collect::<Vec<_>>();
        let listed = hosts.iter().map(|h| {
            let mut card = listed(h, &hosts, &networks);
            if !h.record.network_id.is_empty()
                && let Some(network) = entries.iter().find(|n| n.record.id == h.record.network_id)
            {
                card["networkName"] = network.record.name.clone().into();
            }
            card
        });
        let mut out = json!({"hosts":listed.collect::<Vec<_>>()});
        if include_config && let Some(source) = &self.config {
            out["config"] = json!([]);
            if let Err(code) = source.list(hosts, &mut out, config::Listing(self)).await {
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
            let (card, target, config) = source.resolve(saved, reference).await?;
            return Ok(Host {
                restoring: false,
                remembered: None,
                card,
                target,
                epoch: 0,
                lineage,
                config: Some(Arc::new(config)),
            });
        }
        let guard = self.writes.lock().await;
        self.saved(&guard, reference, None).await
    }
    /// An explicit restart must still match the commands the user saw.
    pub async fn reconnect(&self, previous: &Host) -> Result<Host> {
        let host = self.revalidate(previous).await?;
        previous.check_launch(&host.card)?;
        Ok(host)
    }

    /// Live sessions keep their original launch settings. Only the connection
    /// target and credentials determine whether a session remains authorized.
    async fn revalidate(&self, previous: &Host) -> Result<Host> {
        if previous.config.is_some() {
            let mut host = self.resolve(&previous.card).await?;
            host.restoring = previous.restoring;
            return Ok(host);
        }
        let guard = self.writes.lock().await;
        self.revalidate_locked(&guard, previous).await
    }
    async fn revalidate_locked(
        &self,
        guard: &MutexGuard<'_, u64>,
        previous: &Host,
    ) -> Result<Host> {
        self.saved(guard, &previous.card, Some(previous)).await
    }
    pub async fn save(&self, args: &Value, cancel: &AtomicBool) -> Result<Value> {
        self.save_with(args, None, cancel).await
    }
    /// A password replaces the saved one and an empty one clears it. `None`
    /// leaves it as it is, unless the edit leads to another host.
    pub async fn save_with(
        &self,
        args: &Value,
        password: Option<InputText>,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        let mut next = self.writes.lock().await;
        let (rows, _) = self.hosts(&next).await?;
        let (id, base) = if args.get("id").is_some() {
            let existing = selected(&rows, args)?;
            if existing.record.persistence == RestoreSessionPersistence::Tmux
                && args.get("tmux").is_none()
            {
                return Err("unsupported");
            }
            (existing.record.id.clone(), Some(existing))
        } else {
            if args.get("revision").is_some() || args.get("source").is_some_and(|v| v != "saved") {
                return Err("invalid");
            }
            (crate::new_id().map_err(|_| "write")?, None)
        };
        let mut entry = draft(args, id.clone(), base)?;
        self.validate_refs(&next, &entry, &rows, args).await?;
        if let Some(password) = password {
            if auth(&entry) != "password" {
                return Err("invalid");
            }
            bind_password(&mut entry, &rows, &self.routes().await, &password);
            self.password_edited(&id);
        } else if base.is_some_and(|base| base.record.password != entry.record.password) {
            self.password_edited(&id);
        }
        if entry.record.password.is_empty() {
            entry.extra.remove(PASSWORD_ROUTE);
        }
        let edit = StoreEdit::HostPut {
            entry: encoded(&entry),
            editing: base.is_some(),
            base: base.map(encoded),
        };
        self.submit(&mut next, edit, cancel).await?;
        self.directory.send_modify(|d| d.remember(&entry));
        Ok(listed(&entry, &rows, &self.routes().await))
    }
    /// Saves the passwords of a login that has succeeded, each of them only if
    /// the server accepted it and the saved one is still what it was when the
    /// login asked. `commit` hands them over once nothing else is to be waited
    /// for, and nothing if the login has ended by then. Returns the hops whose
    /// password was not saved, true for the jump host.
    async fn save_passwords(
        &self,
        host: &Host,
        hops: &[(bool, Version)],
        commit: impl FnOnce() -> Option<Vec<login::Keep>>,
    ) -> Vec<bool> {
        let mut next = self.writes.lock().await;
        let current = async {
            self.revalidate_locked(&next, host).await?;
            Ok::<_, &str>((self.hosts(&next).await?.0, self.routes().await))
        };
        let current = current.await;
        let entry = |jump: bool| {
            let (rows, _) = current.as_ref().ok()?;
            let hop = if jump {
                host.target.jump.as_ref()?
            } else {
                &host.target.host
            };
            find(rows, &hop.id).ok()
        };
        let unchanged: Vec<_> = hops
            .iter()
            .filter(|(jump, version)| {
                entry(*jump)
                    .is_some_and(|row| auth(row) == "password" && self.version(row) == *version)
            })
            .map(|(jump, _)| *jump)
            .collect();
        let mut unsaved = Vec::new();
        for keep in commit().unwrap_or_default() {
            let row = entry(keep.jump).filter(|_| keep.accepted && unchanged.contains(&keep.jump));
            let (Some(row), Ok((rows, networks))) = (row, &current) else {
                unsaved.push(keep.jump);
                continue;
            };
            let mut entry = row.clone();
            bind_password(&mut entry, rows, networks, &keep.password);
            self.password_edited(&row.record.id);
            let edit = StoreEdit::HostPut {
                entry: encoded(&entry),
                editing: true,
                base: Some(encoded(row)),
            };
            // Past the commit there is no way back.
            let never = AtomicBool::new(false);
            if self.submit(&mut next, edit, &never).await.is_err() {
                unsaved.push(keep.jump);
            }
        }
        unsaved
    }
    fn password_edited(&self, id: &str) {
        let mut edits = self.password_edits.lock().unwrap();
        *edits.entry(id.to_owned()).or_default() += 1;
    }
    /// What tells whether the saved password of `row` has changed.
    fn version(&self, row: &Row) -> Version {
        use std::hash::BuildHasher;
        let tag = {
            let rejected = self.rejected_passwords.lock().unwrap();
            let route = row.extra.get(PASSWORD_ROUTE).and_then(Value::as_str);
            rejected.hasher().hash_one((&row.record.password, route))
        };
        let edits = self.password_edits.lock().unwrap();
        Version {
            tag,
            edits: edits.get(&row.record.id).copied().unwrap_or_default(),
        }
    }
    pub async fn duplicate(&self, reference: &Value, cancel: &AtomicBool) -> Result<()> {
        let mut next = self.writes.lock().await;
        let (rows, _) = self.hosts(&next).await?;
        let source = selected(&rows, reference)?;
        let suffix = if self.chinese.load(Ordering::Relaxed) {
            "副本"
        } else {
            "copy"
        };
        let edit = StoreEdit::HostDuplicate {
            source: source.record.id.clone(),
            id: crate::new_id().map_err(|_| "write")?,
            suffix: suffix.into(),
        };
        self.submit(&mut next, edit, cancel).await
    }

    pub async fn delete(&self, reference: &Value, cancel: &AtomicBool) -> Result<()> {
        let mut next = self.writes.lock().await;
        let (rows, _) = self.hosts(&next).await?;
        let row = selected(&rows, reference)?;
        self.password_edited(&row.record.id);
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
        });
        Ok(())
    }
    pub async fn touch(&self, reference: &Value) -> Result<()> {
        if reference["source"] != "saved" {
            return Err("unsupported");
        }
        let mut next = self.writes.lock().await;
        let host = self.saved(&next, reference, None).await?;
        let at = now();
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
        let plain = draft(&fields, "id".into(), None).unwrap();
        fields["tmux"] = true.into();
        let mut enabled = draft(&fields, "id".into(), None).unwrap();
        let host = card(&enabled, &[]);
        assert_eq!(host["tmux"], true);
        assert!(matches!(selected(&[plain], &host), Err("conflict")));
        enabled.record.tmux_session_name = "private".into();
        enabled.record.tmux_target_stamp = "target".into();
        assert_eq!(card(&enabled, &[]), host);
        fields["tmux"] = "yes".into();
        assert!(matches!(draft(&fields, "id".into(), None), Err("invalid")));
    }

    #[test]
    fn a_host_that_is_not_saved_names_the_field() {
        let fields = json!({"name":"box","user":"user","address":"node","port":22});
        for (key, wrong) in [
            ("address", json!("bad/host")),
            ("address", json!(" ")),
            ("address", json!("no\u{7}de")),
            ("port", json!(0)),
            ("port", json!(65536)),
            ("port", Value::Null),
            ("user", json!("")),
            ("user", json!("a\u{7}b")),
        ] {
            let mut fields = fields.clone();
            fields[key] = wrong;
            assert_eq!(
                draft(&fields, "id".into(), None).err(),
                Some(key),
                "{fields}"
            );
        }
        let telnet = json!({"protocol":"telnet","address":"node"});
        assert!(draft(&telnet, "id".into(), None).is_ok(), "it has no user");
    }

    #[test]
    fn a_card_cannot_be_reused_after_an_edit() {
        let fields = json!({"name":"a","user":"person","address":"first"});
        let mut row = draft(&fields, "id".into(), None).unwrap();
        let saved = card(&row, &[]);
        let frozen = route_host(&row.record);
        let mut directory = Directory::default();
        directory.remember(&row);
        assert_eq!(directory.group(&frozen), (Some("a"), false));
        row.record.last_connected_at = 123;
        assert!(selected(std::slice::from_ref(&row), &saved).is_ok());
        row.record.label = "new name".into();
        directory.remember(&row);
        assert_eq!(directory.group(&frozen), (Some("new name"), false));
        row.record.host = "second".into();
        directory.remember(&row);
        assert_eq!(directory.group(&frozen), (Some("new name"), true));
        assert!(matches!(
            selected(std::slice::from_ref(&row), &saved),
            Err("conflict")
        ));
        let old = card(&row, &[]);
        row.record.network_id = "other".into();
        assert!(matches!(
            selected(std::slice::from_ref(&row), &old),
            Err("conflict")
        ));
        assert!(selected(std::slice::from_ref(&row), &card(&row, &[])).is_ok());
    }

    #[test]
    fn refreshing_the_host_snapshot_waits_for_the_commit() {
        use std::task::{Context, Waker};
        // An unbound store rejects reads synchronously. If a refresh ever gets
        // through the held edit guard it therefore completes on the first poll.
        let catalog = Catalog {
            chinese: AtomicBool::new(false),
            store: Storage::default(),
            port: Kernel::new().port.clone(),
            root: OperationId {
                instance: 1,
                serial: 1,
            },
            writes: Mutex::new(1),
            uploads: Default::default(),
            conflict: Default::default(),
            rejected_passwords: Default::default(),
            password_edits: Default::default(),
            directory: watch::channel(Directory::default()).0,
            comparisons: watch::channel(()).0,
            changes: watch::channel(0).0,
            agent: || moke_ssh::Agent::Disabled,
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

#[cfg(test)]
mod failure_tests;
#[cfg(test)]
mod password_tests;
#[cfg(test)]
mod prompt_tests;
