// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One channel on the selected terminal scans the tree and serves its
//! transfers. File bytes and resume evidence go through the ordinary queue.
mod scan;
use super::*;
use files::folders::{self, Issue, Member, Progress, Run, Stop};
use moke_domain::{CheckpointState as State, join_remote_path as join, remote_parent};
use moke_kernel::files::{
    FileError,
    queue::{Command as QueueCommand, Discarded, Leftover, Row},
    registry::Kind,
    remote::{self, Beside, Remote},
    transfer::stamp,
};
use moke_ssh::SshError;
use std::time::Instant as Clock;

const STALE: &str = "files.itemChanged";
const OFFLINE: &str = "files.disconnected";
fn error(e: SshError) -> &'static str {
    files::remote_error(Context::List, &FileError::Operation { error: e })
}
fn disk_error(e: disk::Error) -> &'static str {
    e.message(Context::Download)
}
fn lost(code: &str) -> bool {
    matches!(
        code,
        "files.connectionLost"
            | "files.interrupted"
            | "reset"
            | "files.disconnected"
            | "files.stopping"
            | "files.serverChanged"
            | "files.destinationChanged"
            | "files.cancelled"
    )
}
impl<S: Sink> Bridge<S> {
    pub(super) fn start_folder(&mut self, desktop: &Desktop, run: Run) {
        let pane = run.connection.pane;
        self.provider.release_page(Some(pane));
        let session = self
            .seen
            .get(&pane)
            .and_then(|s| s.session.as_ref())
            .filter(|(id, _)| run.connection.link == LinkState::Ready(*id))
            .map(|(_, s)| s.clone());
        let root = OperationId {
            instance: desktop.port.instance(),
            serial: self.provider.next(),
        };
        let worker = Worker {
            panel: Arc::downgrade(&self.panel),
            app: self.app.clone(),
            queue: self.queue.clone(),
            store: self.records.clone(),
            provider: self.provider.clone(),
            run,
            progress: Progress {
                scanning: true,
                ..Default::default()
            },
            issues: vec![],
            active: vec![],
            size: 0,
            written: 0,
            last: Clock::now(),
        };
        let turn = self.turn.clone();
        let retired = self.retiring.clone();
        tokio::spawn(async move {
            worker.execute(session, root, turn, retired).await;
        });
    }
    pub(super) fn forget_folder(&self, id: String) {
        let (app, queue, store) = (self.app.clone(), self.queue.clone(), self.records.clone());
        let provider = self.provider.clone();
        tokio::spawn(async move {
            clear(&app, &queue, &provider, &id).await;
            forget(&app, &provider, &store, id).await;
        });
    }
}

pub(super) async fn forget(
    app: &Application,
    provider: &Provider,
    store: &Arc<records::Records>,
    id: String,
) {
    let registered = app
        .jobs
        .lock()
        .unwrap()
        .folder(&id)
        .is_some_and(|r| !r.upload && r.resume);
    if registered
        && let Err(code) = store.change(id.clone(), None).await
        && store.warn()
    {
        provider.folder_error(code);
    }
    let _ = app.jobs.lock().unwrap().remove_folder(&app.registry, &id);
}
async fn clear(app: &Application, queue: &Transfers, provider: &Provider, id: &str) {
    let Some(status) = app.registry.snapshot(queue.run) else {
        return;
    };
    for row in status
        .rows
        .iter()
        .filter(|r| folders::parent(&r.id) == Some(id))
    {
        if status.leftovers.get(&row.id) == Some(&Leftover::Owned) {
            if matches!(
                queue.discard(row.id.clone()).await,
                Discarded::Failed | Discarded::Kept
            ) {
                provider.kept(std::iter::once(row.uri.as_str()));
            }
        } else {
            if status.leftovers.contains_key(&row.id) {
                provider.kept(std::iter::once(row.uri.as_str()));
            }
            app.registry
                .command(queue.run, QueueCommand::Remove { id: row.id.clone() });
        }
        app.downloads.forget(&row.id);
    }
}

struct Worker {
    panel: std::sync::Weak<Panel>,
    app: Arc<Application>,
    queue: Arc<Transfers>,
    store: Arc<records::Records>,
    provider: Arc<Provider>,
    run: Run,
    progress: Progress,
    issues: Vec<Issue>,
    active: Vec<Active>,
    size: i64,
    written: i64,
    last: Clock,
}

// Combined payload stays below the initial write window on a terminal.
const SMALL: u64 = 8 * 1024;
const PARALLEL: usize = moke_kernel::files::registry::CHANNEL_ATTEMPTS;

struct Active {
    id: String,
    relative: String,
    name: String,
    small: bool,
    suffix: u32,
}

