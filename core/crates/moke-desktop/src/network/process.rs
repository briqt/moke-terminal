// Copyright (C) 2026 郑州墨客智能科技有限公司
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
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let helper = if cfg!(test) && program != super::executable()? {
        // Unit tests exercise blocked and malformed pipes with small fixtures.
        None
    } else {
        Some(super::unix::Helper::open(program)?)
    };
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let mut command = Command::new(helper.as_ref().map_or(program, |h| &h.path));
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let mut command = Command::new(program);
    #[cfg(unix)]
    command.env_clear();
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir(temp);
    #[cfg(not(unix))]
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
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(helper) = helper {
        helper.confirm(program)?;
        #[cfg(target_os = "macos")]
        super::unix::signature::check(process.child.id())?;
    }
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
    reader: Mutex<Option<thread::JoinHandle<()>>>,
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
            reader: Mutex::default(),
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
        let state = thread::Builder::new()
            .name("network-state".into())
            .spawn(move || {
                while let Ok(request) = rx.recv() {
                    let Some(pipe) = weak.upgrade() else { break };
                    if pipe.closed.load(Ordering::Acquire) {
                        break;
                    }
                    let Some(store) = store.upgrade() else { break };
                    if !pipe.state(&store, request) {
                        pipe.abort();
                        break;
                    }
                }
            })?;
        let reader = Arc::downgrade(&pipe);
        let worker = thread::Builder::new()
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
                    if !pipe.closed.load(Ordering::Acquire) {
                        pipe.abort();
                    }
                    if pipe.lost.load(Ordering::Acquire) {
                        let process = pipe.child.lock().unwrap().take();
                        drop(process);
                    }
                }
                // The reader owns the state worker. Close its queue first,
                // then wait for any durable write it already started.
                drop(tx);
                state.join().expect("network state worker failed");
            })?;
        *pipe.reader.lock().unwrap() = Some(worker);
        Ok(pipe)
    }

    #[cfg(all(test, unix))]
    pub(super) fn hold_process(&self, ready: impl FnOnce()) {
        let _guard = self.child.lock().unwrap();
        ready()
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
        let line = serde_json::to_vec(&reply);
        if let Value::String(s) = &mut reply["value"] {
            s.zeroize();
        }
        let Ok(line) = line else {
            return false;
        };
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
            self.abort();
        }
        Some(rx)
    }

    fn disconnect(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.pending.lock().unwrap().clear();
        }
        // A callback may briefly own the writer. Check again on every
        // drain pass, never wait behind a blocked pipe during termination.
        if let Ok(mut writer) = self.writer.try_lock() {
            writer.input.take();
        }
    }

    pub fn abort(&self) {
        self.lost.store(true, Ordering::Release);
        self.disconnect();
        if let Some(process) = self.child.lock().unwrap().as_mut() {
            let _ = process.child.kill();
        }
    }

    pub fn try_finish(&self) -> bool {
        self.disconnect();
        let Ok(mut child) = self.child.try_lock() else {
            return false;
        };
        if let Some(process) = child.as_mut() {
            if !matches!(process.child.try_wait(), Ok(Some(_))) {
                return false;
            }
            child.take();
        }
        drop(child);
        let mut reader = self.reader.lock().unwrap();
        if reader.as_ref().is_some_and(|r| !r.is_finished()) {
            return false;
        }
        if let Some(worker) = reader.take() {
            let _ = worker.join();
        }
        true
    }
}
