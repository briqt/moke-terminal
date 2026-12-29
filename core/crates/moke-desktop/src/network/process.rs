// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! One process per binding. The reader never waits on the writer, disk or
//! the kernel. Closing must also work while a write is blocked.
use super::{
    identity::Identities,
    wire::{self, Request},
};
use moke_kernel::{network::bridge::NetReply, platform::HostAnswer, port::Port};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    io::{self, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use zeroize::{Zeroize, Zeroizing};

#[cfg(windows)]
#[path = "job.rs"]
mod job;

struct Process {
    child: Child,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn launch(program: &Path, temp: &Path) -> io::Result<Process> {
    if !program.is_absolute() || !temp.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut command = Command::new(program);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir(temp);
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .get(..3)
            .is_some_and(|s| s.eq_ignore_ascii_case("TS_"))
        {
            command.env_remove(key);
        }
    }
    for name in ["TMPDIR", "TMP", "TEMP"] {
        command.env(name, temp);
    }
    #[cfg(windows)]
    let guard = job::prepare(&mut command)?;
    let process = Process {
        child: command.spawn()?,
        #[cfg(windows)]
        _job: guard,
    };
    #[cfg(windows)]
    job::assign(&process._job, &process.child)?;
    Ok(process)
}

struct Writer {
    input: Option<ChildStdin>,
    last: u64,
}
struct Pending {
    expected: &'static str,
    answer: oneshot::Sender<HostAnswer>,
}

pub(super) struct Pipe {
    child: Mutex<Option<Process>>,
    writer: Mutex<Writer>,
    pending: Mutex<HashMap<u64, Pending>>,
    lost: Arc<AtomicBool>,
    closed: AtomicBool,
}

pub(super) fn answered(reply: NetReply) -> HostAnswer {
    HostAnswer::Net { reply }
}

impl Pipe {
    pub fn start(
        program: &Path,
        temp: &Path,
        store: Arc<Identities>,
        lost: Arc<AtomicBool>,
    ) -> io::Result<Arc<Self>> {
        let mut child = launch(program, temp)?;
        let stdout = child.child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let input = child.child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let pipe = Arc::new(Self {
            child: Mutex::new(Some(child)),
            writer: Mutex::new(Writer {
                input: Some(input),
                last: 0,
            }),
            pending: Mutex::default(),
            closed: AtomicBool::new(false),
            lost,
        });
        let (tx, rx) = mpsc::sync_channel(128);
        let weak = Arc::downgrade(&pipe);
        let store = Arc::downgrade(&store);
        thread::Builder::new()
            .name("network-state".into())
            .spawn(move || {
                while let Ok(request) = rx.recv() {
                    let Some(pipe) = weak.upgrade() else { break };
                    if pipe.closed.load(Ordering::Acquire) {
                        break;
                    }
                    let Some(store) = store.upgrade() else { break };
                    if !pipe.state(&store, request) {
                        pipe.stop(false);
                        break;
                    }
                }
            })?;
        let reader = Arc::downgrade(&pipe);
        thread::Builder::new()
            .name("network-reader".into())
            .spawn(move || {
                let mut stdout = BufReader::new(stdout);
                // IDs are allocated before concurrent callbacks acquire the
                // writer. Accept reordering but never repeat a state mutation.
                let mut through = 0;
                let mut later = BTreeSet::new();
                while let Ok(frame) = wire::read(&mut stdout) {
                    let Some(pipe) = reader.upgrade() else {
                        return;
                    };
                    if let Some(state_id) = frame.get("state_id") {
                        let Some(id) = state_id.as_u64() else {
                            break;
                        };
                        if id <= through || !later.insert(id) {
                            break;
                        }
                        while through < u64::MAX && later.remove(&(through + 1)) {
                            through += 1;
                        }
                        if later.len() > 128 {
                            break;
                        }
                        if tx.try_send(frame).is_err() {
                            break;
                        }
                    } else if !pipe.deliver(frame) {
                        break;
                    }
                }
                if let Some(pipe) = reader.upgrade() {
                    pipe.stop(false);
                }
            })?;
        Ok(pipe)
    }

    fn deliver(&self, frame: Value) -> bool {
        let Some(id) = frame["id"].as_u64() else {
            return false;
        };
        let Some(pending) = self.pending.lock().unwrap().remove(&id) else {
            return false;
        };
        let Some(reply) = wire::reply(frame, pending.expected) else {
            return false;
        };
        let _ = pending.answer.send(answered(reply));
        true
    }

    fn state(&self, store: &Identities, frame: Value) -> bool {
        let Some(mut reply) = store.callback(frame) else {
            return false;
        };
        let Ok(line) = serde_json::to_vec(&reply) else {
            return false;
        };
        if let Value::String(s) = &mut reply["value"] {
            s.zeroize();
        }
        let mut line = Zeroizing::new(line);
        line.push(b'\n');
        line.len() <= wire::LIMIT
            && self
                .writer
                .lock()
                .unwrap()
                .input
                .as_mut()
                .is_some_and(|w| w.write_all(&line).is_ok())
    }

    // Called on a blocking worker. The ID is assigned in write order. A
    // partial write may have executed and must never be reported as unsent.
    pub fn submit(
        &self,
        request: Request,
        deadline: Option<(&Port, u64)>,
    ) -> Option<oneshot::Receiver<HostAnswer>> {
        let mut w = self.writer.lock().unwrap();
        let id = w.last.checked_add(1)?;
        let line = request.line(id)?;
        let (answer, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap();
            if self.closed.load(Ordering::Acquire) || pending.len() >= 128 || w.input.is_none() {
                return None;
            }
            pending.insert(
                id,
                Pending {
                    expected: request.expected,
                    answer,
                },
            );
        }
        if deadline.is_some_and(|(port, until)| !port.before_deadline(until)) {
            self.pending.lock().unwrap().remove(&id);
            return None;
        }
        w.last = id;
        let result = w.input.as_mut().unwrap().write_all(&line);
        drop(w);
        if result.is_err() {
            self.stop(false);
        }
        Some(rx)
    }

    pub fn stop(&self, graceful: bool) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        if !graceful {
            self.lost.store(true, Ordering::Release);
        }
        // Dropping the response senders settles all submitted calls as failed.
        self.pending.lock().unwrap().clear();
        if let Ok(mut w) = self.writer.try_lock() {
            w.input.take();
        }
        let Some(mut process) = self.child.lock().unwrap().take() else {
            return;
        };
        if graceful {
            let end = Instant::now() + Duration::from_secs(1);
            while Instant::now() < end {
                if !matches!(process.child.try_wait(), Ok(None)) {
                    break;
                }
                thread::park_timeout(Duration::from_millis(5));
            }
        }
    }
}
