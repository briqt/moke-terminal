// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The kernel is the only queue, checkpoint writer and owner of file data.
//! The panel supplies just the routing and user decisions for each task.
pub mod folders;
use super::{Binding, Browser, Decision, Directory, Identity, Key, Link, Question, Scope};
use moke_domain::{
    CheckpointState as State, EffectiveTarget, EntryKind, TransferDestination, entry_kind, files,
    join_remote_path, remote_parent, split::PaneId, transfer_destination, valid_entry_name,
};
use moke_kernel::{
    control::OperationId,
    files::{
        Registry, page,
        queue::{Command, Failure, Hold, Leftover, Row, Storage, TransferStatus},
        registry::Refusal,
        remote::Channel,
        transfer::{TransferCall, stamp},
    },
    platform::HostAnswer,
};
use moke_ssh::{HostKeys, SftpAttrs};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    time::Duration,
};

/// Supplied anew by the session owner at admission, retry and every host call.
#[derive(Clone, Debug)]
pub struct Connection {
    pub pane: PaneId,
    pub link: Link,
    pub server: HostKeys,
    pub target: EffectiveTarget,
    pub label: String,
    pub binding: OperationId,
    pub epoch: u64,
}

impl Connection {
    fn ready(&self) -> Result<OperationId, &'static str> {
        if self.target.host.telnet {
            return Err("files.telnet");
        }
        match self.link {
            Link::Login => Err("files.signIn"),
            Link::Disconnected => Err("files.disconnected"),
            Link::Ready(id) if self.server.complete(self.target.jump.is_some()) => Ok(id),
            Link::Ready(_) => Err("files.serverChanged"),
        }
    }

    fn destination(&self) -> TransferDestination {
        transfer_destination(
            self.target.host.endpoint.clone(),
            self.target.jump.as_ref().map(|j| j.endpoint.clone()),
            self.target.network.as_ref(),
        )
    }

    pub fn listed<D: Clone + Eq, I: Clone + Eq>(
        &self,
        browser: &Browser<D, I>,
        scope: Scope,
    ) -> Result<page::Directory, &'static str> {
        self.ready()?;
        let Some(Directory::Remote { directory, server }) = browser.directory(scope) else {
            return Err("files.stale");
        };
        if !server.same_servers(&self.server) {
            return Err("files.serverChanged");
        }
        if scope.pane != self.pane
            || !browser.can_transfer(scope)
            || !matches!(browser.binding(scope.pane),Some(Binding::Remote{host,link}) if host==&self.target.host.id && link==&self.link)
        {
            return Err("files.stale");
        }
        Ok(directory.clone())
    }

    fn row(&self, id: String, name: String, path: String, created: i64) -> Row {
        Row {
            id,
            host: self.target.host.id.clone(),
            label: self.label.clone(),
            name,
            path,
            created,
            server: Some(self.server.clone()),
            destination: Some(self.destination()),
            upload: false,
            uri: String::new(),
            tree: String::new(),
            actual_tree: None,
            total: None,
            done: 0,
            state: State::Queued,
            error: None,
            size: None,
            modified: None,
            verified: Some(false),
            uid: None,
            gid: None,
            append: true,
            folder: None,
            restart: None,
            saved_as: None,
            left: None,
        }
    }
}

#[derive(Debug)]
pub struct Upload {
    pub folder: bool,
    pub id: String,
    pub name: String,
    /// Native source reference, never the display label.
    pub uri: String,
}

pub struct Download {
    pub id: String,
    pub name: Key,
    /// Empty for the system download folder. Otherwise this is the grant
    /// returned by the native save panel, including its overwrite decision.
    pub tree: String,
}

pub struct Uploads {
    scope: Scope,
    connection: Connection,
    directory: page::Directory,
    files: Vec<Upload>,
    occupied: HashMap<String, SftpAttrs>,
    listed_at: page::Directory,
    child_names: Option<HashSet<String>>,
    inspected: bool,
}

