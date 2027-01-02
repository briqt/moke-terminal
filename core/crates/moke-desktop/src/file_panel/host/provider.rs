// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! File calls use the existing control reader. A source root identifies one
//! admitted transfer and its original terminal, never the focused pane.
use super::*;
use crate::{disk::grant::Grant, message::files as text};
use moke_domain::CheckpointState as State;
use moke_kernel::{
    files::{
        LocalRefusal,
        local::{CreateKind, HostFd, OpenMode},
        transfer::TransferCall,
    },
    platform::{HostAnswer as Answer, HostRequest as Call},
};
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedFd;
use std::{fs::File, sync::OnceLock};

pub(super) struct Provider {
    pub(super) registry: Arc<Registry>,
    pub(super) app: OnceLock<Arc<Application>>,
    pub(super) copies: Arc<copies::Copies>,
    pub(super) page: Mutex<Option<Arc<operations::Page>>>,
    pub(super) ready: Mutex<HashMap<u64, Connection>>,
    pub(super) downloads: PathBuf,
    pub(super) zh: bool,
    notice: Arc<dyn Fn(serde_json::Value) + Send + Sync>,
    attempts: Mutex<HashMap<u64, Arc<Attempt>>>,
    serial: std::sync::atomic::AtomicU64,
}

struct Attempt {
    pane: u64,
    session: OperationId,
    #[cfg(windows)]
    root: OperationId,
    task: String,
    attempt: u64,
    upload: bool,
    uri: String,
    tree: String,
    name: String,
    run: u64,
    output: Mutex<Option<Arc<Output>>>,
}
struct Output {
    resource: u64,
    file: Grant,
    created: bool,
    closed: OnceLock<()>,
    result: OnceLock<disk::Result<u64>>,
}

fn refused(error: disk::Error) -> Answer {
    Answer::Refused {
        reason: match error {
            disk::Error::Denied | disk::Error::ReadOnly | disk::Error::NotPermitted => {
                LocalRefusal::Denied
            }
            disk::Error::Missing => LocalRefusal::Missing,
            disk::Error::Busy | disk::Error::InUse => LocalRefusal::Busy,
            disk::Error::Changed | disk::Error::Offline => LocalRefusal::Unreadable,
            _ => LocalRefusal::Other,
        },
    }
}
/// What is known of an unfinished download: what it is like now, or that it
/// is gone. Another file in its place has nothing of it.
fn partial(result: disk::Result<Option<(u64, i64)>>) -> Answer {
    let (length, modified) = match result {
        Ok(None) => return Answer::Done,
        Ok(Some((length, modified))) => (length, Some(modified)),
        Err(disk::Error::Changed) => (0, None),
        Err(error) => return refused(error),
    };
    Answer::Stat {
        size: None,
        length: Some(length),
        modified,
    }
}

