// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{volume::Volume, *};
use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Condvar, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Notify, mpsc};

const LIMIT: Duration = Duration::from_secs(2);
const COMMIT: Duration = Duration::from_secs(30);
const REPORT: Duration = Duration::from_millis(100);

#[derive(Default)]
struct State {
    revision: u64,
    listing: Weak<Control>,
}
impl State {
    fn invalidate(&mut self) {
        self.revision += 1;
        if let Some(old) = self.listing.upgrade() {
            old.cancel();
        }
    }
}

#[derive(Default)]
pub struct Disk(Mutex<State>);

impl Disk {
    pub fn invalidate(&self) {
        self.0.lock().unwrap().invalidate()
    }

    pub fn start(&self, op: Operation) -> Request {
        self.dispatch(op, LIMIT, platform::run)
    }

    pub(super) fn dispatch(
        &self,
        op: Operation,
        limit: Duration,
        run: impl FnOnce(Operation, &Work) -> Result<()> + Send + 'static,
    ) -> Request {
        let control = Arc::new(Control::default());
        let revision = {
            let mut state = self.0.lock().unwrap();
            if matches!(
                op,
                Operation::List(_) | Operation::Refresh(_) | Operation::Roots
            ) {
                state.invalidate();
                state.listing = Arc::downgrade(&control);
            }
            state.revision
        };
        let mutation = matches!(
            op,
            Operation::Create { .. }
                | Operation::Rename { .. }
                | Operation::Copy { .. }
                | Operation::Remove(_)
        );
        Self::request(control, revision, mutation, limit, move |work| {
            work.enter(op.volume())?;
            run(op, work)
        })
    }
    fn request(
        control: Arc<Control>,
        revision: u64,
        mutation: bool,
        limit: Duration,
        run: impl FnOnce(&Work) -> Result<()> + Send + 'static,
    ) -> Request {
        let (tx, rx) = mpsc::channel(8);
        control.resume(limit);
        let request = Request {
            control: control.clone(),
            rx,
            revision,
            mutation,
            stopping: std::sync::OnceLock::new(),
            done: false,
        };
        // Neither the host loop nor runtime shutdown waits for a system call.
        let _ = std::thread::Builder::new()
            .name("disk".into())
            .spawn(move || {
                let work = Work {
                    control,
                    limit,
                    tx,
                    turn: Cell::default(),
                    reported: Cell::new(None),
                };
                let result = run(&work);
                let removed = work.control.removed.load(Ordering::Acquire);
                let result = result.and(work.pause());
                // Cancellation stops work, not its receipt. The volume turn
                // has already been released, and dropping Request wakes send.
                let _ = work.tx.blocking_send(Update::Finished { result, removed });
            });
        request
    }

    /// Run one bounded step of a directory transfer under the normal
    /// volume quota and inactivity deadline. Dropping it cancels the step.
    pub(super) async fn step<T: Send + 'static>(
        path: PathBuf,
        mutation: bool,
        op: impl FnOnce(&Work) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (send, receive) = tokio::sync::oneshot::channel();
        let mut request = Self::request(Arc::default(), 0, mutation, LIMIT, move |work| {
            work.enter(volume::lookup(&path))?;
            let value = op(work)?;
            send.send(value).map_err(|_| Error::Cancelled)
        });
        match request.next().await {
            Some(Update::Finished { result, .. }) => result?,
            _ => return Err(Error::Io),
        }
        receive.await.map_err(|_| Error::Io)
    }
}

const PREPARING: u8 = 0;
const PUBLISHING: u8 = 1;
const PUBLISHED: u8 = 2;

#[derive(Default)]
struct Control {
    publication: AtomicU8,
    signal: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    deadline: Mutex<Option<Instant>>,
    cancelled: AtomicBool,
    wake: Notify,
    removed: AtomicU64,
    backup: Mutex<Option<PathBuf>>,
}
impl Control {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.wake.notify_one();
        let wake = self.signal.lock().unwrap().take();
        if let Some(wake) = wake {
            wake();
        }
    }
    fn expired(&self) -> bool {
        self.deadline
            .lock()
            .unwrap()
            .is_some_and(|end| Instant::now() >= end)
    }
    fn check(&self) -> Result<()> {
        let phase = self.publication.load(Ordering::Acquire);
        if phase == PUBLISHED {
            return Ok(());
        }
        if phase == PREPARING && self.cancelled.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else if self.expired() {
            Err(Error::Timeout)
        } else {
            Ok(())
        }
    }
    fn resume(&self, limit: Duration) {
        let mut deadline = self.deadline.lock().unwrap();
        let next = Instant::now() + limit;
        if deadline.replace(next).is_none_or(|old| next < old) {
            self.wake.notify_one();
        }
    }
}

