// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use files::{Answer, Identity};
use moke_kernel::files::{
    FileError,
    local::HostFiles,
    page,
    registry::{Kind, Refusal},
    remote::Beside,
    transfer::stamp,
};
use panel::{Input, Receipt, Reply};

/// A listing and its pending operations share the same page. Dropping
/// the last user revokes its root, then the runtime reaps it off the UI.
pub(super) struct Page {
    pub(super) pane: u64,
    session: OperationId,
    page: page::Page,
    registry: Arc<Registry>,
    root: OperationId,
    reaper: mpsc::UnboundedSender<OperationId>,
}
impl Drop for Page {
    fn drop(&mut self) {
        self.registry.cancel(self.root);
        let _ = self.reaper.send(self.root);
    }
}

impl Bridge {
    pub(super) fn cancel_read(&mut self) {
        if let Some((_, task)) = self.reader.take() {
            task.abort();
        }
    }
    fn track<F: Future<Output = ()> + Send + 'static>(
        &self,
        id: u64,
        task: impl FnOnce(oneshot::Receiver<()>) -> F,
    ) {
        let (cancel, rx) = oneshot::channel();
        let actions = self.actions.clone();
        actions.lock().unwrap().insert(id, cancel);
        let run = task(rx);
        tokio::spawn(async move {
            run.await;
            actions.lock().unwrap().remove(&id);
        });
    }
    fn local_change(&self, op: disk::Operation, receipt: Receipt) {
        self.track(receipt.id(), move |mut stop| async move {
            let mut request = disk::Disk::default().start(op.clone());
            let mut stopped = false;
            loop {
                let step = tokio::select! {
                    biased;
                    _ = &mut stop, if !stopped => {
                        stopped = true;
                        request.cancel();
                        continue;
                    }
                    step = request.next() => step,
                };
                let Some(step) = step else { return };
                if let Some(answer) = request.change(&op, step) {
                    if matches!(answer, Answer::Removed(_) | Answer::Copied(_)) {
                        if receipt.progress(answer).is_err() {
                            return;
                        }
                    } else {
                        let _ = receipt.reply(Reply::Change(answer));
                        return;
                    }
                }
            }
        });
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    fn file_page(
        &mut self,
        pane: u64,
        session: OperationId,
        mutation: bool,
    ) -> std::result::Result<Arc<Page>, FileError> {
        let f = self.files.as_mut().ok_or(FileError::Gone)?;
        if !mutation && f.showing != Some(pane) {
            return Err(FileError::Cancelled);
        }
        let p = self
            .panes
            .get(&pane)
            .filter(|p| p.stage == Stage::Ready && p.attempt == session.serial)
            .ok_or(FileError::OtherConnection)?;
        let connection = f
            .provider
            .ready
            .lock()
            .unwrap()
            .get(&pane)
            .filter(|c| c.link == LinkState::Ready(session))
            .cloned()
            .ok_or(FileError::OtherConnection)?;
        if let Some(page) = f.provider.page.lock().unwrap().as_ref()
            && page.pane == pane
            && page.session == session
            && page.registry.live(page.root)
        {
            return Ok(page.clone());
        }
        let root = OperationId {
            instance: self.desktop.port.instance(),
            serial: f.provider.next(),
        };
        let registry = self.desktop.files.clone();
        #[cfg(test)]
        self.shared
            .files
            .get()
            .unwrap()
            .disk
            .pages
            .fetch_add(1, Ordering::SeqCst);
        let owner = registry
            .admit(
                root,
                Kind::Page,
                stamp(connection.binding, &connection.target, connection.epoch),
            )
            .map_err(|e| {
                if matches!(e, Refusal::Revoked) {
                    FileError::Cancelled
                } else {
                    FileError::Busy
                }
            })?;
        let local = HostFiles {
            port: self.desktop.port.clone(),
            root,
            lane: self.desktop.lane.clone(),
        };
        let page = page::Page::open(
            owner,
            Beside {
                session: p.session.clone(),
            },
            local,
            self.desktop.lane.clone(),
            &self.desktop.pools,
            Arc::default(),
            self.desktop.handle(),
        )
        .inspect_err(|_| {
            self.desktop.files_cancel(root);
            let _ = f.retiring.send(root);
        })?;
        let page = Arc::new(Page {
            pane,
            session,
            page,
            registry,
            root,
            reaper: f.retiring.clone(),
        });
        if f.showing == Some(pane) {
            *f.provider.page.lock().unwrap() = Some(page.clone());
        }
        Ok(page)
    }

    fn file_list(
        &mut self,
        scope: Scope,
        binding: Binding,
        path: Path,
        previous: Option<disk::Directory>,
    ) {
        let f = self.files.as_mut().unwrap();
        if f.showing != Some(scope.pane) {
            return;
        }
        f.cancel_read();
        let panel = f.panel.clone();
        let task = match binding {
            Binding::Local(_) => {
                let operation = match path {
                    Path::Home => disk::Operation::List(self.home.clone().into()),
                    Path::Roots => disk::Operation::Roots,
                    Path::Local(path) => disk::panel::listing(path, previous.as_ref()),
                    _ => {
                        let _ = panel.submit(Input::FailedRead(scope, "files.notDirectory"));
                        return;
                    }
                };
                #[cfg(test)]
                let hold = self.shared.files.get().and_then(|data| {
                    data.disk.reads.fetch_add(1, Ordering::SeqCst);
                    data.disk.hold.lock().unwrap().take()
                });
                tokio::spawn(async move {
                    #[cfg(test)]
                    if let Some((tx, rx)) = hold {
                        let _ = tx.send(());
                        let _ = tokio::time::timeout(Duration::from_secs(12), rx).await;
                    }
                    let mut read = disk::Disk::default().start(operation);
                    while let Some(update) = read.next().await {
                        if panel.submit(Input::Local(scope, update)).is_err() {
                            break;
                        }
                    }
                })
            }
            Binding::Remote {
                link: LinkState::Ready(session),
                ..
            } => {
                let tx = self.tx.clone();
                let home = f.seen.get(&scope.pane).and_then(|s| s.home.clone());
                let page = self.file_page(scope.pane, session, false);
                tokio::spawn(async move {
                    let result = async {
                        let page = page?;
                        let home = match home {
                            Some(home) => Ok(home),
                            None => {
                                let home = page.page.home().await;
                                if let Ok(value) = &home {
                                    let _ = tx
                                        .send(Work::Files(Box::new(Message::Home(
                                            scope.pane,
                                            session,
                                            value.clone(),
                                        ))))
                                        .await;
                                }
                                home
                            }
                        };
                        let path = match path {
                            Path::Home => home?,
                            Path::Remote(path) => path,
                            _ => return Err(FileError::Stale),
                        };
                        page.page.list(path).await
                    }
                    .await;
                    let _ = panel.submit(Input::Remote(scope, result));
                })
            }
            _ => {
                let _ = panel.submit(Input::FailedRead(scope, "files.disconnected"));
                return;
            }
        };
        self.files.as_mut().unwrap().reader = Some((scope, task));
    }

    pub(super) fn file_job(&mut self, job: Job) {
        let Some(f) = self.files.as_mut() else { return };
        match job.work {
            Task::CleanAbandoned => {
                let copies = f.provider.copies.clone();
                tokio::task::spawn_blocking(move || {
                    let _ = copies.clean();
                });
            }
            Task::Unavailable => {
                f.unavailable = true;
                f.cancel_read();
                f.provider.release_page(None);
                f.native.clear();
                f.actions.lock().unwrap().clear();
            }
            Task::Read {
                scope,
                binding,
                path,
                previous,
            } => self.file_list(scope, binding, path, previous),
            Task::CancelRead(scope) => {
                if f.reader.as_ref().is_some_and(|(s, _)| *s == scope) {
                    f.cancel_read();
                }
            }
            Task::Retired(pane) => self.files_retired(pane),
            Task::Cancel(id) => {
                if let Some(cancel) = f.actions.lock().unwrap().remove(&id) {
                    let _ = cancel.send(());
                }
                if let Some((pane, _, trash)) = f.native.get(&id) {
                    self.shared.events.notify(
                        *pane,
                        "files",
                        serde_json::json!({"kind":"cancelNative","request":id}),
                    );
                    // A move already accepted by the OS may still report
                    // success. The panel will refresh, never count it twice.
                    if !trash {
                        f.native.remove(&id);
                    }
                }
            }
            Task::Native { .. } | Task::Trash { .. } => self.native_file_action(job),
            Task::Release(token) => f.provider.copies.release(token),
            Task::VerifyTrash { item, .. } => {
                let Some(receipt) = job.receipt else { return };
                f.track(receipt.id(),move |mut stop| async move {
                    let disk = disk::Disk::default();
                    tokio::select! {
                        _ = &mut stop => (),
                        result = disk.verify_trash(item) => { let _ = receipt.reply(Reply::Verified(result)); }
                    }
                });
            }
            Task::Mutate(request) => {
                let Some(receipt) = job.receipt else { return };
                if let Some(op) = panel::local_change(&request) {
                    f.local_change(op, receipt);
                } else if let Binding::Remote {
                    link: LinkState::Ready(id),
                    ..
                } = request.binding
                {
                    let page = self.file_page(request.scope.pane, id, true);
                    let bridge = self.files.as_ref().unwrap();
                    bridge.track(receipt.id(), move |mut stop| async move {
                        let answer = match page {
                            Ok(page) => {
                                let call = panel::remote_change(&request, id, &page.page);
                                tokio::pin!(call);
                                tokio::select! {
                                    answer = &mut call => answer,
                                    _ = &mut stop => { page.registry.cancel(page.root); call.await }
                                }
                            }
                            Err(error) => {
                                Answer::Refused(files::remote_error(request.context(), &error))
                            }
                        };
                        let _ = receipt.reply(Reply::Change(answer));
                    });
                } else {
                    let _ = receipt.reply(Reply::Change(Answer::Refused("files.stale")));
                }
            }
            Task::Preview { ref file, .. } | Task::Export { ref file, .. } => {
                let pane = file.scope.pane;
                let copies = f.provider.copies.clone();
                let page = match file.binding {
                    Binding::Remote {
                        link: LinkState::Ready(id),
                        ..
                    } => Some(self.file_page(pane, id, false)),
                    _ => None,
                };
                let Some(receipt) = job.receipt else { return };
                self.files
                    .as_ref()
                    .unwrap()
                    .track(receipt.id(), move |mut stop| async move {
                        let id = receipt.id();
                        let read = copies.begin(pane, id);
                        let action = async {
                            match (job.work, page) {
                                (
                                    Task::Preview {
                                        file, confirmed, ..
                                    },
                                    None,
                                ) => {
                                    let Identity::Local(item) = file.item.identity else {
                                        return Reply::Preview(Err("files.stale"));
                                    };
                                    let reply = disk::Disk::default()
                                        .start(disk::Operation::Preview { item, confirmed })
                                        .read()
                                        .await;
                                    Reply::Preview(reply.map_err(|e| e.message(Context::Read)))
                                }
                                (
                                    Task::Preview {
                                        file, confirmed, ..
                                    },
                                    Some(Ok(p)),
                                ) => {
                                    panel::remote_preview(
                                        &file,
                                        p.session,
                                        &p.page,
                                        id,
                                        confirmed,
                                        |_| {},
                                    )
                                    .await
                                }
                                (Task::Preview { .. }, Some(Err(e))) => {
                                    Reply::Preview(Err(files::remote_error(Context::Read, &e)))
                                }
                                (Task::Export { file, name, .. }, Some(Ok(p))) => Reply::Export(
                                    panel::export(&file, p.session, &p.page, id, name).await,
                                ),
                                (Task::Export { .. }, Some(Err(e))) => {
                                    Reply::Export(Err(files::remote_error(Context::Read, &e)))
                                }
                                _ => Reply::Export(Err("files.stale")),
                            }
                        };
                        let answer =
                            tokio::select! { _ = &mut stop => return, answer = action => answer };
                        let token = match &answer {
                            Reply::Stored { token, .. } | Reply::Export(Ok(token)) => Some(*token),
                            _ => None,
                        };
                        if let Some(t) = token
                            && !read.keep(t)
                        {
                            return;
                        }
                        if receipt.reply(answer).is_err()
                            && let Some(t) = token
                        {
                            copies.release(t);
                        }
                    });
            }
            Task::Child { pane, session, .. } | Task::Inspect { pane, session, .. } => {
                let page = self.file_page(pane, session, false);
                let Some(receipt) = job.receipt else { return };
                let bridge = self.files.as_ref().unwrap();
                bridge.track(receipt.id(), move |mut stop| async move {
                    let operation = async {
                        match job.work {
                            Task::Child { path, server, .. } => {
                                let result = async {
                                    let p = page?;
                                    let child = p.page.list(path).await?;
                                    if !server.same_servers(&child.server) {
                                        return Err(FileError::OtherServer);
                                    }
                                    Ok(child)
                                }
                                .await;
                                Reply::Child(
                                    result.map_err(|e| files::remote_error(Context::List, &e)),
                                )
                            }
                            Task::Inspect {
                                directory,
                                server,
                                names,
                                ..
                            } => Reply::Inspected(match page {
                                Ok(p) => panel::inspect(&p.page, directory, server, names).await,
                                Err(e) => Err(files::remote_error(Context::Attributes, &e)),
                            }),
                            _ => unreachable!(),
                        }
                    };
                    tokio::select! {
                        _ = &mut stop => (),
                        reply = operation => { let _ = receipt.reply(reply); }
                    }
                });
            }
            Task::Discard { .. } => {
                let queue = f.queue.clone();
                tokio::spawn(async move {
                    let _ = job.discard(&queue).await;
                });
            }
        }
    }
}
