// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::CheckpointState;
use moke_kernel::{
    files::{
        queue::{Hold, Row, TransferStatus},
        registry::Kind,
        transfer::TransferCall,
    },
    store::{StoreCall, StoreReply, TransferBlock},
};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tokio::time::{Instant, timeout};
use zeroize::Zeroizing;

const LIMIT: Duration = Duration::from_secs(15);
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    fn open(&self, key: u8) -> Desktop {
        let path = self.0.join("profile");
        Desktop::new(
            |k| Catalog::open_with_profile(k, Some(self.0.clone())),
            move || open_store(&path, key),
        )
    }
    fn records(&self) -> PathBuf {
        self.0.join("profile/transfers.bin")
    }
}
fn open_store(dir: &Path, key: u8) -> Option<crate::control::Store> {
    crate::unix::storage::Storage::open_directory(dir, Zeroizing::new([key; 32]))
        .ok()
        .map(|s| s.into_store())
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn id(d: &Desktop, serial: u64) -> OperationId {
    OperationId {
        instance: d.port.instance(),
        serial,
    }
}
fn row() -> Row {
    Row {
        id: "pending".into(),
        host: "host".into(),
        label: String::new(),
        upload: false,
        path: "/item".into(),
        name: "item".into(),
        uri: "partial".into(),
        tree: String::new(),
        actual_tree: None,
        total: Some(20),
        done: 7,
        state: CheckpointState::Queued,
        error: None,
        size: Some(20),
        modified: Some(1),
        verified: Some(true),
        uid: None,
        gid: None,
        append: true,
        created: 0,
        destination: None,
        server: Some(moke_ssh::HostKeys {
            target: "first".into(),
            jump: None,
        }),
        folder: None,
        restart: None,
        saved_as: None,
        left: None,
    }
}
async fn loaded(d: &Desktop, run: u64) -> moke_kernel::files::queue::Snapshot {
    let mut changes = d.files.changes();
    loop {
        changes.borrow_and_update();
        let current = d.files.snapshot(run).unwrap();
        if current.storage != Storage::Loading {
            return current;
        }
        changes.changed().await.unwrap();
    }
}
fn reopen(home: &Scratch, key: u8) -> moke_kernel::files::queue::Snapshot {
    let mut d = home.open(key);
    let queue = d
        .start_files(id(&d, 711), String::new(), |_, _, _| async {
            HostAnswer::Failed
        })
        .unwrap();
    let result = d.handle().block_on(async {
        timeout(LIMIT, async {
            let result = loaded(&d, queue.run).await;
            let saved = d.finish_files().await;
            assert_eq!(saved, result.storage != Storage::ReadFailed);
            d.catalog.finish().await;
            result
        })
        .await
        .unwrap()
    });
    d.shutdown(Instant::now() + LIMIT);
    result
}

#[test]
fn shutdown_interrupts_a_live_attempt_drains_the_page_and_restores_confirmed_progress() {
    let home = Scratch::new();
    let mut d = home.open(4);
    let (entered, mut ready) = tokio::sync::mpsc::channel(1);
    let active = Arc::new(());
    let weak = Arc::downgrade(&active);
    let root = id(&d, 710);
    let queue = d
        .start_files(root, String::new(), move |source, request, _| {
            let entered = entered.clone();
            let guard = active.clone();
            async move {
                let _guard = guard;
                assert_eq!(source, root.serial);
                match request {
                    HostRequest::Transfer {
                        call: TransferCall::Attempt { .. },
                    } => {
                        entered.send(()).await.unwrap();
                        std::future::pending().await
                    }
                    HostRequest::Transfer {
                        call: TransferCall::Localize { problems },
                    } => HostAnswer::Localized {
                        messages: vec!["interrupted".into(); problems.len()],
                    },
                    _ => HostAnswer::Failed,
                }
            }
        })
        .unwrap();
    let files = d.files.clone();
    let page = id(&d, 712);
    let owner = files.admit(page, Kind::Page, None).unwrap();
    let guard = owner.enter().unwrap();
    d.handle().spawn(async move {
        owner.cancelled().await;
        drop(guard)
    });
    d.handle().block_on(async {
        timeout(LIMIT, async {
            assert!(matches!(
                loaded(&d, queue.run).await.storage,
                Storage::Ready(_)
            ));
            files.enqueue(queue.run, vec![(row(), None)], None).unwrap();
            ready.recv().await.unwrap();
            assert!(files.snapshot(queue.run).unwrap().rows[0].active());
        })
        .await
        .unwrap();
    });
    // Exercise the fallback as well as the explicit close used by reopen.
    d.shutdown(Instant::now() + LIMIT);
    assert!(files.is_empty());
    assert!(!files.running(queue.run));
    assert!(weak.upgrade().is_none());
    let snapshot = reopen(&home, 4);
    assert_eq!(snapshot.rows.len(), 1);
    assert_eq!(snapshot.rows[0].done, 7);
    assert_eq!(snapshot.rows[0].state, CheckpointState::Failed);
    assert!(
        matches!(snapshot.rows[0].error,Some(moke_kernel::files::queue::Failure::Text(ref reason)) if reason=="interrupted")
    );

    let original = fs::read(home.records()).unwrap();
    assert_eq!(reopen(&home, 5).storage, Storage::ReadFailed);
    assert_eq!(fs::read(home.records()).unwrap(), original);
    fs::write(home.records(), b"damaged").unwrap();
    assert_eq!(reopen(&home, 4).storage, Storage::ReadFailed);
    assert_eq!(fs::read(home.records()).unwrap(), b"damaged");
}

#[test]
fn a_decryptable_but_invalid_checkpoint_is_not_silently_reset() {
    let home = Scratch::new();
    let before = write(&home, "invalid");
    let snapshot = reopen(&home, 4);
    assert!(snapshot.reset && snapshot.rows.is_empty());
    let copy = home.0.join("profile/transfers.bin.old");
    assert_eq!(fs::read(copy).unwrap(), before);
}

#[test]
fn an_unavailable_profile_does_not_trap_shutdown_in_a_seal_retry() {
    let home = Scratch::new();
    let mut d = Desktop::new(
        |k| Catalog::open_with_profile(k, Some(home.0.clone())),
        || None,
    );
    let queue = d
        .start_files(id(&d, 711), String::new(), |_, _, _| async {
            HostAnswer::Failed
        })
        .unwrap();
    d.handle().block_on(async {
        timeout(LIMIT, async {
            assert_eq!(loaded(&d, queue.run).await.storage, Storage::ReadFailed);
            assert!(!d.finish_files().await);
            assert!(!d.files.running(queue.run));
        })
        .await
        .unwrap();
    });
    d.shutdown(Instant::now() + LIMIT);
}

fn localize(request: HostRequest) -> HostAnswer {
    match request {
        HostRequest::Transfer {
            call: TransferCall::Localize { problems },
        } => HostAnswer::Localized {
            messages: vec!["interrupted".into(); problems.len()],
        },
        _ => HostAnswer::Failed,
    }
}
fn start(d: &mut Desktop) -> Arc<Transfers> {
    let root = id(d, 711);
    d.start_files(root, String::new(), |_, request, _| async {
        localize(request)
    })
    .unwrap()
}
fn named(id: &str) -> Row {
    Row {
        id: id.into(),
        ..row()
    }
}
/// The status as soon as it is as expected.
async fn when(d: &Desktop, run: u64, expected: impl Fn(&TransferStatus) -> bool) -> TransferStatus {
    let mut changes = d.files.changes();
    timeout(LIMIT, async {
        loop {
            changes.borrow_and_update();
            let status = d.files.transfer_status(run).unwrap();
            if expected(&status) {
                return status;
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap()
}
fn ended(status: &TransferStatus) -> bool {
    status.draining.is_empty() && !status.snapshot.rows.iter().any(Row::active)
}
/// Leave these records behind, as an earlier run did.
fn write(home: &Scratch, records: &str) -> Vec<u8> {
    let mut store = open_store(&home.0.join("profile"), 4).unwrap();
    let mut call = |commit, op| {
        let call = StoreCall::Transfers {
            round: 1,
            run: 1,
            commit,
            op,
        };
        store(call, &|_| false)
    };
    let bytes = records.as_bytes().to_vec().into();
    assert!(!matches!(call(0, TransferBlock::Read), StoreReply::Io));
    assert!(matches!(
        call(1, TransferBlock::Write { seq: 1, bytes }),
        StoreReply::Durable { .. }
    ));
    fs::read(home.records()).unwrap()
}
const GOOD: &str = r#"{"id":"good","hostId":"host","direction":"DOWNLOAD","remotePath":"/item","name":"item","localUri":"partial","done":7,"state":"FAILED","error":"x"}"#;

/// The user keeps saying no to the key service.
#[test]
fn a_refused_key_is_not_asked_for_again_until_somebody_wants_it() {
    for stored in [true, false] {
        let home = Scratch::new();
        if stored {
            write(&home, &format!("[{GOOD}]"));
        }
        let asked = Arc::new(AtomicUsize::new(0));
        let (count, path) = (asked.clone(), home.0.join("profile"));
        let mut d = Desktop::new(
            |k| Catalog::open_with_profile(k, Some(home.0.clone())),
            move || {
                let count = count.clone();
                let deny = move |_| {
                    count.fetch_add(1, Ordering::SeqCst);
                    Err(std::io::ErrorKind::PermissionDenied.into())
                };
                let storage = crate::unix::storage::Storage::with_key(&path, deny);
                storage.ok().map(|s| s.into_store())
            },
        );
        let run = start(&mut d).run;
        let asked = || asked.load(Ordering::SeqCst);
        d.handle().block_on(async {
            if !stored {
                // No key is needed to see that there is nothing.
                when(&d, run, |s| s.checkpointed).await;
                assert_eq!(asked(), 0);
                d.files
                    .enqueue(run, vec![(named("new"), None)], None)
                    .unwrap();
                when(&d, run, ended).await;
            }
            let held = when(&d, run, |s| s.hold.is_some()).await;
            assert_eq!(held.hold, Some(Hold::Closed));
            assert_eq!(held.snapshot.storage == Storage::ReadFailed, stored);
            // The first two of the attempts that a failed disk would get.
            tokio::time::sleep(Duration::from_millis(1700)).await;
            assert_eq!(asked(), 1);
            d.files.command(run, Command::RetryStorage);
            when(&d, run, |_| asked() == 2).await;
            when(&d, run, |s| s.failed).await;
            // On the way out, only for a download that would be lost.
            assert!(!timeout(LIMIT, d.finish_files()).await.unwrap());
            assert_eq!(asked(), if stored { 2 } else { 3 });
        });
        d.shutdown(Instant::now() + LIMIT);
    }
}

/// The disk refuses some writes and takes the next one.
fn refusing(home: &Scratch, refusals: usize) -> (Desktop, Arc<AtomicUsize>) {
    let writes = Arc::new(AtomicUsize::new(0));
    let (count, path) = (writes.clone(), home.0.join("profile"));
    let d = Desktop::new(
        |k| Catalog::open_with_profile(k, Some(home.0.clone())),
        move || {
            let (mut store, count) = (open_store(&path, 4)?, count.clone());
            Some(Box::new(move |call, claim| {
                let write = matches!(
                    &call,
                    StoreCall::Transfers {
                        op: TransferBlock::Write { .. },
                        ..
                    }
                );
                if write && count.fetch_add(1, Ordering::SeqCst) < refusals {
                    return StoreReply::Io;
                }
                store(call, claim)
            }))
        },
    );
    (d, writes)
}

#[test]
fn leaving_saves_once_more_after_a_failed_write() {
    for recovers in [true, false] {
        let home = Scratch::new();
        let (mut d, writes) = refusing(&home, if recovers { 3 } else { usize::MAX });
        let run = start(&mut d).run;
        d.handle().block_on(async {
            when(&d, run, |s| s.checkpointed).await;
            d.files
                .enqueue(run, vec![(named("new"), None)], None)
                .unwrap();
            when(&d, run, |s| {
                ended(s) && s.failed && writes.load(Ordering::SeqCst) >= 3
            })
            .await;
            // The next attempt is two seconds away by now.
            let saved = timeout(LIMIT, d.finish_files()).await.unwrap();
            assert_eq!(saved, recovers);
        });
        d.shutdown(Instant::now() + LIMIT);
        assert_eq!(reopen(&home, 4).rows.len(), usize::from(recovers));
    }
}

#[test]
fn one_unknown_record_does_not_take_the_others_along() {
    let home = Scratch::new();
    let unknown = GOOD.replace("good", "bad").replace("FAILED", "PAUSED");
    let original = write(&home, &format!("[{GOOD},{unknown}]"));
    let copy = home.0.join("profile/transfers.bin.old");
    let names = |s: &moke_kernel::files::queue::Snapshot| {
        s.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>()
    };
    let mut d = home.open(4);
    let run = start(&mut d).run;
    d.handle().block_on(async {
        let first = timeout(LIMIT, loaded(&d, run)).await.unwrap();
        assert_eq!(
            (names(&first), first.discarded),
            (vec!["good".into()], Some(1))
        );
        assert_eq!(fs::read(&copy).unwrap(), original);
        d.files
            .enqueue(run, vec![(named("new"), None)], None)
            .unwrap();
        assert!(timeout(LIMIT, d.finish_files()).await.unwrap());
    });
    d.shutdown(Instant::now() + LIMIT);
    let next = reopen(&home, 4);
    assert_eq!(
        (names(&next), next.discarded),
        (vec!["good".into(), "new".into()], None)
    );
    assert_eq!(fs::read(&copy).unwrap(), original);
    // Clearing ends with both files, and with the rows that are not at work.
    let mut d = home.open(4);
    let run = start(&mut d).run;
    d.handle().block_on(async {
        timeout(LIMIT, loaded(&d, run)).await.unwrap();
        d.files.clear_records(run);
        let clear = when(&d, run, |s| s.checkpointed).await;
        assert!(clear.snapshot.rows.is_empty());
        assert!(!copy.exists() && !home.records().exists());
        assert!(timeout(LIMIT, d.finish_files()).await.unwrap());
    });
    d.shutdown(Instant::now() + LIMIT);
    assert!(!home.records().exists());
}

#[test]
fn records_that_cannot_be_opened_give_way_only_when_they_are_cleared() {
    let home = Scratch::new();
    write(&home, &format!("[{GOOD}]"));
    fs::write(home.records(), b"damaged").unwrap();
    let copy = home.0.join("profile/transfers.bin.old");
    let mut d = home.open(4);
    let run = start(&mut d).run;
    d.handle().block_on(async {
        d.files
            .enqueue(run, vec![(named("lost"), None)], None)
            .unwrap();
        when(&d, run, |s| ended(s) && s.failed).await;
        assert!(!copy.exists());
        d.files.clear_records(run);
        when(&d, run, |s| s.checkpointed).await;
        assert_eq!(fs::read(&copy).unwrap(), b"damaged");
        assert!(!home.records().exists());
        d.files
            .enqueue(run, vec![(named("new"), None)], None)
            .unwrap();
        assert!(timeout(LIMIT, d.finish_files()).await.unwrap());
    });
    d.shutdown(Instant::now() + LIMIT);
    let rows = reopen(&home, 4).rows;
    assert_eq!(
        rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["new"]
    );
}

#[test]
fn records_cleared_while_they_are_read_do_not_come_back() {
    let home = Scratch::new();
    write(&home, &format!("[{GOOD}]"));
    let (reading, mut entered) = tokio::sync::mpsc::unbounded_channel();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let (wait, path) = (std::sync::Mutex::new(Some(wait)), home.0.join("profile"));
    let mut d = Desktop::new(
        |k| Catalog::open_with_profile(k, Some(home.0.clone())),
        move || {
            let mut store = open_store(&path, 4)?;
            let (reading, wait) = (reading.clone(), wait.lock().unwrap().take()?);
            Some(Box::new(move |call, claim| {
                let read = matches!(
                    &call,
                    StoreCall::Transfers {
                        op: TransferBlock::Read,
                        ..
                    }
                );
                let reply = store(call, claim);
                if read {
                    reading.send(()).unwrap();
                    wait.recv_timeout(LIMIT).unwrap();
                }
                reply
            }))
        },
    );
    let run = start(&mut d).run;
    d.handle().block_on(async {
        timeout(LIMIT, entered.recv()).await.unwrap().unwrap();
        d.files.clear_records(run);
        go.send(()).unwrap();
        let clear = when(&d, run, |s| s.checkpointed).await;
        assert!(clear.snapshot.rows.is_empty());
        assert!(!home.records().exists());
    });
    d.shutdown(Instant::now() + LIMIT);
}

#[test]
fn a_second_process_keeps_its_downloads_to_itself_until_the_first_ends() {
    let home = Scratch::new();
    write(&home, &format!("[{GOOD}]"));
    let (mut first, mut second) = (home.open(4), home.open(4));
    let run = start(&mut first).run;
    first.handle().block_on(async {
        when(&first, run, |s| s.checkpointed).await;
    });
    let saved = fs::read(home.records()).unwrap();
    let run = start(&mut second).run;
    second.handle().block_on(async {
        second
            .files
            .enqueue(run, vec![(named("new"), None)], None)
            .unwrap();
        let apart = when(&second, run, |s| ended(s) && s.failed).await;
        assert_eq!(apart.hold, Some(Hold::Elsewhere));
        // What the first one shows and continues is not offered here as well.
        assert_eq!(apart.snapshot.rows.len(), 1);
        assert!(!apart.checkpointed);
        // Clearing reaches the rows seen here, and nothing else, not even later.
        second.files.clear_records(run);
        let clear = when(&second, run, |s| s.failed).await;
        assert!(clear.snapshot.rows.is_empty());
        assert_eq!(fs::read(home.records()).unwrap(), saved);
        second
            .files
            .enqueue(run, vec![(named("later"), None)], None)
            .unwrap();
        when(&second, run, ended).await;
    });
    first.shutdown(Instant::now() + LIMIT);
    second.handle().block_on(async {
        assert!(timeout(LIMIT, second.finish_files()).await.unwrap());
    });
    second.shutdown(Instant::now() + LIMIT);
    let rows = reopen(&home, 4).rows;
    assert_eq!(
        rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["good", "later"]
    );
}

#[test]
fn uploads_leave_nothing_in_a_new_profile() {
    let home = Scratch::new();
    let path = home.0.join("profile");
    let mut d = Desktop::new(
        |k| Catalog::open_with_profile(k, Some(home.0.clone())),
        move || {
            let refuse = |_| panic!("a key without anything to seal");
            let storage = crate::unix::storage::Storage::with_key(&path, refuse);
            storage.ok().map(|s| s.into_store())
        },
    );
    let run = start(&mut d).run;
    d.handle().block_on(async {
        when(&d, run, |s| s.checkpointed).await;
        let mut upload = named("up");
        upload.upload = true;
        d.files.enqueue(run, vec![(upload, None)], None).unwrap();
        when(&d, run, |s| ended(s) && s.checkpointed).await;
        assert!(timeout(LIMIT, d.finish_files()).await.unwrap());
    });
    d.shutdown(Instant::now() + LIMIT);
    assert!(!home.records().exists());
}

/// The kernel waits for a deletion however long it takes. What it hears has to
/// be what happened to the file.
#[test]
fn a_deletion_runs_to_its_end_after_its_request_has_closed() {
    let home = Scratch::new();
    let mut d = home.open(4);
    let (entered, mut ready) = tokio::sync::mpsc::unbounded_channel();
    let (release, gate) = tokio::sync::watch::channel(false);
    let guard = Arc::new(());
    let running = Arc::downgrade(&guard);
    let root = id(&d, 711);
    let queue = d
        .start_files(root, "item:", move |_, request, _| {
            let (entered, mut gate) = (entered.clone(), gate.clone());
            let guard = guard.clone();
            async move {
                match request {
                    HostRequest::Transfer {
                        call: TransferCall::Measure { .. },
                    } => HostAnswer::Stat {
                        length: Some(7),
                        modified: Some(1),
                        size: None,
                    },
                    HostRequest::Transfer {
                        call: TransferCall::Discard { .. },
                    } => {
                        let guard = guard;
                        entered.send(()).unwrap();
                        let _ = gate.wait_for(|open| *open).await;
                        drop(guard);
                        HostAnswer::Done
                    }
                    request => localize(request),
                }
            }
        })
        .unwrap();
    d.handle().block_on(async {
        timeout(LIMIT, loaded(&d, queue.run)).await.unwrap();
        let mut partial = row();
        partial.uri = "item:12".into();
        partial.left = Some(moke_kernel::files::queue::Version {
            length: 7,
            modified: 1,
        });
        d.files
            .enqueue(queue.run, vec![(partial, None)], None)
            .unwrap();
        // It fails, and owns its file from then on.
        when(&d, queue.run, ended).await;
        let removing = tokio::spawn({
            let queue = queue.clone();
            async move { queue.discard("pending".into()).await }
        });
        timeout(LIMIT, ready.recv()).await.unwrap().unwrap();
        let held = running.strong_count();
        // The same end as at the deadline of the request.
        for generation in 1..64 {
            let request = id(&d, 1 << 63 | generation);
            let _ = d.port.cancel(request).await;
        }
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if running.strong_count() < held {
                break;
            }
        }
        release.send(true).unwrap();
        let end = timeout(LIMIT, removing).await.unwrap().unwrap();
        assert_eq!(end, moke_kernel::files::queue::Discarded::Deleted);
    });
    d.shutdown(Instant::now() + LIMIT);
}

/// Nothing keeps a record of a cancelled download, so its file must not outlive the app either.
#[test]
fn a_cancelled_download_takes_its_own_file_along_also_when_the_app_quits_at_once() {
    use moke_kernel::files::queue::{Command, Leftover, Own, Version};
    for quits in [false, true] {
        let home = Scratch::new();
        let mut d = home.open(4);
        let (entered, mut ready) = tokio::sync::mpsc::unbounded_channel();
        let deleted = Arc::new(std::sync::Mutex::new(vec![]));
        let log = deleted.clone();
        let root = id(&d, 711);
        let own = Own::File(|uri| uri.starts_with("file:"));
        let queue = d
            .start_files(root, own, move |_, request, _| {
                let (entered, log) = (entered.clone(), log.clone());
                async move {
                    match request {
                        HostRequest::Transfer {
                            call: TransferCall::Attempt { uri, .. },
                        } => {
                            entered.send(uri).unwrap();
                            std::future::pending().await
                        }
                        HostRequest::Transfer {
                            call: TransferCall::Measure { uri },
                        } => HostAnswer::Stat {
                            size: None,
                            length: Some(7),
                            modified: Some(if uri == "file:mine" { 1 } else { 2 }),
                        },
                        HostRequest::Transfer {
                            call: TransferCall::Discard { uri, .. },
                        } => {
                            log.lock().unwrap().push(uri);
                            HostAnswer::Done
                        }
                        request => localize(request),
                    }
                }
            })
            .unwrap();
        let run = queue.run;
        d.handle().block_on(async {
            timeout(LIMIT, loaded(&d, run)).await.unwrap();
            for name in ["mine", "changed"] {
                let uri = format!("file:{name}");
                let row = Row {
                    uri: uri.clone(),
                    left: Some(Version {
                        length: 7,
                        modified: 1,
                    }),
                    ..named(name)
                };
                d.files.enqueue(run, vec![(row, None)], None).unwrap();
                let started = timeout(LIMIT, ready.recv()).await.unwrap();
                assert_eq!(started, Some(uri));
                d.files.command(run, Command::Cancel { id: name.into() });
                if quits {
                    break;
                }
                let status = when(&d, run, ended).await;
                let row = status.snapshot.rows.iter().find(|r| r.id == name).unwrap();
                assert_eq!(row.state, CheckpointState::Cancelled);
                let left = status.snapshot.leftovers.get(name);
                if name == "mine" {
                    assert_eq!((row.uri.as_str(), row.done, left), ("", 0, None));
                } else {
                    assert_eq!(row.uri, "file:changed");
                    assert_eq!(left, Some(&Leftover::Kept));
                }
            }
            if !quits {
                d.files.retry(run, "mine", None, None);
                let started = timeout(LIMIT, ready.recv()).await.unwrap();
                assert_eq!(started.as_deref(), Some(""));
            }
            assert!(timeout(LIMIT, d.finish_files()).await.unwrap());
        });
        d.shutdown(Instant::now() + LIMIT);
        assert_eq!(*deleted.lock().unwrap(), ["file:mine"]);
    }
}
