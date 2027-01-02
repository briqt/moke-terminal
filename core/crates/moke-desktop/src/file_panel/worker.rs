// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Command admission and failure use the same lock. No command accepted
//! before a worker failure can end up behind the last completion.
use super::*;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, Weak},
};

pub struct Job {
    pub work: Work,
    /// Present exactly for work with a request number. Hold through the
    /// actual operation. Dropping it is a lost reply, never a success.
    pub receipt: Option<Receipt>,
}

impl Work {
    fn serial(&self) -> Option<u64> {
        match self {
            Self::Mutate(request) => Some(request.id),
            Self::Native { id, .. }
            | Self::Trash { id, .. }
            | Self::VerifyTrash { id, .. }
            | Self::Preview { id, .. }
            | Self::Child { id, .. }
            | Self::Inspect { id, .. }
            | Self::Export { id, .. }
            | Self::Discard { id, .. } => Some(*id),
            Self::Folder(_)
            | Self::ForgetFolder(_)
            | Self::CleanAbandoned
            | Self::Unavailable
            | Self::Release(_)
            | Self::Read { .. }
            | Self::CancelRead(_)
            | Self::Cancel(_)
            | Self::Retired(_) => None,
        }
    }
}

/// A weak return address cannot keep a closed window alive.
#[must_use]
pub struct Receipt {
    id: u64,
    queue: Option<Weak<Queue>>,
}
impl Receipt {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn progress(&self, step: Answer) -> Result<()> {
        if !matches!(step, Answer::Removed(_) | Answer::Copied(_)) {
            return Err(INVALID);
        }
        let queue = self.queue.as_ref().and_then(Weak::upgrade).ok_or(CLOSED)?;
        queue.send(Dispatch::input(Input::Reply(self.id, Reply::Change(step))))
    }
    pub fn reply(mut self, reply: Reply) -> Result<()> {
        let id = self.id;
        let queue = self.queue.take().and_then(|q| q.upgrade()).ok_or(CLOSED)?;
        queue.send(Dispatch {
            command: None,
            pane: None,
            run: Box::new(move |w| {
                let now = w.app.now();
                let mut done = w.apply(Input::Reply(id, reply), now);
                // If a provider consumed its final receipt with the wrong
                // variant, it can no longer correct it. Settle conservatively.
                if w.pending.contains_key(&id) {
                    let lost = w.apply(Input::Timeout(id), now);
                    done.events.extend(lost.events);
                    done.work.extend(lost.work);
                    done.deadline = lost.deadline;
                }
                Some(done)
            }),
        })
    }
}
impl Drop for Receipt {
    fn drop(&mut self) {
        if let Some(queue) = self.queue.take().and_then(|q| q.upgrade()) {
            let _ = queue.send(Dispatch::input(Input::Timeout(self.id)));
        }
    }
}

const CLOSED: &str = "files.requestEnded";
type Apply = Box<dyn FnOnce(&mut Window) -> Option<Delivery> + Send>;
struct Dispatch {
    command: Option<u64>,
    pane: Option<PaneId>,
    run: Apply,
}
impl Dispatch {
    fn input(input: Input) -> Self {
        let command = if let Input::Command { id, .. } = &input {
            Some(*id)
        } else {
            None
        };
        let pane = match &input {
            Input::Session { pane, .. }
            | Input::Remove(pane)
            | Input::Show(Some(pane))
            | Input::Command { view: pane, .. } => Some(*pane),
            _ => None,
        };
        Self {
            command,
            pane,
            run: Box::new(move |w| Some(w.apply(input, w.app.now()))),
        }
    }
}
struct Queue(Mutex<Option<mpsc::Sender<Dispatch>>>);
impl Queue {
    fn send(&self, dispatch: Dispatch) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .ok_or(CLOSED)?
            .send(dispatch)
            .map_err(|_| CLOSED)
    }
}