/// One revision for all blocks and its subsequent change notification.
pub struct Request {
    control: Arc<Control>,
    revision: u64,
    rx: mpsc::Receiver<Update>,
    mutation: bool,
    stopping: std::sync::OnceLock<Instant>,
    done: bool,
}
impl Request {
    /// A replacement or case-only rename can leave the previous file here.
    /// A failed in-place write leaves the complete new contents instead.
    /// Check even after success: removing a backup can fail. After a timeout
    /// the operation may still be pending. Relist before recovery.
    pub fn backup_path(&self) -> Option<PathBuf> {
        self.control.backup.lock().unwrap().clone()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn cancel(&self) {
        if self.mutation {
            self.stopping.get_or_init(|| Instant::now() + LIMIT);
        }
        self.control.cancel()
    }

    pub async fn next(&mut self) -> Option<Update> {
        if self.done {
            return None;
        }
        let result = loop {
            if let Some(end) = self.stopping.get() {
                // Ignore buffered progress. Only the worker knows how many
                // removals completed before it observed the cancellation.
                match tokio::time::timeout_at((*end).into(), self.rx.recv()).await {
                    Ok(Some(done @ Update::Finished { .. })) => break Ok(done),
                    Ok(Some(_)) => continue,
                    Ok(None) => break Err(Error::Io),
                    Err(_) if self.control.publication.load(Ordering::Acquire) == PUBLISHED => {
                        break Ok(Update::Finished {
                            result: Ok(()),
                            removed: self.control.removed.load(Ordering::Acquire),
                        });
                    }
                    Err(_) => break Err(Error::Timeout),
                }
            }
            if let Err(error) = self.control.check() {
                if self.stopping.get().is_some() {
                    continue;
                }
                break Err(error);
            }
            let end = *self.control.deadline.lock().unwrap();
            // Closing a file after a successful rename can itself stall.
            // Do not wait on an expired timer or undo known publication.
            if end.is_some_and(|t| Instant::now() >= t)
                && self.control.publication.load(Ordering::Acquire) == PUBLISHED
            {
                break Ok(Update::Finished {
                    result: Ok(()),
                    removed: self.control.removed.load(Ordering::Acquire),
                });
            }
            tokio::select! {
                _=self.control.wake.notified()=>continue,
                _=async {if let Some(t)=end{tokio::time::sleep_until(t.into()).await}},if end.is_some()=>continue,
                item=self.rx.recv()=> {
                    if self.mutation {
                        if self.stopping.get().is_some() && !matches!(item, None | Some(Update::Finished{..})) {continue;}
                        break item.ok_or(Error::Io)
                    }
                    break self.control.check().and(item.ok_or(Error::Io))
                },
            }
        };
        let update = result.unwrap_or_else(|e| Update::Finished {
            result: Err(e),
            removed: self.control.removed.load(Ordering::Acquire),
        });
        if matches!(update, Update::Finished { .. }) {
            self.done = true;
            self.rx.close();
            self.cancel();
        }
        Some(update)
    }
}
impl Drop for Request {
    fn drop(&mut self) {
        self.cancel()
    }
}

// Two simultaneous blocking steps per volume. Normal jobs share the turns
// at progress boundaries. Only two *stalled* steps cause Busy. Admitting
// unlimited simultaneous syscalls could strand all of them at once.
#[derive(Default)]
struct Lane {
    queue: Mutex<VecDeque<Arc<Control>>>,
    changed: Condvar,
}
type Lanes = Mutex<HashMap<Volume, Weak<Lane>>>;
static LANES: LazyLock<Lanes> = LazyLock::new(Default::default);

impl Lane {
    fn for_volume(volume: Volume) -> Arc<Self> {
        let mut lanes = LANES.lock().unwrap();
        if let Some(lane) = lanes.get(&volume).and_then(Weak::upgrade) {
            return lane;
        }
        lanes.retain(|_, lane| lane.strong_count() != 0);
        let lane = Arc::new(Self::default());
        lanes.insert(volume, Arc::downgrade(&lane));
        lane
    }