impl Provider {
    pub(super) fn new(
        d: &Desktop,
        home: Option<PathBuf>,
        downloads: PathBuf,
        zh: bool,
        notice: impl Fn(serde_json::Value) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            registry: d.files.clone(),
            app: OnceLock::new(),
            page: Mutex::default(),
            copies: copies::Copies::new(home, d.handle().clone()),
            ready: Mutex::default(),
            attempts: Mutex::default(),
            downloads,
            zh,
            notice: Arc::new(notice),
            serial: std::sync::atomic::AtomicU64::new(1 << 60),
        })
    }
    pub(super) fn cleanup(&self, runtime: &tokio::runtime::Handle, app: &Application) {
        let (worker, notify, zh) = (runtime.clone(), self.notice.clone(), self.zh);
        app.downloads.start(move |file| {
            let notify = notify.clone();
            worker.spawn_blocking(move || Self::remove_stage(&file, &*notify, zh));
        });
    }
    fn remove_stage(file: &Grant, notify: &dyn Fn(serde_json::Value), zh: bool) {
        if file.remove_stage().is_err() {
            let path = file.stage_path();
            notify(
                serde_json::json!({"kind":"notice","reason":{"code":"files.stageKept","text":text::stage_failed(&path,zh)}}),
            );
        }
    }
    fn publish(
        &self,
        attempt: &Attempt,
        file: &Grant,
        uri: &str,
        _start: std::time::Instant,
    ) -> disk::Result<u64> {
        let expected = self
            .registry
            .snapshot(attempt.run)
            .and_then(|s| {
                s.rows.into_iter().find(|r| {
                    r.id == attempt.task && r.active() && r.uri == uri && r.verified == Some(true)
                })
            })
            .and_then(|r| r.size)
            .and_then(|n| u64::try_from(n).ok())
            .ok_or(disk::Error::Changed)?;
        let chosen = file.path();
        #[cfg(unix)]
        let result = file.publish(expected);
        #[cfg(windows)]
        let result = {
            let app = self.app.get().ok_or(disk::Error::Cancelled)?;
            // FileStat has a five-minute deadline, including time spent
            // waiting for a blocking thread. Reserve time for the last close.
            let deadline = _start + std::time::Duration::from_secs(270);
            let mut retained = None;
            let result = file.publish_with(
                expected,
                |first| {
                    if std::time::Instant::now() >= deadline {
                        return Err(disk::Error::Timeout);
                    }
                    // Serialize the first destructive write with the cancel command.
                    let mut writing = first.then(|| app.downloads.writing.lock().unwrap());
                    if !self.registry.live(attempt.root) {
                        return Err(disk::Error::Cancelled);
                    }
                    if let Some(set) = &mut writing {
                        set.insert(attempt.task.clone());
                    }
                    Ok(())
                },
                &mut retained,
            );
            if let Some(path) = retained {
                let reason = panel::events::retained(
                    files::RetainedCopy {
                        path,
                        confirmed: result.is_ok(),
                    },
                    self.zh,
                );
                if result.is_err() {
                    app.downloads
                        .failures
                        .lock()
                        .unwrap()
                        .insert(attempt.task.clone(), reason.clone());
                }
                (self.notice)(serde_json::json!({"kind":"notice","reason":reason}));
                if result.is_err() && file.private_stage() {
                    return Err(disk::Error::Io);
                }
            }
            if result == Err(disk::Error::Cancelled) {
                Self::remove_stage(file, &*self.notice, self.zh);
                return Err(disk::Error::Cancelled);
            }
            result
        };
        let actual = result.inspect_err(|_| {
            let message = text::publish_failed(&file.stage_path(), self.zh);
            (self.notice)(serde_json::json!({"kind":"notice","reason":{"code":"files.publishFailed","text":message}}));
        })?;
        if actual != chosen {
            if let Some(app) = self.app.get() {
                app.downloads.published(&attempt.task, actual.clone());
            }
            (self.notice)(
                serde_json::json!({"kind":"notice","reason":{"code":"files.savedBeside",
                "text":text::saved_beside(&chosen,&actual,self.zh)}}),
            );
        }
        Ok(expected)
    }
    // Drain runs after the last descriptor is closed, including cancellation.
    // Unclaimed creations may have missed the final control reply.
    fn drain(&self, a: &Attempt) {
        #[cfg(windows)]
        if let Some(app) = self.app.get() {
            app.downloads.writing.lock().unwrap().remove(&a.task);
        }
        if a.upload {
            return;
        }
        let output = a.output.lock().unwrap().take();
        let row = self
            .registry
            .snapshot(a.run)
            .and_then(|s| s.rows.into_iter().find(|r| r.id == a.task));
        let Some(file) = output
            .as_ref()
            .map(|o| o.file.clone())
            .or_else(|| Grant::decode(&a.uri).ok())
        else {
            return;
        };
        let held = row
            .as_ref()
            .is_some_and(|r| file.encode().is_ok_and(|uri| uri == r.uri));
        if file.staged() && (!held || row.is_some_and(|r| r.state == State::Cancelled)) {
            Self::remove_stage(&file, &*self.notice, self.zh);
        } else if !held && output.is_some_and(|o| o.created && o.closed.get().is_none()) {
            let _ = file.abandon();
        }
    }
    pub(super) fn folder_error(&self, code: &str) {
        (self.notice)(
            serde_json::json!({"kind":"notice","reason":panel::events::message(code,self.zh)}),
        );
    }
    pub(super) fn next(&self) -> u64 {
        self.serial.fetch_add(1, Ordering::Relaxed)
    }
    pub(super) fn release_page(&self, pane: Option<u64>) {
        let mut page = self.page.lock().unwrap();
        if pane.is_none_or(|view| page.as_ref().is_some_and(|p| p.pane == view)) {
            *page = None;
        }
    }
    fn begin(&self, call: &TransferCall) -> Answer {
        let TransferCall::Attempt {
            run,
            task,
            attempt,
            upload,
            uri,
            tree,
            name,
            ..
        } = call
        else {
            unreachable!()
        };
        let Some(app) = self.app.get() else {
            return Answer::Failed;
        };
        #[cfg(windows)]
        app.downloads.failures.lock().unwrap().remove(task);
        let serial = self.next();
        let (answer, pane, session) = {
            let ready = self
                .ready
                .lock()
                .unwrap()
                .values()
                .cloned()
                .collect::<Vec<_>>();
            let found = ready.iter().find_map(|connection| {
                let LinkState::Ready(session) = connection.link else {
                    return None;
                };
                let answer = app.attempt(call, connection, serial).ok()?;
                Some((answer, connection.pane, session))
            });
            let Some(found) = found else {
                return Answer::Failure {
                    message: "files.disconnected".into(),
                    code: None,
                };
            };
            found
        };
        if !self.registry.running(*run)
            || !self
                .ready
                .lock()
                .unwrap()
                .get(&pane)
                .is_some_and(|c| c.link == LinkState::Ready(session))
        {
            return Answer::Failed;
        }
        // Let the transfer take the second channel on small servers.
        // A mutation in progress keeps its own reference until it settles.
        self.release_page(Some(pane));
        let mut active = self.attempts.lock().unwrap();
        active.retain(|&id, entry| {
            self.registry.holds_attempt(
                OperationId {
                    instance: entry.session.instance,
                    serial: id,
                },
                entry.run,
                &entry.task,
                entry.attempt,
            )
        });
        active.insert(
            serial,
            Arc::new(Attempt {
                pane,
                session,
                #[cfg(windows)]
                root: OperationId {
                    instance: session.instance,
                    serial,
                },
                task: task.clone(),
                attempt: *attempt,
                upload: *upload,
                uri: uri.clone(),
                tree: tree.clone(),
                name: name.clone(),
                run: *run,
                output: Mutex::default(),
            }),
        );
        answer
    }

    fn transfer(&self, source: u64, call: TransferCall) -> Answer {
        match call {
            TransferCall::Attempt { .. } => self.begin(&call),
            TransferCall::Destination { host } => {
                let Some(a) = self.attempts.lock().unwrap().get(&source).cloned() else {
                    return Answer::Failed;
                };
                let ready = self.ready.lock().unwrap();
                let Some(c) = ready
                    .get(&a.pane)
                    .filter(|c| c.link == LinkState::Ready(a.session) && c.target.host.id == host)
                else {
                    return Answer::Failed;
                };
                Answer::Destination {
                    target: c.target.clone(),
                    epoch: c.epoch,
                    binding: c.binding,
                }
            }
            TransferCall::Localize { problems } => Answer::Localized {
                messages: problems
                    .iter()
                    .map(|problem| files::transfer_error(problem, false, 0).to_owned())
                    .collect(),
            },
            TransferCall::Explain { root, .. } => {
                let upload = self
                    .attempts
                    .lock()
                    .unwrap()
                    .get(&source)
                    .is_some_and(|a| a.upload);
                let context = if upload {
                    Context::Upload
                } else {
                    Context::Download
                };
                let code = self
                    .registry
                    .issue(root)
                    .map(|e| files::remote_error(context, &e))
                    .unwrap_or("files.requestEnded");
                self.app
                    .get()
                    .map_or(Answer::Failed, |app| app.explain(code))
            }
            TransferCall::DrainPipes => Answer::Done,
            TransferCall::Drain => {
                let entry = self.attempts.lock().unwrap().remove(&source);
                if let Some(a) = entry {
                    self.drain(&a);
                }
                Answer::Done
            }
            TransferCall::Measure { uri } => {
                partial(Grant::decode(&uri).and_then(|file| file.measure().map(Some)))
            }
            TransferCall::Discard {
                uri,
                length,
                modified,
            } => partial(Grant::decode(&uri).and_then(|file| file.discard((length, modified)))),
        }
    }

    /// Name the unfinished downloads that stay though their records go.
    pub(super) fn kept<'a>(&self, uris: impl Iterator<Item = &'a str>) {
        if let Some(reason) = panel::events::kept(uris, self.zh) {
            (self.notice)(serde_json::json!({"kind":"notice","reason":reason}));
        }
    }

    fn opened(
        &self,
        a: &Attempt,
        file: File,
        grant: Grant,
        uri: String,
        created: bool,
    ) -> disk::Result<Answer> {
        let size = file.metadata()?.len();
        let resource = self.next();
        let adapted = grant.staged();
        if !a.upload {
            let output = Output {
                resource,
                file: grant,
                created,
                closed: OnceLock::new(),
                result: OnceLock::new(),
            };
            *a.output.lock().unwrap() = Some(Arc::new(output));
        }
        #[cfg(windows)]
        let fd = if !a.upload {
            crate::disk::grant::download_handle(file)
        } else {
            HostFd::from(OwnedFd::from(file))
        };
        #[cfg(unix)]
        let fd = HostFd::from(OwnedFd::from(file));
        Ok(Answer::File {
            resource,
            fd,
            uri,
            token: 0,
            seekable: true,
            syncable: true,
            adapted,
            actual_tree: Some(a.tree.clone()),
            size: Some(size),
            modified: None,
        })
    }

    fn local(&self, source: u64, request: Call, start: std::time::Instant) -> disk::Result<Answer> {
        use disk::Error::{Changed, Invalid};
        let a = self
            .attempts
            .lock()
            .unwrap()
            .get(&source)
            .cloned()
            .ok_or(Changed)?;
        match request {
            Call::FileStat { uri } => {
                // A fresh download acquires its URI only at FileCreate.
                // The kernel checks the length again after provider finish.
                let output = a.output.lock().unwrap().clone();
                let grant = if let Some(o) = output {
                    if o.file.encode()? != uri {
                        return Err(Changed);
                    }
                    if o.file.staged() {
                        // This is the final stat, after the descriptor is
                        // closed and the remote source checked again.
                        o.closed.get().ok_or(Invalid)?;
                        let size = (*o
                            .result
                            .get_or_init(|| self.publish(&a, &o.file, &uri, start)))?;
                        return Ok(Answer::Stat {
                            size: Some(size),
                            length: Some(size),
                            modified: None,
                        });
                    } else {
                        let _ = o.closed.set(());
                        o.file.clone()
                    }
                } else if uri == a.uri {
                    Grant::decode(&uri)?
                } else {
                    return Err(Changed);
                };
                let (size, modified) = grant.inspect()?;
                Ok(Answer::Stat {
                    size: Some(size),
                    length: Some(size),
                    modified: Some(modified),
                })
            }
            Call::FileOpen { uri, mode } if uri == a.uri => {
                let grant = Grant::decode(&uri)?;
                let file = grant.open(a.upload, mode == OpenMode::ReadWrite)?;
                self.opened(&a, file, grant, uri, false)
            }
            Call::FileCreate {
                kind:
                    CreateKind::Download {
                        name,
                        tree,
                        mode: _mode,
                    },
                ..
            } if !a.upload
                && a.uri.is_empty()
                && name == a.name
                && tree.as_deref().unwrap_or_default() == a.tree =>
            {
                #[cfg(unix)]
                let (grant, file) =
                    Grant::download_with_mode(&self.downloads, &name, tree.as_deref(), _mode)?;
                #[cfg(windows)]
                let (grant, file) = {
                    let size = self
                        .registry
                        .snapshot(a.run)
                        .and_then(|s| s.rows.into_iter().find(|r| r.id == a.task && r.active()))
                        .and_then(|r| r.size.or(r.total))
                        .and_then(|n| u64::try_from(n).ok());
                    Grant::download_with_size(&self.downloads, &name, tree.as_deref(), size)
                        .inspect_err(|error| {
                            if *error == disk::Error::Full
                                && files::folders::parent(&a.task).is_none()
                            {
                                let reason = panel::events::message("files.full", self.zh);
                                if let Some(app) = self.app.get() {
                                    app.downloads
                                        .failures
                                        .lock()
                                        .unwrap()
                                        .insert(a.task.clone(), reason.clone());
                                }
                                (self.notice)(serde_json::json!({"kind":"notice","reason":reason}));
                            }
                        })?
                };
                let result = (|| {
                    let uri = grant.encode()?;
                    let active = self.attempts.lock().unwrap();
                    if !active.get(&source).is_some_and(|v| Arc::ptr_eq(v, &a)) {
                        return Err(Changed);
                    }
                    self.opened(&a, file, grant.clone(), uri, true)
                })();
                if result.is_err() {
                    let _ = grant.abandon();
                }
                result
            }
            Call::FileFinish { resource, ack } => {
                let output = a
                    .output
                    .lock()
                    .unwrap()
                    .clone()
                    .filter(|o| o.resource == resource)
                    .ok_or(Invalid)?;
                if !ack {
                    let _ = output.closed.set(());
                }
                Ok(Answer::Done)
            }
            _ => Err(Invalid),
        }
    }

    fn answer(&self, source: u64, request: Call, start: std::time::Instant) -> Answer {
        match request {
            Call::Transfer { call } => self.transfer(source, call),
            Call::FileCreate { kind, read } if !matches!(kind, CreateKind::Download { .. }) => {
                let external_name = match &kind {
                    CreateKind::Shared { name } => Some(name.as_str()),
                    CreateKind::Cache { .. } => None,
                    _ => unreachable!(),
                };
                let token = self.next();
                match self.copies.create(read, token, external_name) {
                    Ok(file) => Answer::File {
                        resource: token,
                        fd: HostFd::from(OwnedFd::from(file)),
                        uri: String::new(),
                        token,
                        seekable: true,
                        syncable: true,
                        adapted: false,
                        actual_tree: None,
                        size: Some(0),
                        modified: None,
                    },
                    Err(_) => Answer::Refused {
                        reason: LocalRefusal::Other,
                    },
                }
            }
            other => self.local(source, other, start).unwrap_or_else(refused),
        }
    }
    pub(super) async fn reply(self: Arc<Self>, source: u64, request: Call) -> Answer {
        let start = std::time::Instant::now();
        tokio::task::spawn_blocking(move || self.answer(source, request, start))
            .await
            .unwrap_or(Answer::Failed)
    }
}
