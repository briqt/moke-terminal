// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Notify, Semaphore, mpsc};

const LIMIT: Duration = Duration::from_secs(2);

// Even resolving a path to a volume can hang. Share the bound across
// aliases and keep the permit with the actual syscall, not its waiter.
static SLOTS: Semaphore = Semaphore::const_new(2);

#[derive(Default)]
struct State {
    revision: u64,
    listing: Weak<Control>,
    watch: Weak<Control>,
}
impl State {
    fn invalidate(&mut self) {
        self.revision += 1;
        for request in [&self.listing, &self.watch]
            .into_iter()
            .filter_map(Weak::upgrade)
        {
            request.cancel();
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
        self.dispatch(op, LIMIT, &SLOTS, platform::run)
    }

    fn dispatch(
        &self,
        op: Operation,
        limit: Duration,
        slots: &'static Semaphore,
        run: impl FnOnce(Operation, &Work) -> Result<()> + Send + 'static,
    ) -> Request {
        let control = Arc::new(Control::default());
        let revision = {
            let mut state = self.0.lock().unwrap();
            match &op {
                Operation::Roots | Operation::List(_) => {
                    state.invalidate();
                    state.listing = Arc::downgrade(&control);
                }
                Operation::Watch(_) => {
                    if let Some(old) = state.watch.upgrade() {
                        old.cancel()
                    }
                    state.watch = Arc::downgrade(&control);
                }
                _ => (),
            }
            state.revision
        };
        let deadline = Instant::now() + limit;
        let (tx, rx) = mpsc::channel(8);
        let request = Request {
            control: control.clone(),
            rx,
            revision,
            deadline: Some(deadline),
            done: false,
        };
        let Ok(slot) = slots.try_acquire() else {
            let _ = tx.try_send(Update::Finished {
                result: Err(Error::Busy),
                removed: 0,
            });
            return request;
        };
        let work = Work {
            control,
            tx,
            slot: std::cell::RefCell::new(Some(slot)),
            deadline,
        };
        // Do not use the runtime's blocking pool. A stalled network volume
        // must not delay runtime shutdown or unrelated terminal work.
        let _ = std::thread::Builder::new()
            .name("disk".into())
            .spawn(move || {
                let result = work.check().and_then(|_| run(op, &work));
                let removed = work.control.removed.load(Ordering::Acquire);
                work.slot.take();
                let _ = work.send(Update::Finished { result, removed });
            });
        request
    }
}

#[derive(Default)]
struct Control {
    cancelled: AtomicBool,
    wake: Notify,
    removed: AtomicU64,
}
impl Control {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.wake.notify_one();
    }
    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// A stream belongs to one revision. Always check cancellation again after
/// receiving, including when a complete listing was already buffered.
pub struct Request {
    control: Arc<Control>,
    revision: u64,
    rx: mpsc::Receiver<Update>,
    deadline: Option<Instant>,
    done: bool,
}
impl Request {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn cancel(&self) {
        self.control.cancel()
    }

    pub async fn next(&mut self) -> Option<Update> {
        if self.done {
            return None;
        }
        let result = if self.control.cancelled() {
            Err(Error::Cancelled)
        } else {
            tokio::select! {
                biased;
                _=self.control.wake.notified()=>Err(Error::Cancelled),
                _=async {if let Some(end)=self.deadline{tokio::time::sleep_until(end.into()).await}},if self.deadline.is_some()=>Err(Error::Timeout),
                item=self.rx.recv()=>item.ok_or(Error::Io),
            }
        };
        let result = if self.control.cancelled() {
            Err(Error::Cancelled)
        } else {
            result
        };
        let update = result.unwrap_or_else(|e| Update::Finished {
            result: Err(e),
            removed: self.control.removed.load(Ordering::Acquire),
        });
        match update {
            Update::Watching => self.deadline = None,
            Update::Finished { .. } => {
                self.done = true;
                self.rx.close();
                self.cancel();
            }
            _ => (),
        }
        Some(update)
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.cancel()
    }
}

pub(super) struct Work {
    control: Arc<Control>,
    tx: mpsc::Sender<Update>,
    slot: std::cell::RefCell<Option<tokio::sync::SemaphorePermit<'static>>>,
    deadline: Instant,
}

impl Work {
    pub(super) fn check(&self) -> Result<()> {
        if self.control.cancelled() {
            return Err(Error::Cancelled);
        }
        if self.slot.borrow().is_some() && Instant::now() >= self.deadline {
            return Err(Error::Timeout);
        }
        Ok(())
    }

    fn send(&self, mut update: Update) -> Result<()> {
        loop {
            if self.control.cancelled() {
                return Err(Error::Cancelled);
            }
            match self.tx.try_send(update) {
                Ok(()) => return Ok(()),
                Err(mpsc::error::TrySendError::Closed(_)) => return Err(Error::Cancelled),
                Err(mpsc::error::TrySendError::Full(value)) => {
                    if Instant::now() >= self.deadline {
                        return Err(Error::Timeout);
                    }
                    update = value;
                    std::thread::park_timeout(Duration::from_millis(1));
                }
            }
        }
    }

    pub(super) fn emit(&self, update: Update) -> Result<()> {
        self.check()?;
        if matches!(update, Update::Watching) {
            // Only the wait on an installed notification remains.
            self.slot.take();
        }
        self.send(update)
    }

    pub(super) fn removed(&self) -> Result<()> {
        let count = self.control.removed.fetch_add(1, Ordering::AcqRel) + 1;
        self.check()?;
        let _ = self.tx.try_send(Update::Removed(count));
        Ok(())
    }
}