    fn acquire(self: &Arc<Self>, work: &Work, cleanup: bool) -> Result<()> {
        let mut q = self.queue.lock().unwrap();
        q.push_back(work.control.clone());
        loop {
            let error = if !cleanup && work.control.cancelled.load(Ordering::Acquire) {
                Error::Cancelled
            } else if q.iter().take(2).any(|a| Arc::ptr_eq(a, &work.control)) {
                work.control.resume(work.limit);
                work.turn.set(Some(self.clone()));
                return Ok(());
            } else if q.iter().take(2).all(|a| a.expired()) {
                Error::Busy
            } else {
                q = self
                    .changed
                    .wait_timeout(q, Duration::from_millis(25))
                    .unwrap()
                    .0;
                continue;
            };
            q.retain(|a| !Arc::ptr_eq(a, &work.control));
            self.changed.notify_all();
            return Err(error);
        }
    }

    fn leave(&self, control: &Arc<Control>) {
        self.queue
            .lock()
            .unwrap()
            .retain(|c| !Arc::ptr_eq(c, control));
        self.changed.notify_all();
    }
}

pub(super) struct Work {
    control: Arc<Control>,
    tx: mpsc::Sender<Update>,
    limit: Duration,
    turn: Cell<Option<Arc<Lane>>>,
    reported: Cell<Option<Instant>>,
}

impl Drop for Work {
    fn drop(&mut self) {
        self.control.signal.lock().unwrap().take();
        if let Some(lane) = self.turn.take() {
            lane.leave(&self.control);
        }
    }
}

impl Work {
    #[cfg(windows)]
    pub(super) fn backup(&self, path: Option<PathBuf>) {
        *self.control.backup.lock().unwrap() = path;
    }

    pub(super) fn check(&self) -> Result<()> {
        // The receiver waits for a pending publication; the worker may
        // still abandon it up to the last check before the system call.
        if self.control.publication.load(Ordering::Acquire) == PUBLISHING
            && self.control.cancelled.load(Ordering::Acquire)
        {
            return Err(Error::Cancelled);
        }
        self.control.check()
    }

    fn pause(&self) -> Result<()> {
        let result = self.check();
        if let Some(lane) = self.turn.take() {
            lane.leave(&self.control);
        }
        *self.control.deadline.lock().unwrap() = None;
        result
    }
    fn enter(&self, volume: Volume) -> Result<()> {
        self.pause()?;
        Lane::for_volume(volume).acquire(self, false)
    }

    /// Destruction may follow a cancelled or failed source read. Never
    /// hold a source turn while unlinking a staging file on the destination.
    pub(super) fn cleanup(&self, id: u64) -> Result<()> {
        let dest = Lane::for_volume(Volume::Known(id));
        if let Some(current) = self.turn.take() {
            if Arc::ptr_eq(&current, &dest) {
                self.turn.set(Some(current));
                return Ok(());
            }
            current.leave(&self.control);
        }
        *self.control.deadline.lock().unwrap() = None;
        dest.acquire(self, true)
    }

    /// Charge source reads to their volume, never to the copy destination.
    pub(super) fn source(&self, path: &Path) -> Result<()> {
        self.enter(volume::lookup(path))
    }

    pub(super) fn on_volume(&self, id: u64) -> Result<()> {
        self.enter(Volume::Known(id))
    }

    /// Call after completing a step, never just for polling a stuck operation.
    pub(super) fn progress(&self) -> Result<()> {
        self.check()?;
        if let Some(lane) = self.turn.take() {
            let waiting = lane.queue.lock().unwrap().len() > 2;
            if waiting {
                lane.leave(&self.control);
                *self.control.deadline.lock().unwrap() = None;
                return lane.acquire(self, false);
            }
            self.turn.set(Some(lane));
            self.control.resume(self.limit);
        }
        Ok(())
    }

    /// The callback owns a handle to the cancellation event and may only
    /// signal it, without waiting for the disk or the worker thread.
    pub(super) fn on_cancel(&self, wake: impl FnOnce() + Send + 'static) -> Result<()> {
        let mut slot = self.control.signal.lock().unwrap();
        self.check()?;
        *slot = Some(Box::new(wake));
        Ok(())
    }