struct Parent {
    local: disk::grant::Folder,
    remote: String,
}

struct Pending {
    relative: String,
    parent: Arc<Parent>,
    local: Leaf,
    size: Option<u64>,
    attrs: Option<moke_ssh::SftpAttrs>,
}

enum Leaf {
    Upload(disk::grant::Source),
    Download(String),
}

impl Pending {
    fn member(&self) -> Result<Member> {
        let name = self.relative.rsplit('/').next().ok_or(STALE)?;
        let path = join(&self.parent.remote, name);
        use std::ffi::OsStr;
        let (name, local) = match &self.local {
            Leaf::Upload(source) => (
                name.to_owned(),
                self.parent
                    .local
                    .upload(OsStr::new(name), *source)
                    .map_err(disk_error)?,
            ),
            Leaf::Download(chosen) => {
                let grant = self
                    .parent
                    .local
                    .fresh(OsStr::new(chosen))
                    .map_err(disk_error)?;
                (chosen.clone(), grant)
            }
        };
        Ok(Member {
            path,
            name,
            local,
            directory: Some(self.parent.remote.clone()),
            attrs: self.attrs.clone(),
        })
    }
}

impl Worker {
    fn update(&mut self, extra: i64, force: bool) {
        if !force && self.last.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last = Clock::now();
        let total = (!self.progress.scanning).then_some(self.size);
        self.app.jobs.lock().unwrap().folder_progress(
            &self.run.root.id,
            self.progress.clone(),
            self.written.saturating_add(extra),
            total,
        );
        self.app.registry.notify();
    }
    fn issue(&mut self, path: String, code: &'static str, skipped: bool) {
        self.issues.push(Issue {
            path,
            code,
            skipped,
        });
        if skipped {
            self.progress.skipped += 1
        } else {
            self.progress.failed += 1
        }
    }
    async fn execute(
        mut self,
        session: Option<Session>,
        root: OperationId,
        turn: Arc<tokio::sync::Semaphore>,
        retired: mpsc::UnboundedSender<OperationId>,
    ) {
        let mut stop = self.run.stop.clone();
        let permit = tokio::select! {
            biased;
            _=stop.wait_for(|s|*s!=Stop::Running)=>None,
            permit=turn.acquire()=>permit.ok()
        };
        let result = if permit.is_some() {
            self.drive(session, root, retired).await
        } else {
            Err("files.stopping")
        };
        let state = *self.run.stop.borrow();
        let failure = result.err();
        if state != Stop::Running {
            self.interrupt().await;
            // The last file version is recorded as its writer drains.
            // Do not report a failed save while that checkpoint is in flight.
            if state == Stop::Interrupt && !self.run.root.upload {
                let mut changes = self.app.registry.changes();
                let settled = changes.wait_for(|_| {
                    self.app
                        .registry
                        .transfer_status(self.queue.run)
                        .is_none_or(|status| status.checkpointed || status.failed)
                });
                let _ = tokio::time::timeout(Duration::from_secs(3), settled).await;
            }
        }
        if state == Stop::Cancel {
            clear(&self.app, &self.queue, &self.provider, &self.run.root.id).await;
        }
        if !self.run.root.upload
            && self.run.root.resume
            && (state == Stop::Cancel || (result.is_ok() && self.progress.failed == 0))
            && let Err(e) = self.store.change(self.run.root.id.clone(), None).await
            && self.store.warn()
        {
            self.provider.folder_error(e);
        }
        if let Some(panel) = self.panel.upgrade() {
            let _ = panel.submit(panel::Input::EndFolderQuestion(self.run.root.id.clone()));
        }
        self.update(0, true);
        self.app
            .jobs
            .lock()
            .unwrap()
            .end_folder(self.run, self.issues, failure);
        self.app.registry.notify();
    }
    async fn interrupt(&self) {
        let mut changes = self.app.registry.changes();
        loop {
            changes.borrow_and_update();
            let Some(status) = self.app.registry.transfer_status(self.queue.run) else {
                return;
            };
            let mut waiting = false;
            for row in &status.snapshot.rows {
                if folders::parent(&row.id) != Some(self.run.root.id.as_str()) {
                    continue;
                }
                if row.active() {
                    self.app.registry.interrupt_task(self.queue.run, &row.id);
                    waiting = true;
                }
                waiting |= status.draining.contains(&row.id)
                    || status.snapshot.leftovers.get(&row.id) == Some(&Leftover::Deleting);
            }
            if !waiting || changes.changed().await.is_err() {
                break;
            }
        }
    }
    async fn drive(
        &mut self,
        session: Option<Session>,
        root: OperationId,
        retired: mpsc::UnboundedSender<OperationId>,
    ) -> Result<()> {
        let session = session.ok_or(OFFLINE)?;
        let connection = &self.run.connection;
        let registry = self.app.registry.clone();
        let owner = registry
            .admit(
                root,
                Kind::Page,
                stamp(connection.binding, &connection.target, connection.epoch),
            )
            .map_err(|_| "files.busy")?;
        struct Lease(
            Arc<Registry>,
            OperationId,
            mpsc::UnboundedSender<OperationId>,
        );
        impl Drop for Lease {
            fn drop(&mut self) {
                self.0.cancel(self.1);
                let _ = self.2.send(self.1);
            }
        }
        let lease = Lease(registry, root, retired);
        let mut stop = self.run.stop.clone();
        let beside = Beside { session };
        let connect_stop = remote::Stop::default();
        let remote = tokio::select! {
            biased;
            _=stop.wait_for(|s|*s!=Stop::Running)=>return Err("files.stopping"),
            result=remote::connect_expecting(&owner,&beside,&connect_stop,Some(&self.run.root.server))=>result
                .map_err(|e|files::remote_error(Context::List,&FileError::Connect{error:e.error,dial:e.dial}))?
        };
        let plan = tokio::select! {
            biased;
            _=stop.wait_for(|s|*s!=Stop::Running)=>Err("files.stopping"),
            _=owner.cancelled()=>Err(OFFLINE),
            result=self.scan(&remote)=>result
        };
        // Wait for this write even if a stop arrives, so removing the
        // record cannot race a late first publication.
        if !self.run.root.upload
            && self.run.root.resume
            && *stop.borrow() != Stop::Cancel
            && let Err(code) = self
                .store
                .change(
                    self.run.root.id.clone(),
                    Some((&self.run.root, self.progress.items, self.size as u64)),
                )
                .await
            && self.store.warn()
        {
            self.provider.folder_error(code);
        }
        let result = tokio::select! {
            biased;
            _=stop.wait_for(|s|*s!=Stop::Running)=>Err("files.stopping"),
            _=owner.cancelled()=>Err(OFFLINE),
            result=self.deliver(plan)=>result,
        };
        if result.is_err() {
            self.interrupt().await;
            // Another member may have completed while one was waiting for
            // a decision or the last write was draining. Never retry it.
            if let Some(status) = self.app.registry.snapshot(self.queue.run) {
                self.completed(&status.rows);
            }
        }
        remote.finish().await;
        drop(lease);
        result
    }

