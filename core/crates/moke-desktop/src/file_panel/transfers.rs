// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::files::queue::{Discarded, Leftover};
use std::sync::atomic::{AtomicBool, Ordering};

use moke_domain::CheckpointState as State;
use moke_kernel::files::{queue::TransferStatus, transfer::TransferCall};
use moke_kernel::platform::HostAnswer;
use moke_ssh::SftpAttrs;
use std::{
    collections::HashSet,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

/// One owner per running kernel queue, shared across windows. No disk,
/// network or UI call runs while the Jobs guard is held.
pub struct Application {
    pub(crate) downloads: super::downloads::Downloads,
    pub(super) registry: Arc<Registry>,
    pub(super) run: u64,
    cleanup: AtomicBool,
    taken: AtomicBool,
    pub(super) jobs: Mutex<Jobs>,
    pub(super) start: Instant,
    contents: Mutex<HashMap<PaneId, (u64, Content)>>,
}

impl Application {
    pub fn new(registry: Arc<Registry>, run: u64) -> Arc<Self> {
        Arc::new(Self {
            downloads: Default::default(),
            registry,
            run,
            jobs: Mutex::new(Jobs::new(run)),
            cleanup: AtomicBool::new(false),
            taken: AtomicBool::new(false),
            start: Instant::now(),
            contents: Mutex::default(),
        })
    }
    pub(super) fn now(&self) -> Duration {
        self.start.elapsed()
    }
    pub(super) fn status(&self) -> Result<TransferStatus> {
        self.registry.transfer_status(self.run).ok_or(STALE)
    }
    /// A download as an earlier run left it.
    #[cfg(all(test, unix))]
    pub(super) fn enqueue(&self, row: moke_kernel::files::queue::Row) {
        let rows = vec![(row, None)];
        self.registry.enqueue(self.run, rows, None).unwrap();
    }
    pub(super) fn take_cleanup(&self) -> bool {
        !self.cleanup.swap(true, Ordering::AcqRel)
    }
    /// Exactly one subscriber advances the projection for this application.
    pub fn take_updates(self: &Arc<Self>) -> Option<Updates> {
        (!self.taken.swap(true, Ordering::AcqRel)).then(|| Updates(self.clone()))
    }
    pub(super) fn interrupt(&self, pane: PaneId) {
        self.jobs.lock().unwrap().interrupt(&self.registry, pane);
    }
    pub fn attempt(
        &self,
        call: &TransferCall,
        connection: &Connection,
        resource: u64,
    ) -> Result<HostAnswer> {
        self.jobs
            .lock()
            .unwrap()
            .attempt(call, connection, resource)
    }
    /// The transfer host provides a stable code, never a translated sentence
    /// or a raw diagnostic that could be persisted in the download record.
    pub fn explain(&self, code: &str) -> HostAnswer {
        let text = if message::text(code, false).is_some() {
            code
        } else {
            "files.requestEnded"
        };
        HostAnswer::Explained {
            text: text.to_owned(),
        }
    }
    pub fn prepare_close(&self, panes: HashSet<PaneId>, exit: bool) -> Result<Close> {
        Ok(self
            .jobs
            .lock()
            .unwrap()
            .prepare_close(&self.status()?, panes, exit))
    }
    pub fn confirm_close(&self, close: &Close) -> Result<()> {
        self.jobs
            .lock()
            .unwrap()
            .confirm_close(&self.registry, close)
    }
    pub fn close_state(&self, close: &Close) -> Result<CloseState> {
        Ok(self
            .jobs
            .lock()
            .unwrap()
            .close_state(&self.status()?, close))
    }
    pub fn reopen(&self, close: &Close) {
        self.jobs.lock().unwrap().reopen(close);
    }

    /// UI events contain the token, never a JSON array of image bytes.
    pub fn content(&self, pane: PaneId, id: u64) -> Option<Content> {
        self.contents
            .lock()
            .unwrap()
            .get(&pane)
            .filter(|(key, _)| *key == id)
            .map(|(_, c)| c.clone())
    }
    pub(super) fn owns_content(&self, token: u64) -> bool {
        self.contents
            .lock()
            .unwrap()
            .values()
            .any(|(_, c)| matches!(c,Content::Stored(t) if *t==token))
    }
    pub(super) fn present(&self, pane: PaneId, model: &Model, content: Content) -> u64 {
        let id = model.request();
        self.contents.lock().unwrap().insert(pane, (id, content));
        id
    }
    pub(super) fn clear_content(&self, pane: PaneId) {
        self.contents.lock().unwrap().remove(&pane);
    }
}

pub struct Updates(Arc<Application>);
impl Updates {
    /// On a notification or timer, send this same batch to every window.
    pub fn update(&mut self) -> Result<(Arc<[TransferEvent]>, Option<Instant>)> {
        let app = &self.0;
        let mut jobs = app.jobs.lock().unwrap();
        let changes = jobs.update(&app.registry, &app.status()?, app.now());
        Ok((
            changes.into(),
            jobs.deadline().and_then(|d| app.start.checked_add(d)),
        ))
    }
}

impl Job {
    /// Only the kernel can reserve and remove an incomplete download.
    pub async fn discard(self, queue: &moke_kernel::files::transfer::Transfers) -> Result<()> {
        let Work::Discard { run, task, .. } = self.work else {
            return Err(INVALID);
        };
        if run != queue.run {
            return Err(STALE);
        }
        let receipt = self.receipt.ok_or(INVALID)?;
        receipt.reply(Reply::Discarded(queue.discard(task).await))
    }
}

pub(super) struct Target {
    shown: Scope,
    binding: Binding,
    directory: files::Directory<Directory>,
    entry: Option<files::Item<Identity<Item>>>,
}
impl Target {
    fn capture(model: &Model, scope: Scope, key: Option<&Key>) -> Result<Self> {
        let pane = scope.pane;
        Ok(Self {
            shown: model.displayed(pane).ok_or(STALE)?,
            binding: model.binding(pane).ok_or(STALE)?.clone(),
            directory: model.directory(scope).ok_or(STALE)?.clone(),
            entry: key.map(|key| model.item(scope, key)).transpose()?,
        })
    }
    fn current(&self, model: &Model) -> Result<Scope> {
        let scope = model.command_scope(self.shown)?;
        if model.binding(scope.pane) != Some(&self.binding)
            || model.directory(scope) != Some(&self.directory)
            || !model.can_transfer(scope)
        {
            return Err(STALE);
        }
        if let Some(entry) = &self.entry {
            model.check_entry(self.shown, &entry.name, true)?;
            if !entry.same_file(&model.item(scope, &entry.name)?) {
                return Err("files.itemChanged");
            }
        }
        Ok(scope)
    }
}

pub(super) enum Admission {
    Import(Target),
    Download(Target),
    Directory(Target, Vec<Key>),
    Child(Target, Vec<Upload>),
    Inspect(Uploads),
    Upload(Uploads, Question),
    Retry(String, u64, Question),
    Folder(String, Question, tokio::sync::oneshot::Sender<Decision>),
}
impl Admission {
    pub(super) fn accepts(&self, reply: &Option<Reply>) -> bool {
        matches!(
            (self, reply),
            (_, None)
                | (Self::Import(_), Some(Reply::Sources(_)))
                | (
                    Self::Download(_) | Self::Directory(..),
                    Some(Reply::Destination(_))
                )
                | (Self::Child(..), Some(Reply::Child(_)))
                | (Self::Inspect(_), Some(Reply::Inspected(_)))
        )
    }
    fn pending(self) -> Pending {
        Pending::Transfer(Box::new(self))
    }
    pub(super) fn question(&self) -> Option<&Question> {
        match self {
            Self::Upload(_, q) | Self::Folder(_, q, _) | Self::Retry(_, _, q) => Some(q),
            _ => None,
        }
    }
}

/// A refused inspection must never be mistaken for an available name.
pub async fn inspect(
    page: &page::Page,
    directory: page::Directory,
    server: moke_ssh::HostKeys,
    names: Vec<String>,
) -> Result<HashMap<String, Option<SftpAttrs>>> {
    let mut result = HashMap::new();
    for name in names {
        let attrs = page
            .inspect(directory.clone(), name.clone(), server.clone())
            .await
            .map_err(|e| remote_error(Context::Attributes, &e))?;
        result.insert(name, attrs);
    }
    Ok(result)
}

pub(super) fn created() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn new_id() -> Result<String> {
    moke_app::new_id().map_err(|_| "files.busy")
}

impl Window {
    fn connection(&self, pane: PaneId) -> Result<&Connection> {
        self.connections.get(&pane).ok_or("files.disconnected")
    }
    pub(super) fn dismiss_folder(&mut self, id: &str) {
        let found=self.pending.iter().find_map(|(&request,(pane,pending))|{
            matches!(pending,Pending::Transfer(a) if matches!(&**a,Admission::Folder(owner,_,_) if owner==id)).then_some((request,*pane))
        });
        if let Some((request, pane)) = found {
            self.pending.remove(&request);
            self.emit(pane, json!({"kind":"dismiss","request":request}));
            self.resume_questions(pane);
        }
    }
    pub(super) fn question(&mut self, pane: PaneId, admission: Admission) -> Result<()> {
        if self.pending.values().any(|(p, kind)| {
            *p == pane && matches!(kind,Pending::Transfer(a) if a.question().is_some())
        }) {
            return Err("files.busy");
        }
        let id = self.browser.request();
        self.ask(pane, id, admission.question().unwrap());
        self.pending.insert(id, (pane, admission.pending()));
        let events = self
            .browser
            .interaction(pane, Interaction::Question, true, self.now);
        self.display(events);
        Ok(())
    }
    pub(super) fn show_questions(&mut self, pane: PaneId) {
        let question = self
            .pending
            .iter()
            .find_map(|(&id, (owner, kind))| match kind {
                Pending::Transfer(a) if *owner == pane => a.question().map(|q| (id, q.clone())),
                _ => None,
            });
        if let Some((id, q)) = question {
            self.ask(pane, id, &q);
        }
    }
    pub(super) fn transfer_answer(
        &mut self,
        pane: PaneId,
        id: u64,
        decision: Decision,
    ) -> Result<()> {
        let Some((owner, Pending::Transfer(a))) = self.pending.get(&id) else {
            return Err(STALE);
        };
        let question = a.question().ok_or(INVALID)?;
        if *owner != pane
            || !text::prompt(question, "", self.zh)
                .choices
                .iter()
                .any(|(d, _)| *d == decision)
        {
            return Err(INVALID);
        }
        let Some((_, Pending::Transfer(a))) = self.pending.remove(&id) else {
            unreachable!()
        };
        let result = match *a {
            Admission::Upload(plan, _) => self.start_upload(plan, decision),
            Admission::Folder(_, _, answer) => answer.send(decision).map_err(|_| STALE),
            Admission::Retry(task, attempt, _) => self.connection(pane).and_then(|connection| {
                let old = if decision == Decision::RestartDownload {
                    self.app.download_row(&task)
                } else {
                    None
                };
                self.app.jobs.lock().unwrap().retry(
                    &self.app.registry,
                    connection,
                    &task,
                    Some((attempt, decision)),
                )?;
                if let Some(row) = old {
                    self.app.restarted(&row);
                }
                Ok(())
            }),
            _ => unreachable!(),
        };
        self.resume_questions(pane);
        result
    }
    fn start_upload(&mut self, plan: Uploads, decision: Decision) -> Result<()> {
        let runs = self.app.jobs.lock().unwrap().upload(
            &self.app.registry,
            &self.browser,
            plan,
            decision,
            created(),
        )?;
        for run in runs {
            self.work(Work::Folder(Box::new(run)));
        }
        Ok(())
    }

    fn resume_questions(&mut self, pane: PaneId) {
        let events = self
            .browser
            .interaction(pane, Interaction::Question, false, self.now);
        self.display(events);
    }

    pub(super) fn import(&mut self, scope: Scope, into: Option<Key>, folders: bool) -> Result<()> {
        let target = Target::capture(&self.browser, scope, into.as_ref())?;
        self.native(
            scope.pane,
            if folders {
                Native::ChooseFolders
            } else {
                Native::ChooseSources
            },
            Admission::Import(target).pending(),
        )
    }
    pub(super) fn drop_files(
        &mut self,
        scope: Scope,
        into: Option<Key>,
        sources: Vec<Source>,
    ) -> Result<()> {
        if let Some(key) = &into {
            self.browser.check_entry(scope, key, true)?;
        }
        let scope = self.browser.command_scope(scope)?;
        let target = Target::capture(&self.browser, scope, into.as_ref())?;
        self.sources(target, sources)
    }
    fn sources(&mut self, target: Target, mut sources: Vec<Source>) -> Result<()> {
        let scope = target.current(&self.browser)?;
        if self.browser.visible() != Some(scope) {
            return Err(STALE);
        }
        let pane = scope.pane;
        let remote = matches!(target.binding, Binding::Remote { .. });
        let len = sources.len();
        sources.retain(|s| remote || !s.directory);
        if sources.len() != len {
            self.notice(pane, "files.skipLocalFolder");
        }
        if sources.is_empty() {
            return Ok(());
        }
        if !remote {
            if target.entry.is_some() {
                return Err("files.unsupportedItem");
            }
            return self.change(
                scope,
                Change::Copy(sources.into_iter().map(|s| s.path).collect()),
            );
        }
        let files = sources
            .into_iter()
            .map(|s| {
                Ok(Upload {
                    folder: s.directory,
                    id: new_id()?,
                    name: s
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .ok_or("files.invalidName")?
                        .into(),
                    uri: s.grant.ok_or("files.localOpen")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some(entry) = &target.entry {
            if entry.kind != EntryKind::Directory {
                return Err("files.notDirectory");
            }
            let Some(Path::Remote(path)) = self
                .browser
                .paths(scope, std::slice::from_ref(&entry.name))?
                .pop()
            else {
                return Err(STALE);
            };
            let connection = self.connection(pane)?;
            let Link::Ready(session) = connection.link else {
                return Err(STALE);
            };
            let files::Directory::Remote { server, .. } = &target.directory else {
                return Err(STALE);
            };
            if !server.same_servers(&connection.server) {
                return Err("files.serverChanged");
            }
            let server = server.clone();
            let id = self.register(pane, Admission::Child(target, files).pending());
            self.work(Work::Child {
                id,
                pane,
                path,
                server,
                session,
            });
            Ok(())
        } else {
            self.inspect_sources(scope, files, None)
        }
    }
    fn inspect_sources(
        &mut self,
        scope: Scope,
        files: Vec<Upload>,
        child: Option<(&Key, page::Listing)>,
    ) -> Result<()> {
        let pane = scope.pane;
        let connection = self.connection(pane)?;
        let Link::Ready(session) = connection.link else {
            return Err(STALE);
        };
        let plan = Uploads::prepare(&self.browser, scope, connection.clone(), child, files)?;
        let (directory, server, names) = plan.inspections();
        let (directory, server, names) = (
            directory.clone(),
            server.clone(),
            names.map(str::to_owned).collect(),
        );
        let id = self.register(pane, Admission::Inspect(plan).pending());
        self.work(Work::Inspect {
            id,
            pane,
            session,
            directory,
            server,
            names,
        });
        Ok(())
    }

    pub(super) fn download(&mut self, scope: Scope, keys: Vec<Key>, choose: bool) -> Result<()> {
        if keys.is_empty() {
            return Err(INVALID);
        }
        if choose {
            let one_file =
                keys.len() == 1 && self.browser.item(scope, &keys[0])?.kind != EntryKind::Directory;
            if !one_file {
                self.connection(scope.pane)?.listed(&self.browser, scope)?;
                let target = Target::capture(&self.browser, scope, None)?;
                return self.native(
                    scope.pane,
                    Native::ChooseDirectory,
                    Admission::Directory(target, keys).pending(),
                );
            }
            let key = &keys[0];
            let target = Target::capture(&self.browser, scope, Some(key))?;
            if !matches!(target.binding, Binding::Remote { .. }) {
                return Err(INVALID);
            }
            let name = moke_domain::files::download_name(
                moke_domain::files::local_system(),
                &key.to_string_lossy(),
            );
            self.native(
                scope.pane,
                Native::SaveAs(name),
                Admission::Download(target).pending(),
            )
        } else {
            self.download_into(scope, keys, None)
        }
    }

    fn download_into(&mut self, scope: Scope, keys: Vec<Key>, local: Option<String>) -> Result<()> {
        let connection = self.connection(scope.pane)?;
        let dir = connection.listed(&self.browser, scope)?;
        let parent = local
            .as_deref()
            .map(disk::grant::Folder::decode)
            .transpose()
            .map_err(|_| INVALID)?;
        let (mut files, mut roots) = (vec![], vec![]);
        for name in keys {
            let item = self.browser.item(scope, &name)?;
            let Identity::Remote(entry) = item.identity else {
                return Err(STALE);
            };
            let id = new_id()?;
            let safe =
                moke_domain::files::download_name(moke_domain::files::local_system(), &entry.name);
            if item.kind == EntryKind::Directory {
                let mut root = connection.folder(
                    id,
                    false,
                    safe,
                    moke_domain::join_remote_path(&dir.path, &entry.name),
                    local.clone().unwrap_or_default(),
                );
                root.leads = dir.leads.clone();
                roots.push(root);
            } else {
                let tree = parent
                    .as_ref()
                    .map(|d| d.fresh(std::ffi::OsStr::new(&safe)))
                    .transpose()
                    .map_err(|_| "files.invalidName")?
                    .unwrap_or_default();
                files.push(Download { id, name, tree });
            }
        }
        if !files.is_empty() {
            self.queue_downloads(scope, files)?;
        }
        let runs =
            self.app
                .jobs
                .lock()
                .unwrap()
                .begin_folders(&self.app.registry, connection, roots)?;
        for run in runs {
            self.work(Work::Folder(Box::new(run)));
        }
        Ok(())
    }
    fn queue_downloads(&self, scope: Scope, downloads: Vec<Download>) -> Result<()> {
        let connection = self.connection(scope.pane)?;
        self.app.jobs.lock().unwrap().download(
            &self.app.registry,
            &self.browser,
            scope,
            connection,
            downloads,
            created(),
        )
    }
    pub(super) fn admit(
        &mut self,
        pane: PaneId,
        admission: Admission,
        reply: Option<Reply>,
    ) -> Result<()> {
        match (admission, reply) {
            (Admission::Import(target), Some(Reply::Sources(sources))) => {
                self.sources(target, sources?)
            }
            (Admission::Directory(target, keys), Some(Reply::Destination(tree))) => {
                let tree = tree?;
                let scope = target.current(&self.browser)?;
                for key in &keys {
                    self.browser.check_entry(target.shown, key, false)?;
                }
                self.download_into(scope, keys, Some(tree))
            }
            (Admission::Download(target), Some(Reply::Destination(tree))) => {
                let tree = tree?;
                if tree.is_empty() {
                    return Err(INVALID);
                }
                let scope = target.current(&self.browser)?;
                let name = target.entry.ok_or(STALE)?.name;
                self.queue_downloads(
                    scope,
                    vec![Download {
                        id: new_id()?,
                        name,
                        tree,
                    }],
                )
            }
            (Admission::Child(target, files), Some(Reply::Child(child))) => {
                let scope = target.current(&self.browser)?;
                self.inspect_sources(
                    scope,
                    files,
                    Some((&target.entry.ok_or(STALE)?.name, child?)),
                )
            }
            (Admission::Inspect(mut plan), Some(Reply::Inspected(items))) => {
                if let Some(q) = plan.inspected(items?)? {
                    self.question(pane, Admission::Upload(plan, q))
                } else {
                    self.start_upload(plan, Decision::Skip)
                }
            }
            (a, None) => {
                if a.question().is_some() {
                    self.resume_questions(pane)
                }
                Err("files.requestEnded")
            }
            _ => Err(INVALID),
        }
    }
    pub(super) fn transfer(&mut self, pane: PaneId, task: &str, operation: &str) -> Result<()> {
        let jobs = &self.app.jobs;
        let registry = &self.app.registry;
        if folders::parent(task).is_some_and(|parent| jobs.lock().unwrap().folder(parent).is_some())
        {
            return Err(STALE);
        }
        if jobs.lock().unwrap().folder(task).is_some() {
            match operation {
                "cancel" => jobs.lock().unwrap().stop_folder(registry, task)?,
                "remove" => {
                    jobs.lock().unwrap().prepare_folder_removal(task)?;
                    self.work(Work::ForgetFolder(task.into()));
                }
                "retry" | "resume" => {
                    let run = jobs.lock().unwrap().start_folder(
                        registry,
                        self.connection(pane)?,
                        task,
                    )?;
                    self.work(Work::Folder(Box::new(run)));
                }
                "issues" => {
                    let issues = jobs.lock().unwrap().issues(task).ok_or(STALE)?;
                    let mut start = 0;
                    let mut body = String::new();
                    for (i, issue) in issues.iter().enumerate() {
                        let name = moke_domain::files::display_name(&issue.path);
                        let message = message::text(issue.code, self.zh).unwrap_or_else(|| {
                            message::text("files.requestEnded", self.zh).unwrap()
                        });
                        body.push_str(&format!("{name} — {message}\n"));
                        let end = i + 1 == issues.len();
                        if end || body.len() > 32 * 1024 {
                            let (title, copy, close) = if self.zh {
                                ("传输详情", "复制", "关闭")
                            } else {
                                ("Transfer details", "Copy", "Close")
                            };
                            self.emit(pane,json!({"kind":"transferIssues","task":task,"start":start,"end":end,"title":title,"copy":copy,"close":close,"text":body}));
                            start = i + 1;
                            body.clear();
                        }
                    }
                }
                _ => return Err(INVALID),
            }
            return Ok(());
        }
        match operation {
            "cancel" => {
                #[cfg(windows)]
                let writing = self.app.downloads.writing.lock().unwrap();
                #[cfg(windows)]
                if writing.contains(task) {
                    registry.interrupt_task(self.app.run, task);
                    return Ok(());
                }
                jobs.lock().unwrap().cancel(registry, task.into());
                #[cfg(windows)]
                drop(writing);
                self.app.cancelled(task);
                Ok(())
            }
            "remove" => {
                let status = self.app.status()?;
                let row = status
                    .snapshot
                    .rows
                    .iter()
                    .find(|r| r.id == task)
                    .ok_or(STALE)?;
                if status.draining.contains(task) || row.active() {
                    return Err("files.stopping");
                }
                match status.snapshot.leftovers.get(task) {
                    Some(Leftover::Owned) => {
                        let id = self.register(pane, Pending::Discard(row.uri.clone()));
                        self.work(Work::Discard {
                            id,
                            run: self.app.run,
                            task: task.into(),
                        });
                        Ok(())
                    }
                    Some(Leftover::Deleting) => Err("files.stopping"),
                    other => {
                        jobs.lock().unwrap().remove(registry, task.into())?;
                        if self.app.downloads.release(row) {
                            return Ok(());
                        }
                        if other.is_some() {
                            self.kept(pane, &row.uri);
                        }
                        Ok(())
                    }
                }
            }
            "retry" | "resume" => {
                let row = jobs
                    .lock()
                    .unwrap()
                    .show()
                    .find(|t| t.id == task)
                    .cloned()
                    .ok_or(STALE)?;
                if row.draining {
                    return Err("files.stopping");
                }
                if let Some(question) = row.question() {
                    if row.host != self.connection(pane)?.target.host.id {
                        return Err(STALE);
                    }
                    let question = self.app.download_question(task, question);
                    self.question(
                        pane,
                        Admission::Retry(task.into(), row.restart.ok_or(STALE)?, question),
                    )
                } else {
                    jobs.lock()
                        .unwrap()
                        .retry(registry, self.connection(pane)?, task, None)
                }
            }
            _ => Err(INVALID),
        }
    }

    pub(super) fn discarded(&mut self, pane: PaneId, uri: &str, outcome: Discarded) {
        match outcome {
            Discarded::Deleted | Discarded::Unchanged => (),
            Discarded::Kept => self.kept(pane, uri),
            Discarded::Failed => self.notice(pane, "files.removeFailed"),
        }
    }
    fn row(&mut self, task: &Task) {
        let current = matches!(self.browser.visible().and_then(|s|self.browser.binding(s.pane)),Some(Binding::Remote{host,..}) if host==&task.host);
        let path = self.app.downloads.path(task);
        let shown = path.as_ref().map(|path| {
            let mut item = task.clone();
            item.destination = path.to_string_lossy().into_owned();
            item
        });
        let task = shown.as_ref().unwrap_or(task);
        let (name, target) = text::transfer(task, current, self.zh);
        let state = match task.state {
            State::Queued => "queued",
            State::Running => "running",
            State::Failed => "failed",
            State::Cancelled => "cancelled",
            State::Done => "done",
        };
        let error = task.error().map(|e| events::message(e, self.zh));
        #[cfg(windows)]
        let error = if task.state == State::Failed {
            self.app
                .downloads
                .failures
                .lock()
                .unwrap()
                .get(&task.id)
                .cloned()
                .or(error)
        } else {
            error
        };
        let connected = matches!(
            self.browser
                .visible()
                .and_then(|s| self.browser.binding(s.pane)),
            Some(Binding::Remote {
                link: Link::Ready(_),
                ..
            })
        );
        let buttons =
            presentation::transfer_buttons(task, current && connected, path.is_some(), self.zh);
        let status = if task.draining && task.saved_as.is_none() {
            message::text("files.stopping", self.zh)
        } else if task.state == State::Cancelled {
            message::text("files.cancelled", self.zh)
        } else if task.state == State::Queued {
            message::text("files.ui.queued", self.zh)
        } else {
            error.as_ref().and_then(|e| e["text"].as_str())
        };
        let detail = match status {
            Some(label) if target.is_empty() => label.to_owned(),
            Some(label) => format!("{label} · {target}"),
            None => target.clone(),
        };
        let event = json!({"kind":"transfer","task":task.id,"detail":detail,"buttons":buttons,"name":name,"target":target,"upload":task.upload,
            "done":task.done,"total":task.total,"state":state,"error":error,"draining":task.draining,
            "resume":(task.done > 0 || task.folder.is_some()&&task.state==State::Failed) && task.restart.is_none(),"current":current});
        let event = if let Some(path) = path
            && task.state == State::Done
        {
            let mut event = event;
            event["path"] = events::key(path.as_os_str());
            event
        } else {
            event
        };
        self.emit(0, event);
    }
    pub(super) fn show_transfers(&mut self) {
        let rows = self
            .app
            .jobs
            .lock()
            .unwrap()
            .show()
            .cloned()
            .collect::<Vec<_>>();
        self.emit(0, json!({"kind":"resetTransfers"}));
        for row in &rows {
            self.row(row)
        }
        self.summary(&rows);
    }
    fn summary(&mut self, rows: &[Task]) {
        let active = rows
            .iter()
            .filter(|t| matches!(t.state, State::Running | State::Queued))
            .count();
        self.emit(0,json!({"kind":"transfers","count":rows.len(),"active":active,
            "foldable":rows.len()>2,"showSidebar":active>0,
            "summary":text::summary(rows.len(),false,self.zh),"sidebar":text::summary(active,true,self.zh)}));
    }
    pub(super) fn transfers(&mut self, events: &[TransferEvent]) {
        for event in events {
            match event {
                TransferEvent::Row(task)=>self.row(task),
                TransferEvent::Remove(task)=>{
                    self.app.downloads.forget(task);
                    self.emit(0,json!({"kind":"removeTransfer","task":task}));
                }
                TransferEvent::Drained(task)=>{
                    self.emit(0,json!({"kind":"drained","task":task}));
                    let latest=self.app.jobs.lock().unwrap().show().find(|row|row.id==*task).cloned();
                    if let Some(row)=latest { self.row(&row); }
                },
                TransferEvent::Refresh{pane,directory}=>{
                    if self.browser.scope(*pane).and_then(|s|self.browser.directory(s)).is_some_and(|dir|matches!(dir,files::Directory::Remote{directory:d,..} if &d.path==directory)){self.refresh(*pane);}
                }
                TransferEvent::Kept(uri)=>self.kept(0,uri),
                TransferEvent::Notice(code)|TransferEvent::Storage{notice:Some(code),..}=>self.notice(0,code),
                TransferEvent::Storage{notice:None,..}=>()
            }
        }
        let rows = self
            .app
            .jobs
            .lock()
            .unwrap()
            .show()
            .cloned()
            .collect::<Vec<_>>();
        self.summary(&rows);
    }
}