    /// Only for the final, irreversible step. Once it has started, cancellation
    /// cannot establish the outcome. Let a successful return win, including
    /// over a deadline crossed while the receiver was not polling.
    pub(super) fn publish(&self, step: impl FnOnce() -> Result<()>) -> Result<()> {
        // Never yield a turn between the final identity check and the syscall.
        self.check()?;
        self.control.resume(COMMIT);
        self.control
            .publication
            .store(PUBLISHING, Ordering::Release);
        if self.control.cancelled.load(Ordering::Acquire) {
            self.control.publication.store(PREPARING, Ordering::Release);
            return Err(Error::Cancelled);
        }
        let result = step();
        self.control.publication.store(
            if result.is_ok() { PUBLISHED } else { PREPARING },
            Ordering::Release,
        );
        result
    }

    /// An in-place publication has already changed the destination. Give
    /// each completed span a fresh flush budget without honoring cancellation.
    #[cfg(windows)]
    pub(super) fn published_span(&self) -> Result<()> {
        self.control.check()?;
        self.control.resume(COMMIT);
        Ok(())
    }

    /// A single uninterruptible flush can take longer than a block.
    /// It is intermediate work and can still be cancelled before publication.
    pub(super) fn commit<T>(&self, step: impl FnOnce() -> Result<T>) -> Result<T> {
        self.progress()?;
        self.control.resume(COMMIT);
        let result = step();
        self.check()?;
        self.control.resume(self.limit);
        result
    }

    fn send(&self, mut update: Update) -> Result<()> {
        loop {
            self.check()?;
            match self.tx.try_send(update) {
                Ok(()) => return Ok(()),
                Err(mpsc::error::TrySendError::Closed(_)) => return Err(Error::Cancelled),
                Err(mpsc::error::TrySendError::Full(value)) => {
                    update = value;
                    std::thread::park_timeout(Duration::from_millis(2));
                }
            }
        }
    }

    pub(super) fn emit(&self, update: Update) -> Result<()> {
        self.progress()?;
        let update = match self.tx.try_send(update) {
            Ok(()) => return Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => return Err(Error::Cancelled),
            Err(mpsc::error::TrySendError::Full(value)) => value,
        };
        // Backpressure belongs to the consumer, not to the volume.
        let lane = self.turn.take();
        if let Some(lane) = &lane {
            lane.leave(&self.control);
        }
        *self.control.deadline.lock().unwrap() = None;
        self.send(update)?;
        if let Some(lane) = lane {
            lane.acquire(self, false)?;
        }
        Ok(())
    }

    pub(super) fn removed(&self) -> Result<()> {
        let count = self.control.removed.fetch_add(1, Ordering::AcqRel) + 1;
        if self.control.publication.load(Ordering::Acquire) != PREPARING {
            return Ok(());
        }
        self.report(Update::Removed(count))
    }
    pub(super) fn copied(&self, bytes: u64) -> Result<()> {
        self.report(Update::Copied(bytes))
    }
    fn report(&self, update: Update) -> Result<()> {
        self.progress()?;
        if self.reported.get().is_none_or(|t| t.elapsed() >= REPORT) {
            let _ = self.tx.try_send(update);
            self.reported.set(Some(Instant::now()));
        }
        Ok(())
    }

    /// Arm before the first directory read. The monitor retains any event
    /// during enumeration, even when the consumer is slow.
    pub(super) fn list<M>(
        &self,
        dir: Directory,
        arm: impl FnOnce() -> Result<M>,
        read: impl FnOnce() -> Result<()>,
        wait: impl FnOnce(M) -> Result<()>,
    ) -> Result<()> {
        self.on_volume(dir.id.volume)?;
        let monitor = match arm() {
            Ok(m) => Some(m),
            Err(Error::Unsupported) => None,
            Err(e) => return Err(e),
        };
        self.emit(Update::Opened(dir))?;
        read()?;
        self.pause()?;
        self.emit(Update::Listed {
            watching: monitor.is_some(),
        })?;
        if let Some(m) = monitor {
            wait(m)?;
            self.emit(Update::Changed)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
