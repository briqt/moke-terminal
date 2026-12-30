// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{fs, os::unix::fs::PermissionsExt, sync::mpsc, thread};
use zeroize::Zeroizing;

pub(super) struct Fixture(pub(super) PathBuf);
impl Fixture {
    pub(super) fn new(body: &str) -> Self {
        let dir = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::create_dir(&dir).unwrap();
        let executable = dir.join("helper");
        fs::write(&executable, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        fs::set_permissions(executable, fs::Permissions::from_mode(0o700)).unwrap();
        Self(dir)
    }
    fn host(&self, vault: Box<dyn Vault>) -> Arc<Host> {
        Arc::new(Host {
            root: OperationId {
                instance: 1,
                serial: 1,
            },
            store: Arc::new(Identities(Mutex::new(Some(vault)))),
            executable: self.0.join("helper"),
            temp: self.0.clone(),
            lifecycle: Mutex::default(),
            started: Condvar::new(),
            lost: Arc::new(AtomicBool::new(false)),
        })
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Gate {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}
fn gate() -> (Gate, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered, ready) = mpsc::channel();
    let (go, release) = mpsc::channel();
    (Gate { entered, release }, ready, go)
}
const LIMIT: Duration = Duration::from_secs(8);
impl Gate {
    fn block(&self) {
        self.entered.send(()).unwrap();
        let _ = self.release.recv_timeout(LIMIT);
    }
}
#[derive(Default)]
struct Held(Option<Gate>);
impl Vault for Held {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(None)
    }
    fn save(&mut self, _: &[u8]) -> io::Result<()> {
        self.0.as_ref().unwrap().block();
        Ok(())
    }
}
fn sweep() -> Request {
    Request::new(&NetCall::SweepTickets, 1).unwrap()
}

// A successful close cannot pass the held operation. The gate stays
// closed until the closer reaches its join or returns prematurely.
fn check_close(host: &Arc<Host>, release: mpsc::Sender<()>) {
    host.begin_close();
    let early = host.try_finish();
    drop(release);
    let end = std::time::Instant::now() + LIMIT;
    while !host.try_finish() {
        assert!(std::time::Instant::now() < end);
        thread::yield_now();
    }
    assert!(!early, "close returned with live work");
    assert!(host.store.check().is_err());
}

#[test]
fn eof_already_claimed_the_process() {
    let f =
        Fixture::new("read -r one\nprintf '%s\\n' '{\"id\":1,\"reply\":\"Done\"}'\nread -r two\n");
    let host = f.host(Box::<Held>::default());
    let kernel = Kernel::new();
    let wait = |rx| {
        kernel
            .handle()
            .block_on(async { tokio::time::timeout(LIMIT, rx).await.unwrap() })
    };
    wait(host.submit(sweep(), None).unwrap()).unwrap();
    let pipe = host.lifecycle.lock().unwrap().pipe.clone().unwrap();
    let (held, ready, go) = gate();
    let holder = thread::spawn(move || pipe.hold_process(|| held.block()));
    ready.recv_timeout(LIMIT).unwrap();
    assert!(wait(host.submit(sweep(), None).unwrap()).is_err());
    check_close(&host, go);
    holder.join().unwrap();
}

#[test]
fn state_commit_holds_profile_until_finished() {
    let f = Fixture::new(
        "read -r one\nprintf '%s\\n' '{\"state_id\":1,\"call\":\"Write\",\"network\":\"sample\",\"key\":\"k\",\"value\":\"AQI=\"}'\nread -r answer || exit 0",
    );
    let (held, ready, go) = gate();
    let host = f.host(Box::new(Held(Some(held))));
    let _pending = host.submit(sweep(), None).unwrap();
    ready.recv_timeout(LIMIT).unwrap();
    check_close(&host, go);
}

#[test]
fn launching_during_close_cannot_publish_or_submit() {
    let f = Fixture::new("if read -r one; then touch sent; fi");
    let host = f.host(Box::<Held>::default());
    let (held, ready, go) = gate();
    let worker = host.clone();
    let starter = thread::spawn(move || worker.submit_with(sweep(), None, || held.block()));
    ready.recv_timeout(LIMIT).unwrap();
    check_close(&host, go);
    assert!(starter.join().unwrap().is_none());
    assert!(!f.0.join("sent").exists());
}

#[test]
fn caller_deadline_includes_waiting_for_another_close() {
    let f = Fixture::new(
        "read -r one\nprintf '%s\\n' '{\"id\":1,\"reply\":\"Done\"}'\nread -r two\nread -r end || exit 0",
    );
    let host = f.host(Box::<Held>::default());
    let kernel = Kernel::new();
    let service = Networks::new(&kernel);
    service.binding.lock().unwrap().host = Some(host.clone());
    kernel.handle().block_on(async {
        tokio::time::timeout(LIMIT, async {
            host.submit(sweep(), None).unwrap().await.unwrap();
            let pending = host.submit(sweep(), None).unwrap();
            let guard = service.lifecycle.lock().await;
            assert_eq!(
                service.close(tokio::time::Instant::now()).await,
                Err("busy")
            );
            assert!(host.lost.load(Ordering::Acquire));
            assert!(pending.await.is_err());
            drop(guard);
            while !host.try_finish() {
                tokio::task::yield_now().await;
            }
            assert!(host.store.check().is_err());
        })
        .await
        .unwrap()
    });
}