impl Uploads {
    /// For a drop on a directory row, use the directory the host resolved
    /// on the listed server, and check the row before using that resolution.
    pub fn prepare<D: Clone + Eq, I: Clone + Eq>(
        browser: &Browser<D, I>,
        scope: Scope,
        connection: Connection,
        into: Option<(&Key, page::Listing)>,
        files: Vec<Upload>,
    ) -> Result<Self, &'static str> {
        let mut directory = connection.listed(browser, scope)?;
        if browser.visible() != Some(scope) {
            return Err("files.stale");
        }
        let listed_at = directory.clone();
        let mut child_names = None;
        if let Some((key, child)) = into {
            if !child.server.same_servers(&connection.server) {
                return Err("files.serverChanged");
            }
            let item = browser.item(scope, key)?;
            if item.kind != EntryKind::Directory
                || child.directory.path
                    != join_remote_path(&directory.path, key.to_str().ok_or("files.invalidName")?)
            {
                return Err("files.stale");
            }
            directory = child.directory;
            child_names = Some(child.entries.into_iter().map(|e| e.name).collect());
        }
        let mut names = HashSet::new();
        for file in &files {
            if file.uri.is_empty() || !valid_entry_name(&file.name) {
                return Err("files.invalidName");
            }
            if !names.insert(file.name.as_str()) {
                return Err("files.exists");
            }
        }
        Ok(Self {
            scope,
            connection,
            directory,
            files,
            occupied: HashMap::new(),
            child_names,
            listed_at,
            inspected: false,
        })
    }
    /// Each inspection must be answered, including a proven absence. A
    /// refused lookup cannot authorize a write.
    pub fn inspections(&self) -> (&page::Directory, &HostKeys, impl Iterator<Item = &str>) {
        (
            &self.directory,
            &self.connection.server,
            self.files.iter().map(|f| f.name.as_str()),
        )
    }
    pub fn inspected(
        &mut self,
        items: HashMap<String, Option<SftpAttrs>>,
    ) -> Result<Option<Question>, &'static str> {
        if self.inspected {
            return Err("files.stale");
        }
        if items.len() != self.files.len()
            || self.files.iter().any(|f| !items.contains_key(&f.name))
        {
            return Err("files.stale");
        }
        let mut first = vec![];
        let folders = self.files.iter().any(|f| f.folder);
        self.occupied.clear();
        for file in &self.files {
            if let Some(attrs) = &items[&file.name] {
                if !file.folder && entry_kind(attrs.mode) != EntryKind::Regular {
                    return Err("files.exists");
                }
                if first.len() < 5 {
                    first.push(Key::from(OsStr::new(&file.name)));
                }
                self.occupied.insert(file.name.clone(), attrs.clone());
            }
        }
        self.inspected = true;
        Ok((!first.is_empty()).then_some(Question::Conflicts {
            folders,
            upload: true,
            count: self.occupied.len(),
            first,
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub host: String,
    pub label: String,
    pub upload: bool,
    pub name: String,
    pub saved_as: Option<String>,
    pub folder: Option<folders::Progress>,
    pub destination: String,
    pub done: i64,
    pub total: Option<i64>,
    pub state: State,
    pub failure: Option<Failure>,
    pub draining: bool,
    pub restart: Option<u64>,
}
impl Task {
    fn expires(&self) -> bool {
        self.upload
            && self.state == State::Done
            && self.saved_as.is_none()
            && self
                .folder
                .as_ref()
                .is_none_or(|p| p.failed == 0 && p.skipped == 0)
    }

    pub fn question(&self) -> Option<Question> {
        self.restart?;
        Some(if self.upload && self.done == 0 {
            Question::Conflicts {
                folders: false,
                upload: true,
                count: 1,
                first: vec![Key::from(OsStr::new(&self.name))],
            }
        } else {
            Question::Restart {
                upload: self.upload,
            }
        })
    }

    pub fn error(&self) -> Option<&str> {
        self.failure
            .as_ref()
            .map(|failure| super::transfer_error(failure, self.upload, self.done))
    }
}

#[derive(Debug)]
pub enum TransferEvent {
    Row(Box<Task>),
    Remove(String),
    /// A cancelled download whose file, by its URI, was not deleted.
    Kept(String),
    /// Only availability changed. Never replay the completion notice.
    Drained(String),
    Refresh {
        pane: PaneId,
        directory: String,
    },
    Storage {
        storage: Storage,
        notice: Option<&'static str>,
    },
    Notice(&'static str),
}

struct Shown {
    row: Task,
    sent_at: Duration,
    hide_at: Option<Duration>,
}

#[derive(Debug)]
pub enum CloseState {
    Waiting,
    Ready,
    UnsavedDownloads,
}

impl CloseState {
    pub fn notice(&self) -> Option<&'static str> {
        matches!(self, Self::UnsavedDownloads).then_some("files.unsavedExit")
    }
}

#[derive(Debug)]
pub struct Close {
    panes: HashSet<PaneId>,
    exit: bool,
    tasks: HashSet<String>,
}
impl Close {
    pub fn count(&self) -> usize {
        self.tasks.len()
    }
    pub fn exiting(&self) -> bool {
        self.exit
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Restart {
    Cancel,
    Skip,
    KeepBoth,
    Approved,
}

fn restart_action(upload: bool, done: i64, choice: Decision) -> Result<Restart, &'static str> {
    match (upload, done, choice) {
        (_, _, Decision::Cancel) => Ok(Restart::Cancel),
        (true, 0, Decision::Skip) => Ok(Restart::Skip),
        (true, 0, Decision::KeepBoth) => Ok(Restart::KeepBoth),
        (true, 0, Decision::Overwrite) | (false, _, Decision::RestartDownload) => {
            Ok(Restart::Approved)
        }
        (true, 1.., Decision::RestartUpload) => Ok(Restart::Approved),
        _ => Err("files.stale"),
    }
}

/// One per application. The session that enqueued a file owns it even if
/// focus moves to another pane on the same host.
pub struct Jobs {
    run: u64,
    owners: HashMap<String, (PaneId, OperationId)>,
    closing: HashSet<PaneId>,
    exiting: bool,
    folders: HashMap<String, folders::Group>,
    folder_order: u64,
    shown: HashMap<String, Shown>,
    storage: Option<(Storage, Option<Hold>)>,
    discarded: (bool, Option<u64>),
    /// Cancelled tasks of which the user heard that their file stays.
    kept: HashSet<String>,
    order: Vec<String>,
    deadline: Option<Duration>,
}

impl Jobs {
    pub fn new(run: u64) -> Self {
        Self {
            run,
            owners: HashMap::new(),
            closing: HashSet::new(),
            exiting: false,
            folders: HashMap::new(),
            folder_order: 0,
            shown: HashMap::new(),
            storage: None,
            discarded: (false, None),
            kept: HashSet::new(),
            order: vec![],
            deadline: None,
        }
    }
    fn owner(&self, connection: &Connection) -> Result<(PaneId, OperationId), &'static str> {
        if self.exiting || self.closing.contains(&connection.pane) {
            return Err("files.stopping");
        }
        Ok((connection.pane, connection.ready()?))
    }

    fn enqueue(
        &mut self,
        registry: &Registry,
        connection: &Connection,
        rows: Vec<(Row, Option<SftpAttrs>)>,
        channel: Option<&Channel>,
    ) -> Result<(), &'static str> {
        let owner = self.owner(connection)?;
        let ids: Vec<_> = rows.iter().map(|(r, _)| r.id.clone()).collect();
        if ids
            .iter()
            .any(|id| id.is_empty() || self.owners.contains_key(id))
        {
            return Err("files.stale");
        }
        let network = stamp(connection.binding, &connection.target, connection.epoch);
        registry
            .enqueue_on(self.run, rows, network, channel)
            .map_err(|e| match e {
                Refusal::Busy => "files.busy",
                Refusal::Duplicate | Refusal::Revoked => "files.stale",
            })?;
        // Identical active downloads can be coalesced by the kernel.
        let status = registry.snapshot(self.run).ok_or("files.stale")?;
        let accepted: HashSet<_> = status.rows.iter().map(|row| &row.id).collect();
        for id in ids {
            if accepted.contains(&id) {
                self.owners.insert(id, owner);
            }
        }
        Ok(())
    }

    pub fn upload<D: Clone + Eq, I: Clone + Eq>(
        &mut self,
        registry: &Registry,
        browser: &Browser<D, I>,
        plan: Uploads,
        decision: Decision,
        created: i64,
    ) -> Result<Vec<folders::Run>, &'static str> {
        if decision == Decision::Cancel {
            return Ok(vec![]);
        }
        if !plan.inspected {
            return Err("files.stale");
        }
        let connection = &plan.connection;
        let current = browser.scope(plan.scope.pane).ok_or("files.stale")?;
        if connection.listed(browser, current)? != plan.listed_at {
            return Err("files.stale");
        }
        let mut roots = Vec::new();
        let mut names: HashSet<_> = plan.files.iter().map(|f| f.name.clone()).collect();
        let mut rows = vec![];
        for item in plan.files {
            let mut name = item.name;
            let mut approval = None;
            if let Some(existing) = plan.occupied.get(&name) {
                match decision {
                    Decision::Skip => continue,
                    Decision::Overwrite => approval = Some(existing.clone()),
                    Decision::KeepBoth => {
                        name = (1..=u32::MAX)
                            .map(|n| files::candidate(&name, n))
                            .find(|n| {
                                let available = match &plan.child_names {
                                    Some(taken) => !taken.contains(n),
                                    None => browser
                                        .listing(current)
                                        .is_some_and(|l| l.get(OsStr::new(n)).is_none()),
                                };
                                available && names.insert(n.clone())
                            })
                            .ok_or("files.exists")?;
                    }
                    _ => return Err("files.stale"),
                }
            }
            let path = join_remote_path(&plan.directory.path, &name);
            if item.folder {
                let mut root = connection.folder(item.id, true, name, path, item.uri);
                root.leads = plan.directory.leads.clone();
                root.merge = approval.is_some();
                root.numbered = decision == Decision::KeepBoth;
                roots.push(root);
                continue;
            }
            let mut row = connection.row(item.id, name, path, created);
            row.uri = item.uri;
            row.folder = plan.directory.leads.clone();
            row.upload = true;
            rows.push((row, approval));
        }
        self.enqueue(registry, connection, rows, None)?;
        self.begin_folders(registry, connection, roots)
    }

    pub fn begin_folders(
        &mut self,
        registry: &Registry,
        connection: &Connection,
        roots: Vec<folders::Root>,
    ) -> Result<Vec<folders::Run>, &'static str> {
        self.owner(connection)?;
        roots
            .into_iter()
            .map(|root| {
                let id = root.id.clone();
                self.restore_folder(root)?;
                self.start_folder(registry, connection, &id)
            })
            .collect()
    }

    pub fn download<D: Clone + Eq, I: Clone + Eq>(
        &mut self,
        registry: &Registry,
        browser: &Browser<D, Identity<I>>,
        scope: Scope,
        connection: &Connection,
        files: Vec<Download>,
        created: i64,
    ) -> Result<(), &'static str> {
        let dir = connection.listed(browser, scope)?;
        let mut rows = vec![];
        for file in files {
            let item = browser.item(scope, &file.name)?;
            let Identity::Remote(entry) = item.identity else {
                return Err("files.stale");
            };
            if entry.is_dir {
                return Err("files.downloadFolder");
            }
            if !matches!(item.kind, EntryKind::Regular | EntryKind::Symlink) {
                return Err("files.expectedFile");
            }
            let path = join_remote_path(&dir.path, &entry.name);
            let local = files::download_name(files::local_system(), &entry.name);
            let mut row = connection.row(file.id, local, path, created);
            row.size = (!entry.is_link && entry.size >= 0).then_some(entry.size);
            row.total = row.size;
            row.modified = (!entry.is_link && entry.mtime >= 0).then_some(entry.mtime);
            row.tree = file.tree;
            rows.push((row, None));
        }
        self.enqueue(registry, connection, rows, None)
    }
    pub fn attempt(
        &self,
        call: &TransferCall,
        connection: &Connection,
        resource: u64,
    ) -> Result<HostAnswer, &'static str> {
        let TransferCall::Attempt {
            run, task, host, ..
        } = call
        else {
            return Err("files.stale");
        };
        let owner = self.owner(connection)?;
        if *run != self.run
            || self.owners.get(task) != Some(&owner)
            || host != &connection.target.host.id
        {
            return Err("files.stale");
        }
        Ok(HostAnswer::Attempt {
            resource,
            target: connection.target.clone(),
            epoch: connection.epoch,
            binding: connection.binding,
            session: Some(owner.1),
        })
    }
    pub fn interrupt(&self, registry: &Registry, pane: PaneId) {
        for group in self.folders.values().filter(|g| g.pane == pane) {
            group.stop(folders::Stop::Interrupt);
        }
        for (id, &(owner, _)) in &self.owners {
            if pane == owner {
                registry.interrupt_task(self.run, id);
            }
        }
    }
    pub fn retry(
        &mut self,
        registry: &Registry,
        connection: &Connection,
        id: &str,
        answer: Option<(u64, Decision)>,
    ) -> Result<(), &'static str> {
        self.retry_on(registry, connection, id, answer, None)
    }
    pub fn retry_on(
        &mut self,
        registry: &Registry,
        connection: &Connection,
        id: &str,
        answer: Option<(u64, Decision)>,
        channel: Option<&Channel>,
    ) -> Result<(), &'static str> {
        let owner = self.owner(connection)?;
        let s = registry.transfer_status(self.run).ok_or("files.stale")?;
        let row = s
            .snapshot
            .rows
            .iter()
            .find(|v| v.id == id)
            .ok_or("files.stale")?;
        if s.draining.contains(id) {
            return Err("files.stopping");
        }
        let restart = answer.map(|(attempt, _)| attempt);
        if !matches!(row.state, State::Failed | State::Cancelled) || row.restart != restart {
            return Err("files.stale");
        }
        if row.host != connection.target.host.id
            || row.destination.as_ref() != Some(&connection.destination())
        {
            return Err("files.destinationChanged");
        }
        if !row
            .server
            .as_ref()
            .is_some_and(|s| s.same_servers(&connection.server))
        {
            return Err("files.serverChanged");
        }
        if let Some((_, choice)) = answer {
            match restart_action(row.upload, row.done, choice)? {
                Restart::Cancel => return Ok(()),
                Restart::Skip => return self.remove(registry, id.into()),
                Restart::KeepBoth => {
                    // Never transfer the original approval to another name. If an
                    // unseen server file exists, the kernel stops again before writing.
                    let parent = remote_parent(&row.path);
                    let name = (1..=u32::MAX)
                        .map(|n| files::candidate(&row.name, n))
                        .find(|n| {
                            !s.snapshot.rows.iter().any(|r| {
                                r.host == row.host && r.path == join_remote_path(&parent, n)
                            })
                        })
                        .ok_or("files.exists")?;
                    let mut copy = connection.row(
                        crate::new_id().map_err(|_| "files.busy")?,
                        name.clone(),
                        join_remote_path(&parent, &name),
                        row.created,
                    );
                    copy.upload = true;
                    copy.uri = row.uri.clone();
                    copy.folder = row.folder.clone();
                    self.enqueue(registry, connection, vec![(copy, None)], channel)?;
                    return self.remove(registry, id.into());
                }
                Restart::Approved => (),
            }
        }
        self.owners.insert(id.to_owned(), owner);
        self.shown.remove(id);
        registry.retry_on(
            self.run,
            id,
            restart,
            stamp(connection.binding, &connection.target, connection.epoch),
            channel,
        );
        Ok(())
    }
    pub fn cancel(&self, registry: &Registry, id: String) {
        registry.command(self.run, Command::Cancel { id });
    }
    pub fn remove(&mut self, registry: &Registry, id: String) -> Result<(), &'static str> {
        let status = registry.transfer_status(self.run).ok_or("files.stale")?;
        if status.draining.contains(&id)
            || status
                .snapshot
                .rows
                .iter()
                .any(|r| r.id == id && r.active())
        {
            return Err("files.stopping");
        }
        self.owners.remove(&id);
        registry.command(self.run, Command::Remove { id });
        Ok(())
    }

    pub fn prepare_close(
        &self,
        status: &TransferStatus,
        panes: HashSet<PaneId>,
        exit: bool,
    ) -> Close {
        let matches = |id: &String| {
            exit || self
                .owners
                .get(id)
                .is_some_and(|(pane, _)| panes.contains(pane))
        };
        let tasks = status
            .snapshot
            .rows
            .iter()
            .filter(|r| r.active() && matches(&r.id))
            .map(|r| r.id.clone())
            .chain(status.draining.iter().filter(|id| matches(id)).cloned())
            .map(|id| {
                folders::parent(&id)
                    .filter(|p| self.folders.contains_key(*p))
                    .map(str::to_owned)
                    .unwrap_or(id)
            })
            .chain(
                self.folders
                    .iter()
                    .filter(|(_, g)| g.active() && (exit || panes.contains(&g.pane)))
                    .map(|(id, _)| id.clone()),
            )
            .collect();
        Close { panes, exit, tasks }
    }

    pub fn confirm_close(
        &mut self,
        registry: &Registry,
        close: &Close,
    ) -> Result<(), &'static str> {
        let status = registry.transfer_status(self.run).ok_or("files.stale")?;
        let now = self.prepare_close(&status, close.panes.clone(), close.exit);
        if !now.tasks.is_subset(&close.tasks) {
            return Err("files.stale");
        }
        if close.exit {
            self.exiting = true;
        } else {
            self.closing.extend(&close.panes);
        }
        for id in now.tasks {
            if let Some(group) = self.folders.get(&id) {
                group.stop(folders::Stop::Interrupt);
            } else {
                registry.interrupt_task(self.run, &id);
            }
        }
        Ok(())
    }
    /// Undo uses the same pane IDs. A cancelled quit must not retire other
    /// windows or leave the application refusing new transfers.
    pub fn reopen(&mut self, close: &Close) {
        if close.exit {
            self.exiting = false;
        } else {
            self.closing.retain(|pane| !close.panes.contains(pane));
        }
    }

    pub fn close_state(&self, status: &TransferStatus, close: &Close) -> CloseState {
        if (if close.exit {
            !self.exiting
        } else {
            !close.panes.is_subset(&self.closing)
        }) || !self
            .prepare_close(status, close.panes.clone(), close.exit)
            .tasks
            .is_empty()
        {
            return CloseState::Waiting;
        }
        if close.exit
            && !status.checkpointed
            && status
                .snapshot
                .rows
                .iter()
                .any(|row| !row.upload && !matches!(row.state, State::Done | State::Cancelled))
        {
            return CloseState::UnsavedDownloads;
        }
        CloseState::Ready
    }

    pub fn show(&self) -> impl Iterator<Item = &Task> {
        self.order
            .iter()
            .filter_map(|id| self.shown.get(id))
            .filter(|item| !item.row.expires() || item.hide_at.is_some())
            .map(|item| &item.row)
    }

    pub fn deadline(&self) -> Option<Duration> {
        self.deadline
    }

    pub fn update(
        &mut self,
        registry: &Registry,
        status: &TransferStatus,
        now: Duration,
    ) -> Vec<TransferEvent> {
        let mut result = vec![];
        self.deadline = None;
        let (storage, hold) = (status.snapshot.storage, status.hold);
        if self.storage != Some((storage, hold))
            && !matches!(
                (self.storage, storage),
                (Some((Storage::Ready(_), _)), Storage::Ready(_))
            )
        {
            let notice = match (storage, hold) {
                (Storage::Loading | Storage::Ready(_), _) => None,
                (_, Some(Hold::Elsewhere)) => Some("files.recordsElsewhere"),
                (Storage::ReadFailed, _) => Some("files.recordsUnreadable"),
                (Storage::Pending { .. }, Some(Hold::Closed)) => Some("files.recordsLocked"),
                (Storage::Pending { .. }, None) => Some("files.recordsUnsaved"),
            };
            result.push(TransferEvent::Storage { storage, notice });
        }
        self.storage = Some((storage, hold));
        let discarded = (status.snapshot.reset, status.snapshot.discarded);
        if self.discarded != discarded && (discarded.0 || discarded.1.is_some_and(|n| n > 0)) {
            result.push(TransferEvent::Notice("files.recordsDiscarded"));
        }
        self.discarded = discarded;
        let active: HashSet<_> = status.snapshot.rows.iter().map(|r| &r.id).collect();
        self.order = status
            .snapshot
            .rows
            .iter()
            .filter(|r| {
                !folders::parent(&r.id).is_some_and(|parent| self.folders.contains_key(parent))
            })
            .map(|r| r.id.clone())
            .collect();
        let mut roots = self.folders.keys().cloned().collect::<Vec<_>>();
        roots.sort_unstable_by_key(|id| self.folders[id].order);
        self.order.extend(roots);
        let live: HashSet<_> = self.order.iter().collect();
        self.shown.retain(|id, item| {
            if live.contains(id) {
                true
            } else {
                if !item.row.expires() || item.hide_at.is_some() {
                    result.push(TransferEvent::Remove(id.clone()));
                }
                false
            }
        });
        self.owners
            .retain(|id, _| active.contains(id) || status.draining.contains(id));
        self.kept.retain(|id| active.contains(id));
        for row in &status.snapshot.rows {
            let stays = row.state == State::Cancelled
                && !status.draining.contains(&row.id)
                && status.snapshot.leftovers.get(&row.id) == Some(&Leftover::Kept);
            if !stays {
                self.kept.remove(&row.id);
            } else if self.kept.insert(row.id.clone()) {
                result.push(TransferEvent::Kept(row.uri.clone()));
            }
            if folders::parent(&row.id).is_some_and(|parent| self.folders.contains_key(parent)) {
                continue;
            }
            let item = Task {
                id: row.id.clone(),
                host: row.host.clone(),
                label: row.label.clone(),
                upload: row.upload,
                name: row.name.clone(),
                saved_as: row.saved_as.clone(),
                folder: None,
                destination: if row.upload {
                    remote_parent(&row.path)
                } else {
                    row.uri.clone()
                },
                done: row.done,
                total: row.total,
                state: row.state,
                failure: row.error.clone(),
                draining: status.draining.contains(&row.id),
                restart: row.restart,
            };
            let done = row.upload && row.state == State::Done;
            if let Some(last) = self.shown.get_mut(&row.id) {
                if !row.active()
                    && last.row.state == item.state
                    && last.row.draining
                    && !item.draining
                {
                    last.row.draining = false;
                    result.push(TransferEvent::Drained(row.id.clone()));
                    if last.row.expires() && last.hide_at.is_none() {
                        registry.command(self.run, Command::Remove { id: row.id.clone() });
                    }
                }
                if done && last.row.state == State::Done {
                    if let Some(t) = last.hide_at {
                        if now >= t {
                            last.hide_at = None;
                            result.push(TransferEvent::Remove(row.id.clone()));
                            if !item.draining {
                                registry.command(self.run, Command::Remove { id: row.id.clone() });
                            }
                        } else {
                            self.deadline = Some(self.deadline.map_or(t, |d| d.min(t)));
                        }
                    }
                    continue;
                }
                if last.row == item {
                    continue;
                }
                let next = last.sent_at + Duration::from_millis(250);
                if last.row.state == State::Running && item.state == State::Running && now < next {
                    self.deadline = Some(self.deadline.map_or(next, |d| d.min(next)));
                    continue;
                }
            }
            let hide_at = item.expires().then_some(now + Duration::from_secs(5));
            if let Some(t) = hide_at {
                self.deadline = Some(self.deadline.map_or(t, |d| d.min(t)));
            }
            if done && let Some(&(pane, _)) = self.owners.get(&row.id) {
                let directory = remote_parent(&row.path);
                if !result.iter().any(|e| matches!(e, TransferEvent::Refresh {pane:p,directory:d} if *p==pane && d==&directory)) {
                    result.push(TransferEvent::Refresh { pane, directory });
                }
            }
            self.shown.insert(
                row.id.clone(),
                Shown {
                    row: item.clone(),
                    sent_at: now,
                    hide_at,
                },
            );
            result.push(TransferEvent::Row(Box::new(item)));
        }
        self.show_folders(&mut result, now);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_overwrite_requires_the_exact_action_the_user_was_offered() {
        use Decision::*;
        assert_eq!(restart_action(true, 0, KeepBoth), Ok(Restart::KeepBoth));
        assert_eq!(restart_action(true, 0, Skip), Ok(Restart::Skip));
        assert_eq!(restart_action(true, 0, Overwrite), Ok(Restart::Approved));
        assert!(restart_action(true, 0, RestartUpload).is_err());
        assert!(restart_action(true, 4, Overwrite).is_err());
        assert!(restart_action(true, 4, RestartDownload).is_err());
        assert!(restart_action(false, 4, RestartUpload).is_err());
        assert_eq!(
            restart_action(false, 4, RestartDownload),
            Ok(Restart::Approved)
        );
        assert_eq!(
            restart_action(true, 4, RestartUpload),
            Ok(Restart::Approved)
        );
    }
}
