// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Process APIs can stall indefinitely. Only bounded, detached OS threads
//! call them. The runtime owns the deadline and can drop a receiver at once.
use super::*;
use crate::{
    preferences::Job,
    shell::{self, Foreground},
};
use std::{pin::Pin, sync::atomic::AtomicUsize, task::Poll, time::Duration};
use tokio::time::Instant;

pub(super) type Task<T> = Pin<Box<dyn Future<Output = T>>>;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
const LIMIT: Duration = Duration::from_millis(300);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

fn bounded<T: Send + 'static>(work: impl FnOnce(Instant) -> T + Send + 'static) -> Task<Option<T>> {
    let until = Instant::now() + LIMIT;
    if ACTIVE
        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < 6).then_some(n + 1)
        })
        .is_err()
    {
        return Box::pin(async { None });
    }
    let slot = Slot;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let _ = std::thread::Builder::new()
        .name("foreground".into())
        .spawn(move || {
            let _slot = slot;
            if !tx.is_closed() && Instant::now() < until {
                timing::mark("sample.begin");
                let result = work(until);
                timing::mark("sample.end");
                let _ = tx.send(result);
            }
        });
    Box::pin(async move {
        let result = tokio::time::timeout_at(until, rx).await.ok()?.ok()?;
        (Instant::now() <= until).then_some(result)
    })
}
#[derive(Clone, Copy)]
pub(super) struct Stamp {
    pub view: u64,
    owner: Option<u64>,
    epoch: u64,
}
impl Stamp {
    pub fn current(self, v: &View) -> bool {
        self.view == v.id
            && self.owner == v.shell.as_ref().map(|s| s.op.serial)
            && self.epoch == v.look.epoch
    }
}
pub(super) struct Target {
    stamp: Stamp,
    control: Option<Arc<moke_pty::Control>>,
    kind: String,
    starting: bool,
}
impl Target {
    pub fn new(v: &View) -> Self {
        Self {
            stamp: Stamp {
                view: v.id,
                owner: v.shell.as_ref().map(|s| s.op.serial),
                epoch: v.look.epoch,
            },
            control: v.shell.as_ref().and_then(|s| s.control.clone()),
            kind: v.item["kind"].as_str().unwrap_or("").into(),
            starting: v.phase == "starting",
        }
    }
    fn inspect(&self, dir: bool) -> Foreground {
        match &self.control {
            Some(c) => shell::inspect(c, &self.kind, dir),
            None if self.starting || self.stamp.owner.is_some() => Foreground::unknown(),
            None => Foreground::default(),
        }
    }
}

pub(super) struct Batch {
    pub job: Job,
    pub targets: Vec<Stamp>,
    task: Task<Option<Vec<Foreground>>>,
}
impl Batch {
    pub fn new(job: Job, targets: Vec<Target>) -> Self {
        let dir = job.op != Op::Foreground;
        let cancel = job.cancel.clone();
        let ids = targets.iter().map(|t| t.stamp).collect();
        #[cfg(test)]
        let delay = job.args["fixture"] == "stalled";
        let task = bounded(move |until| {
            #[cfg(test)]
            if delay {
                std::thread::sleep(Duration::from_secs(3));
            }
            targets
                .into_iter()
                .map(|target| {
                    if cancel.load(Ordering::Acquire) || Instant::now() >= until {
                        Foreground::unknown()
                    } else {
                        target.inspect(dir)
                    }
                })
                .collect()
        });
        Self {
            job,
            targets: ids,
            task,
        }
    }
}
pub(super) async fn next(work: &mut Vec<Batch>) -> (Batch, Vec<Foreground>) {
    std::future::poll_fn(|cx| {
        for (i, pending) in work.iter_mut().enumerate() {
            if pending.job.cancel.load(Ordering::Acquire) {
                return Poll::Ready((work.swap_remove(i), vec![]));
            }
            if let Poll::Ready(samples) = pending.task.as_mut().poll(cx) {
                return Poll::Ready((work.swap_remove(i), samples.unwrap_or_default()));
            }
        }
        Poll::Pending
    })
    .await
}
impl View {
    pub(super) fn start_probe(&mut self) {
        self.look.due = None;
        if self.look.probe.is_some() {
            self.changed_io();
            return;
        }
        if self.shell.is_none() {
            return;
        }
        let target = Target::new(self);
        let epoch = target.stamp.epoch;
        let mut task = bounded(move |_| target.inspect(true));
        self.look.probe = Some(Box::pin(async move {
            (
                epoch,
                task.as_mut().await.unwrap_or_else(Foreground::unknown),
            )
        }));
    }
    pub(super) fn report_directory(&mut self, path: String) {
        // A newer prompt supersedes both periodic observations and any
        // earlier prompt awaiting its check for a foreground child.
        self.look.invalidate();
        self.look.reported = Some(path);
        self.start_probe();
    }
    pub(super) async fn sampled(&mut self, kernel: &Kernel, epoch: u64, result: Foreground) {
        if epoch != self.look.epoch {
            return;
        }
        self.look.probe = None;
        let running = !result.program.is_empty();
        if let Some(path) = self.look.reported.take()
            && !running
            && !result.unknown
        {
            self.status.directory = path;
            self.status.changed = true;
        }
        self.status.sample(result, self.on_show);
        if let Some(k) = self.shift_enter.take() {
            self.consumed.insert(k.vk);
            let input = if running {
                Input::Bytes(vec![10])
            } else {
                input::encode(k)
            };
            if let Err(e) = self.write(input).await {
                self.error(e)
            }
            for message in std::mem::take(&mut self.early) {
                if let Err(e) = self.action(kernel, message).await {
                    self.error(e)
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_observation_cannot_undo_new_directory() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            let (draw, _) = watch::channel(None);
            let mut v = View::new(Shared::new(Wake(0)), draw, Default::default());
            let stale = Target::new(&v).stamp;
            v.report_directory("new".into());
            let epoch = v.look.epoch;
            v.sampled(&kernel, epoch, Foreground::default()).await;
            assert!(!stale.current(&v));
            v.sampled(
                &kernel,
                stale.epoch,
                Foreground {
                    directory: Some("old".into()),
                    program: "old".into(),
                    unknown: false,
                },
            )
            .await;
            assert_eq!(v.status.place(), "new");
        });
    }
    #[test]
    fn stalled_probe_has_a_deadline_and_does_not_hold_runtime_shutdown() {
        let start = Instant::now();
        let kernel = Kernel::new();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        kernel.handle().block_on(async {
            let result = bounded(move |_| rx.recv_timeout(Duration::from_secs(6)).is_ok()).await;
            assert!(result.is_none());
            let _unanswered = bounded(move |_| std::thread::sleep(Duration::from_millis(750)));
        });
        drop(kernel);
        assert!(start.elapsed() < Duration::from_secs(2));
        let _ = tx.send(());
    }
}
