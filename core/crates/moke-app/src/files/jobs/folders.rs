// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A directory owns one visible task. Only individual files are ever
//! submitted to the transfer queue. The browser may navigate independently.
use super::*;
use std::sync::Arc;
use tokio::sync::watch;

type Result<T> = std::result::Result<T, &'static str>;
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    pub scanning: bool,
    pub items: u64,
    pub finished: u64,
    pub failed: u64,
    pub skipped: u64,
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub path: String,
    pub code: &'static str,
    pub skipped: bool,
}
#[derive(Clone, Debug)]
pub struct Root {
    pub id: String,
    pub host: String,
    pub label: String,
    pub server: HostKeys,
    pub destination: TransferDestination,
    pub upload: bool,
    pub name: String,
    pub remote: String,
    pub leads: Option<String>,
    pub local: String,
    pub display: String,
    pub merge: bool,
    pub numbered: bool,
    pub resume: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Running,
    Interrupt,
    Cancel,
}

pub struct Run {
    pub root: Root,
    pub connection: Connection,
    pub stop: watch::Receiver<Stop>,
    pub completed: HashSet<String>,
}

pub struct Member {
    pub path: String,
    pub name: String,
    pub local: String,
    pub directory: Option<String>,
    pub attrs: Option<SftpAttrs>,
}

pub(super) struct Group {
    root: Root,
    pub(super) task: Task,
    pub(super) order: u64,
    pub(super) pane: PaneId,
    stop: Option<watch::Sender<Stop>>,
    completed: HashSet<String>,
    issues: Arc<Vec<Issue>>,
}

impl Group {
    fn new(root: Root) -> Self {
        let task = Task {
            id: root.id.clone(),
            host: root.host.clone(),
            label: root.label.clone(),
            upload: root.upload,
            name: root.name.clone(),
            destination: if root.upload {
                remote_parent(&root.remote)
            } else {
                root.display.clone()
            },
            state: State::Failed,
            done: 0,
            total: None,
            saved_as: None,
            failure: Some(Failure::Interrupted),
            draining: false,
            restart: None,
            folder: Some(Progress::default()),
        };
        Self {
            root,
            task,
            order: 0,
            stop: None,
            pane: 0,
            completed: HashSet::new(),
            issues: Default::default(),
        }
    }
    pub(super) fn active(&self) -> bool {
        self.stop.is_some()
    }
    pub(super) fn stop(&self, how: Stop) {
        if let Some(stop) = &self.stop {
            stop.send_if_modified(|state| {
                if *state != Stop::Running {
                    return false;
                }
                *state = how;
                true
            });
        }
    }
}

pub fn parent(id: &str) -> Option<&str> {
    id.strip_prefix("folder/")?.split_once('/').map(|p| p.0)
}