pub struct Panel(Arc<Queue>);
impl Panel {
    pub fn start(
        app: Arc<Application>,
        zh: bool,
        deliver: impl FnMut(Delivery) + Send + 'static,
    ) -> std::io::Result<Option<Self>> {
        if !enabled() {
            return Ok(None);
        }
        Self::spawn(app, zh, deliver).map(Some)
    }
    pub(super) fn spawn(
        app: Arc<Application>,
        zh: bool,
        mut deliver: impl FnMut(Delivery) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Dispatch>();
        let queue = Arc::new(Queue(Mutex::new(Some(tx))));
        let address = Arc::downgrade(&queue);
        std::thread::Builder::new()
            .name("file-panel".into())
            .spawn(move || {
                let mut window = Window::new(app, zh);
                let mut publish = |mut delivery: Delivery| {
                    delivery.receipts = delivery
                        .work
                        .iter()
                        .map(|w| {
                            w.serial().map(|id| Receipt {
                                id,
                                queue: Some(address.clone()),
                            })
                        })
                        .collect();
                    deliver(delivery);
                };
                let mut current = None;
                let mut pane = None;
                let stopped = catch_unwind(AssertUnwindSafe(|| {
                    if window.app.take_cleanup() {
                        let mut startup = Delivery::default();
                        startup.work.push(Work::CleanAbandoned);
                        publish(startup);
                    }
                    for item in &rx {
                        current = item.command;
                        pane = item.pane;
                        if let Some(delivery) = (item.run)(&mut window) {
                            publish(delivery);
                        }
                        current = None;
                        pane = None;
                    }
                }));
                if stopped.is_ok() {
                    return;
                }
                if let Some(queue) = address.upgrade() {
                    queue.0.lock().unwrap().take();
                }
                let mut failed = window.retire_all();
                let mut commands: Vec<_> = current.into_iter().collect();
                let mut panes: std::collections::BTreeSet<_> = pane.into_iter().collect();
                for request in rx.try_iter() {
                    commands.extend(request.command);
                    panes.extend(request.pane);
                }
                for work in &failed.work {
                    if let Work::Retired(p) = work {
                        panes.remove(p);
                    }
                }
                failed.work.extend(panes.into_iter().map(Work::Retired));
                for id in commands {
                    publish(Delivery {
                        completed: Some((id, Err(CLOSED))),
                        ..Default::default()
                    });
                }
                publish(failed);
            })?;
        Ok(Self(queue))
    }
    /// Keep the worker alive until every removed pane reports Retired.
    pub fn submit(&self, input: Input) -> Result<()> {
        self.0.send(Dispatch::input(input))
    }
    #[cfg(test)]
    pub(super) fn probe<T: Send + 'static>(
        &self,
        apply: impl FnOnce(&mut Model) -> T + Send + 'static,
    ) -> Result<tokio::sync::oneshot::Receiver<T>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.0.send(Dispatch {
            command: None,
            pane: None,
            run: Box::new(move |w| {
                let _ = tx.send(apply(&mut w.browser));
                None
            }),
        })?;
        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_failed_worker_completes_admitted_commands_and_retires_each_pane_once() {
        let registry = Arc::new(Registry::default());
        let run = registry.start_queue("").unwrap();
        let (tx, rx) = mpsc::channel();
        let panel = Panel::spawn(Application::new(registry, run), true, move |d| {
            tx.send(d).unwrap()
        })
        .unwrap();
        let bound = Duration::from_secs(5);
        let _startup = rx.recv_timeout(bound).unwrap();
        panel
            .submit(Input::Session {
                pane: 1,
                binding: Binding::Telnet,
                label: String::new(),
                home: None,
                shell: None,
                connection: None,
            })
            .unwrap();
        let _opened = rx.recv_timeout(bound).unwrap();
        let (release, wait) = mpsc::channel();
        panel
            .0
            .send(Dispatch {
                command: Some(20),
                pane: Some(1),
                run: Box::new(move |_| {
                    wait.recv_timeout(bound).unwrap();
                    panic!("failed command")
                }),
            })
            .unwrap();
        panel
            .submit(Input::Command {
                id: 21,
                view: 2,
                args: Value::Null,
            })
            .unwrap();
        release.send(()).unwrap();
        for id in [20, 21] {
            assert_eq!(
                rx.recv_timeout(bound).unwrap().completed,
                Some((id, Err(CLOSED)))
            );
        }
        let failure = rx.recv_timeout(bound).unwrap();
        let mut panes = failure
            .work
            .iter()
            .filter_map(|w| {
                if let Work::Retired(p) = w {
                    Some(*p)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        panes.sort_unstable();
        assert_eq!(panes, [1, 2]);
        assert!(failure.work.iter().any(|w| matches!(w, Work::Unavailable)));
        assert_eq!(panel.submit(Input::Wake), Err(CLOSED));
    }
}
