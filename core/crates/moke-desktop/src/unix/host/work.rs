// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What can take as long as a disk, a keyring or a server runs away from the window, which goes
//! on with every other session meanwhile. Whatever comes back is taken only by the request that
//! still waits for it.
use super::*;
use std::pin::Pin;

type Job = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Runs one job after the other, in the order they came.
pub(super) struct Line {
    jobs: mpsc::UnboundedSender<Job>,
    task: tokio::task::JoinHandle<()>,
}

impl Line {
    pub fn new(runtime: &tokio::runtime::Handle) -> Self {
        let (jobs, mut next) = mpsc::unbounded_channel::<Job>();
        let task = runtime.spawn(async move {
            while let Some(job) = next.recv().await {
                job.await
            }
        });
        Self { jobs, task }
    }
    pub fn push(&self, job: impl Future<Output = ()> + Send + 'static) {
        let _ = self.jobs.send(Box::pin(job));
    }
    /// Returns once everything that was accepted is done.
    pub async fn finish(self) {
        drop(self.jobs);
        let _ = self.task.await;
    }
}

/// A defect in one request must not take the ones behind it along.
pub(super) async fn guarded<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    tokio::spawn(work).await.unwrap_or(Err("panic"))
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or(Err("panic"))
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    /// Hosts and keys are read and changed in the order that was asked for: a list that is asked
    /// for after a change shows it, and of two changes the first one is made.
    pub(super) fn directory(&self, c: Command, rejected: Option<Arc<Login>>) {
        let catalog = self.desktop.catalog.clone();
        let files = self.options.files.clone();
        let shared = self.shared.clone();
        self.directory.push(async move {
            let id = c.id;
            let result = guarded(async move {
                if c.cancel.load(Ordering::Acquire) {
                    return Err("cancelled");
                }
                match c.op {
                    Op::Hosts => {
                        let list = catalog.list().await?;
                        blocking(move || Ok(files.host_menu(list))).await
                    }
                    Op::SaveHost => catalog.save_with(&c.args, c.password, &c.cancel).await,
                    Op::SaveKey => {
                        let key = *c.key.ok_or("invalid")?;
                        catalog.save_key(key, &c.cancel).await
                    }
                    Op::ClearFingerprint => {
                        let login = rejected.ok_or("stale")?;
                        login.clear_rejected(&c.args, &c.cancel).await?;
                        return Ok(None);
                    }
                    _ => catalog.command(c.op, &c.args, &c.cancel).await,
                }
                .map(Some)
            });
            shared.events.complete(id, result.await);
        });
    }

    /// Settings and reports, in the order that was asked for.
    pub(super) fn settings(&self, c: Command) {
        let files = self.options.files.clone();
        let isolated = self.isolated_home.is_some();
        let shared = self.shared.clone();
        let tx = self.tx.clone();
        self.settings.push(async move {
            let (id, op) = (c.id, c.op);
            let result = blocking(move || {
                if c.cancel.load(Ordering::Acquire) {
                    return Err("cancelled");
                }
                files.command(op, &c.args, isolated)
            });
            let result = result.await;
            // The window takes the new values before the request is answered.
            if let (Op::Settings | Op::Set, Ok(data)) = (op, &result)
                && tx.send(Work::Settings(id, data.clone())).await.is_ok()
            {
                return;
            }
            shared.events.complete(id, result.map(Some));
        });
    }

    /// Ends a pane away from the window. A command is answered when nothing is left of it.
    pub(super) fn retire(&mut self, mut pane: Pane, command: Option<u64>) {
        let previous = pane.previous.take().map(|p| p.end(self.desktop));
        let ending = pane.end(self.desktop);
        let shared = self.shared.clone();
        self.ending.spawn(async move {
            let (result, _) = tokio::join!(ending, async {
                if let Some(previous) = previous {
                    let _ = previous.await;
                }
            });
            if let Some(id) = command {
                let done = result.map(|()| Some(json!({"undo":false})));
                shared.events.complete(id, done);
            }
        });
    }

    /// What runs in the shells of this computer. What closing a session on a host ends is known
    /// from its row.
    pub(super) fn foreground(&mut self, c: &Command) -> Result<()> {
        let view = c.view;
        if view != 0
            && !self.panes.contains_key(&view)
            && !self.failed.contains_key(&view)
            && !self.starting.contains_key(&view)
        {
            return Err("missing");
        }
        let panes = self.panes.values_mut();
        let asked: Vec<_> = panes
            .filter(|p| !self.hidden.contains_key(&p.view) && (view == 0 || p.view == view))
            .filter(|p| p.remote.is_none())
            .map(|p| (tokio::spawn(p.foreground()), p.process.clone()))
            .collect();
        let shared = self.shared.clone();
        let id = c.id;
        tokio::spawn(async move {
            let (mut running, mut unknown) = (0, 0);
            let mut program = None;
            for (one, process) in asked {
                match one.await.unwrap_or(Foreground::Unknown) {
                    Foreground::Running => {
                        running += 1;
                        if let Some(process) = process.filter(|_| view != 0) {
                            program = process.program().await;
                        }
                    }
                    Foreground::Unknown => unknown += 1,
                    Foreground::Idle => (),
                }
            }
            let state = match (running, unknown) {
                (0, 0) => "idle",
                (0, _) => "unknown",
                _ => "running",
            };
            let data = json!({"running":running,"unknown":unknown,"state":state,
                "program":program.unwrap_or_default()});
            shared.events.complete(id, Ok(Some(data)));
        });
        Ok(())
    }
}