impl Connection {
    pub fn folder(
        &self,
        id: String,
        upload: bool,
        name: String,
        remote: String,
        local: String,
    ) -> Root {
        Root {
            id,
            host: self.target.host.id.clone(),
            label: self.label.clone(),
            server: self.server.clone(),
            destination: self.destination(),
            upload,
            name,
            remote,
            local,
            display: String::new(),
            leads: None,
            merge: false,
            numbered: false,
            resume: false,
        }
    }
}
impl Jobs {
    pub(super) fn show_folders(&mut self, result: &mut Vec<TransferEvent>, now: Duration) {
        let mut expired = vec![];
        for (id, g) in &self.folders {
            let task = &g.task;
            if let Some(old) = self.shown.get(id) {
                if let Some(end) = old.hide_at {
                    if end <= now {
                        expired.push(id.clone());
                    } else {
                        self.deadline = Some(self.deadline.map_or(end, |v| v.min(end)));
                    }
                    continue;
                }
                if &old.row == task {
                    continue;
                }
                if task.state == State::Running && old.row.state == State::Running && !task.draining
                {
                    let next = old.sent_at + Duration::from_millis(250);
                    if now < next {
                        self.deadline = Some(self.deadline.map_or(next, |v| v.min(next)));
                        continue;
                    }
                }
            }
            let hide_at = task.expires().then_some(now + Duration::from_secs(5));
            if let Some(at) = hide_at {
                self.deadline = Some(self.deadline.map_or(at, |v| v.min(at)));
            }
            if task.upload && !g.active() {
                result.push(TransferEvent::Refresh {
                    pane: g.pane,
                    directory: task.destination.clone(),
                });
            }
            self.shown.insert(
                id.clone(),
                Shown {
                    row: task.clone(),
                    sent_at: now,
                    hide_at,
                },
            );
            result.push(TransferEvent::Row(Box::new(task.clone())));
        }
        for id in expired {
            self.folders.remove(&id);
            self.shown.remove(&id);
            result.push(TransferEvent::Remove(id));
        }
    }
    pub fn restore_folder(&mut self, root: Root) -> Result<()> {
        if root.id.is_empty() || root.id.contains('/') || self.folders.contains_key(&root.id) {
            return Err("files.stale");
        }
        let mut group = Group::new(root);
        self.folder_order += 1;
        group.order = self.folder_order;
        self.folders.insert(group.root.id.clone(), group);
        Ok(())
    }
    pub fn folder(&self, id: &str) -> Option<&Root> {
        self.folders.get(id).map(|g| &g.root)
    }
    pub fn issues(&self, id: &str) -> Option<Arc<Vec<Issue>>> {
        self.folders.get(id).map(|g| g.issues.clone())
    }
    pub fn start_folder(
        &mut self,
        registry: &Registry,
        connection: &Connection,
        id: &str,
    ) -> Result<Run> {
        let (pane, _) = self.owner(connection)?;
        let group = self.folders.get_mut(id).ok_or("files.stale")?;
        if group.active() || group.task.draining || group.task.state == State::Done {
            return Err("files.busy");
        }
        let root = &group.root;
        if root.host != connection.target.host.id || root.destination != connection.destination() {
            return Err("files.destinationChanged");
        }
        if !root.server.same_servers(&connection.server) {
            return Err("files.serverChanged");
        }
        let (tx, stop) = watch::channel(Stop::Running);
        group.stop = Some(tx);
        group.pane = pane;
        group.task.state = State::Running;
        group.task.failure = None;
        group.task.draining = false;
        group.task.done = 0;
        group.task.total = None;
        group.task.folder = Some(Progress {
            scanning: true,
            ..Default::default()
        });
        group.issues = Default::default();
        registry.notify();
        Ok(Run {
            root: root.clone(),
            connection: connection.clone(),
            stop,
            completed: std::mem::take(&mut group.completed),
        })
    }
    pub fn folder_progress(&mut self, id: &str, progress: Progress, done: i64, total: Option<i64>) {
        if let Some(g) = self.folders.get_mut(id) {
            g.task.folder = Some(progress);
            g.task.done = done;
            g.task.total = total;
        }
    }
    pub fn end_folder(&mut self, run: Run, issues: Vec<Issue>, error: Option<&'static str>) {
        let Some(g) = self.folders.get_mut(&run.root.id) else {
            return;
        };
        g.root = run.root;
        if !g.root.upload {
            g.task.destination = g.root.display.clone();
        }
        g.completed = run.completed;
        g.stop = None;
        g.issues = Arc::new(issues);
        g.task.draining = false;
        let p = g.task.folder.as_mut().unwrap();
        p.scanning = false;
        p.failed = g.issues.iter().filter(|i| !i.skipped).count() as u64;
        p.skipped = g.issues.len() as u64 - p.failed;
        g.task.state = match *run.stop.borrow() {
            Stop::Cancel => State::Cancelled,
            Stop::Interrupt => State::Failed,
            _ if error.is_some() || p.failed > 0 => State::Failed,
            _ => State::Done,
        };
        g.task.failure = match *run.stop.borrow() {
            Stop::Interrupt => Some(Failure::Interrupted),
            Stop::Cancel => None,
            _ => error.map(|e| Failure::Text(e.into())),
        };
    }
    pub fn stop_folder(&mut self, registry: &Registry, id: &str) -> Result<()> {
        let g = self.folders.get_mut(id).ok_or("files.stale")?;
        if !g.active() {
            return Err("files.stale");
        }
        g.stop(Stop::Cancel);
        g.task.draining = true;
        registry.notify();
        Ok(())
    }
    pub fn prepare_folder_removal(&mut self, id: &str) -> Result<()> {
        let g = self.folders.get_mut(id).ok_or("files.stale")?;
        if g.active() || g.task.draining {
            return Err("files.stopping");
        }
        g.task.draining = true;
        Ok(())
    }
    pub fn clearable_folders(&mut self) -> Vec<String> {
        self.folders
            .iter_mut()
            .filter_map(|(id, g)| {
                if g.active() || g.task.draining {
                    return None;
                }
                g.task.draining = true;
                Some(id.clone())
            })
            .collect()
    }
    pub fn allow_folder_removal(&mut self, id: &str) {
        if let Some(g) = self.folders.get_mut(id) {
            g.task.draining = false;
        }
    }
    pub fn remove_folder(&mut self, registry: &Registry, id: &str) -> Result<()> {
        let g = self.folders.get(id).ok_or("files.stale")?;
        if g.active() {
            return Err("files.stopping");
        }
        self.folders.remove(id);
        registry.notify();
        Ok(())
    }
    pub fn enqueue_child(
        &mut self,
        registry: &Registry,
        run: &Run,
        file: Member,
        created: i64,
    ) -> Result<String> {
        if *run.stop.borrow() != Stop::Running {
            return Err("files.stopping");
        }
        let id = format!(
            "folder/{}/{}",
            run.root.id,
            crate::new_id().map_err(|_| "files.busy")?
        );
        let mut row = run
            .connection
            .row(id.clone(), file.name, file.path, created);
        row.upload = run.root.upload;
        row.folder = file.directory;
        let mut approval = None;
        if row.upload {
            row.uri = file.local;
            approval = file.attrs;
        } else {
            row.tree = file.local;
            if let Some(a) = file.attrs {
                row.size = a.size.and_then(|n| n.try_into().ok());
                row.total = row.size;
                row.modified = a.mtime.map(i64::from);
            }
        }
        self.enqueue(registry, &run.connection, vec![(row, approval)])?;
        if !self.owners.contains_key(&id) {
            return Err("files.busy");
        }
        Ok(id)
    }
}