    fn completed(&mut self, rows: &[Row]) {
        for row in rows.iter().filter(|r| r.state == State::Done) {
            let Some(index) = self.active.iter().position(|a| a.id == row.id) else {
                continue;
            };
            if self
                .app
                .jobs
                .lock()
                .unwrap()
                .remove(&self.app.registry, row.id.clone())
                .is_err()
            {
                continue;
            }
            self.app.downloads.forget(&row.id);
            let name = self.active.remove(index).relative;
            self.written = self.written.saturating_add(row.done);
            if let Some(actual) = &row.saved_as {
                self.issue(format!("{name} → {actual}"), "files.savedSeparately", true);
            }
            self.run.completed.insert(name);
            self.progress.finished += 1;
        }
    }

    fn failed(&mut self, name: String, code: &'static str) -> Result<()> {
        if lost(code) || code == "files.full" {
            return Err(code);
        }
        self.issue(name, code, code == "files.skipped");
        self.progress.finished += 1;
        Ok(())
    }

    async fn deliver(&mut self, plan: Result<Vec<Pending>>) -> Result<()> {
        let mut pending = plan?.into_iter().peekable();
        self.progress.scanning = false;
        self.update(0, true);
        let registry = self.app.registry.clone();
        let mut changes = registry.changes();
        loop {
            if *self.run.stop.borrow() != Stop::Running {
                return Err("files.stopping");
            }
            changes.borrow_and_update();
            let status = registry.transfer_status(self.queue.run).ok_or(OFFLINE)?;
            let rows = &status.snapshot.rows;
            self.completed(rows);
            let mut extra = 0i64;
            let mut ready = None;
            for (i, active) in self.active.iter().enumerate() {
                let row = rows.iter().find(|r| r.id == active.id).ok_or(OFFLINE)?;
                if row.active() || status.draining.contains(&active.id) {
                    extra = extra.saturating_add(row.done);
                } else if row.state != State::Done {
                    ready = Some((i, row));
                    break;
                }
            }
            if let Some((i, row)) = ready {
                if let Err(code) = self.resolve(i, row).await {
                    let file = self.active.remove(i);
                    self.failed(file.relative, code)?;
                }
                continue;
            }
            self.update(extra, false);
            while self.active.len() < PARALLEL
                && let Some(file) = pending.peek()
            {
                if *self.run.stop.borrow() != Stop::Running {
                    return Err("files.stopping");
                }
                let small = file.size.is_some_and(|n| n <= SMALL);
                if !self.active.is_empty() && (!small || !self.active[0].small) {
                    break;
                }
                let file = pending.next().unwrap();
                match file.member().and_then(|member| self.start(member)) {
                    Ok((id, name)) => self.active.push(Active {
                        id,
                        name,
                        relative: file.relative,
                        small,
                        suffix: 0,
                    }),
                    Err(code) => self.failed(file.relative, code)?,
                }
            }
            if self.active.is_empty() {
                return Ok(());
            }
            changes.changed().await.map_err(|_| OFFLINE)?;
        }
    }
    async fn ask(&self, row: &Row) -> Result<files::Decision> {
        let question = if row.upload && row.done == 0 {
            files::Question::Conflicts {
                upload: true,
                folders: false,
                count: 1,
                first: vec![files::Key::from(std::ffi::OsStr::new(&row.path))],
            }
        } else {
            files::Question::Restart { upload: row.upload }
        };
        let (tx, rx) = oneshot::channel();
        self.panel
            .upgrade()
            .ok_or(OFFLINE)?
            .submit(panel::Input::FolderQuestion {
                pane: self.run.connection.pane,
                id: self.run.root.id.clone(),
                question,
                answer: tx,
            })?;
        rx.await.map_err(|_| "files.busy")
    }
    fn start(&self, file: Member) -> Result<(String, String)> {
        let reg = self.app.registry.clone();
        let snapshot = reg.snapshot(self.queue.run).ok_or(OFFLINE)?;
        let prior = snapshot
            .rows
            .iter()
            .find(|r| folders::parent(&r.id) == Some(&self.run.root.id) && r.path == file.path);
        let file_name = file.name.clone();
        let id = if let Some(row) = prior {
            if row.folder != file.directory {
                return Err(STALE);
            }
            if row.restart.is_none() {
                let mut jobs = self.app.jobs.lock().unwrap();
                if *self.run.stop.borrow() != Stop::Running {
                    return Err("files.stopping");
                }
                jobs.retry_on(
                    &reg,
                    &self.run.connection,
                    &row.id,
                    None,
                    self.run.channel.as_ref(),
                )?;
            }
            row.id.clone()
        } else {
            self.app.jobs.lock().unwrap().enqueue_child(
                &reg,
                &self.run,
                file,
                panel::transfers::created(),
            )?
        };
        Ok((id, file_name))
    }

    async fn resolve(&mut self, index: usize, row: &Row) -> Result<()> {
        let reg = self.app.registry.clone();
        let id = row.id.clone();
        if let Some(attempt) = row.restart {
            let decision = self.ask(row).await?;
            let mut jobs = self.app.jobs.lock().unwrap();
            if *self.run.stop.borrow() != Stop::Running {
                return Err("files.stopping");
            }
            match decision {
                files::Decision::Cancel => {
                    jobs.stop_folder(&reg, &self.run.root.id)?;
                    return Err("files.stopping");
                }
                files::Decision::Skip => {
                    jobs.remove(&reg, id)?;
                    return Err("files.skipped");
                }
                files::Decision::KeepBoth => {
                    let file = &mut self.active[index];
                    file.suffix = file.suffix.checked_add(1).ok_or("files.exists")?;
                    let name = moke_domain::files::candidate(&file.name, file.suffix);
                    let next = Member {
                        path: join(&remote_parent(&row.path), &name),
                        name,
                        local: row.uri.clone(),
                        directory: row.folder.clone(),
                        attrs: None,
                    };
                    let fresh =
                        jobs.enqueue_child(&reg, &self.run, next, panel::transfers::created())?;
                    jobs.remove(&reg, id)?;
                    file.id = fresh;
                }
                _ => jobs.retry_on(
                    &reg,
                    &self.run.connection,
                    &id,
                    Some((attempt, decision)),
                    self.run.channel.as_ref(),
                )?,
            }
            return Ok(());
        }
        let code = member_error(row);
        if !row.upload && !lost(code) {
            let left = row
                .total
                .or(row.size)
                .unwrap_or(0)
                .saturating_sub(row.done)
                .max(0) as u64;
            if disk::folders::full(&row.tree, left).await {
                return Err("files.full");
            }
        }
        Err(code)
    }
}

fn member_error(row: &Row) -> &'static str {
    use moke_kernel::files::queue::Failure;
    match &row.error {
        Some(Failure::Text(_)) | None => "files.requestEnded",
        Some(other) => files::transfer_code(other, row.upload, row.done),
    }
}
