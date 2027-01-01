// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::sync::mpsc::{self as channel, RecvTimeoutError};
use tokio::time::timeout;

const BOUND: Duration = Duration::from_secs(12);

fn folder(volume: u64) -> Directory {
    Directory {
        path: std::env::temp_dir(),
        id: Identity {
            volume,
            #[cfg(target_os = "linux")]
            has_mount_id: false,
            file: 1,
            generation: 0,
        },
    }
}
fn copy(volume: u64) -> Operation {
    Operation::Copy {
        source: std::env::temp_dir().join("in"),
        directory: folder(volume),
        name: "out".into(),
        replace: None,
    }
}
fn remove(volume: u64) -> Operation {
    Operation::Remove(Item {
        directory: folder(volume),
        name: "tree".into(),
        kind: EntryKind::Directory,
        offline: false,
        version: Default::default(),
        #[cfg(unix)]
        target: None,
        id: Identity {
            volume,
            #[cfg(target_os = "linux")]
            has_mount_id: false,
            file: 2,
            generation: 0,
        },
    })
}
async fn next(req: &mut Request) -> Update {
    timeout(BOUND, req.next()).await.unwrap().unwrap()
}

async fn finish(mut req: Request) -> (Result<()>, u64) {
    loop {
        if let Update::Finished { result, removed } = next(&mut req).await {
            assert!(req.next().await.is_none());
            return (result, removed);
        }
    }
}

#[tokio::test]
async fn progress_renews_both_sides_and_makes_room_for_a_listing() {
    let disk = Disk::default();
    let mut jobs = Vec::new();
    let mut ticks = Vec::new();
    for op in [copy(111), copy(111), remove(112)] {
        let (tx, rx) = channel::channel();
        ticks.push(tx);
        let (entered, ready) = tokio::sync::oneshot::channel();
        jobs.push(disk.dispatch(op, LIMIT, move |op, w| {
            entered.send(()).unwrap();
            for step in 1..=10 {
                rx.recv_timeout(BOUND).unwrap();
                if matches!(op, Operation::Copy { .. }) {
                    w.copied(4096 * step)?;
                } else {
                    w.removed()?;
                }
            }
            Ok(())
        }));
        timeout(BOUND, ready).await.unwrap().unwrap();
    }
    let listing = disk.dispatch(Operation::List(std::env::temp_dir()), LIMIT, |_, w| {
        w.list(
            folder(111),
            || Err::<(), _>(Error::Unsupported),
            || Ok(()),
            |_| unreachable!(),
        )
    });
    let drive = async {
        let step = Duration::from_millis(500);
        let mut clock = tokio::time::interval_at(tokio::time::Instant::now() + step, step);
        for _ in 0..10 {
            clock.tick().await;
            for t in &ticks {
                t.send(()).unwrap();
            }
        }
    };
    let receive = async {
        let (mut copied, mut removed) = (0, 0);
        for mut req in jobs {
            loop {
                match next(&mut req).await {
                    Update::Copied(n) => copied = copied.max(n),
                    Update::Removed(n) => removed = removed.max(n),
                    Update::Finished {
                        result,
                        removed: count,
                    } => {
                        result.unwrap();
                        if count > 0 {
                            assert_eq!(count, 10);
                        }
                        break;
                    }
                    _ => unreachable!(),
                }
            }
        }
        assert!(copied > 0 && removed > 0);
    };
    let check = async {
        assert_eq!(timeout(LIMIT, finish(listing)).await.unwrap(), (Ok(()), 0));
    };
    timeout(BOUND, async {
        tokio::join!(drive, receive, check);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stranded_calls_stay_with_their_volume_after_timeout() {
    let disk = Disk::default();
    let limit = Duration::from_millis(150);
    let mut stalled = vec![];
    let mut release: Vec<channel::Sender<()>> = vec![];
    for _ in 0..2 {
        let (tx, rx) = channel::channel();
        release.push(tx);
        let (entered, ready) = tokio::sync::oneshot::channel();
        stalled.push(disk.dispatch(copy(211), limit, move |_, w| {
            entered.send(()).unwrap();
            let _ = rx.recv_timeout(BOUND);
            w.progress()?;
            panic!("continued after timeout")
        }));
        timeout(BOUND, ready).await.unwrap().unwrap();
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        tx.send(()).unwrap();
    });
    timeout(BOUND, rx).await.unwrap().unwrap();
    for req in stalled {
        assert_eq!(finish(req).await.0, Err(Error::Timeout));
    }
    let list = |id| {
        disk.dispatch(Operation::List(std::env::temp_dir()), LIMIT, move |_, w| {
            w.list(
                folder(id),
                || Err::<(), _>(Error::Unsupported),
                || Ok(()),
                |_| unreachable!(),
            )
        })
    };
    assert_eq!(finish(list(211)).await.0, Err(Error::Busy));
    assert_eq!(finish(list(212)).await.0, Ok(()));
    drop(release);
}

#[tokio::test]
async fn a_full_pipe_is_not_a_stalled_disk() {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let limit = Duration::from_millis(150);
    let req = Disk::default().dispatch(copy(311), limit, move |_, w| {
        for _ in 0..8 {
            w.emit(Update::Names(vec![]))?;
        }
        tx.send(()).unwrap();
        w.emit(Update::Names(vec![]))
    });
    timeout(BOUND, rx).await.unwrap().unwrap();
    let mut clock = tokio::time::interval(limit * 2);
    clock.tick().await;
    clock.tick().await;
    assert_eq!(finish(req).await.0, Ok(()));
}

#[tokio::test]
async fn a_change_after_the_last_name_is_already_queued() {
    let disk = Disk::default();
    let (tx, rx) = channel::channel();
    let armed = Cell::new(false);
    let mut req = disk.dispatch(Operation::List(std::env::temp_dir()), LIMIT, move |_, w| {
        w.list(
            folder(411),
            || {
                armed.set(true);
                Ok(rx)
            },
            || {
                w.emit(Update::Names(vec![]))?;
                if armed.get() {
                    tx.send(()).unwrap();
                }
                Ok(())
            },
            |queue| {
                queue
                    .recv_timeout(LIMIT)
                    .map_err(|_: RecvTimeoutError| Error::Io)
            },
        )
    });
    assert!(matches!(next(&mut req).await, Update::Opened(_)));
    assert!(matches!(next(&mut req).await, Update::Names(_)));
    assert!(matches!(
        next(&mut req).await,
        Update::Listed { watching: true }
    ));
    assert!(matches!(next(&mut req).await, Update::Changed));
    assert_eq!(finish(req).await.0, Ok(()));
}

#[tokio::test]
async fn a_new_revision_discards_already_buffered_blocks() {
    let disk = Disk::default();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut old = disk.dispatch(Operation::Roots, LIMIT, move |_, w| {
        w.emit(Update::Roots(vec![]))?;
        tx.send(()).unwrap();
        Ok(())
    });
    timeout(BOUND, rx).await.unwrap().unwrap();
    let new = disk.dispatch(Operation::Roots, LIMIT, |_, _| Ok(()));
    assert!(new.revision() > old.revision());
    assert!(matches!(
        next(&mut old).await,
        Update::Finished {
            result: Err(Error::Cancelled),
            ..
        }
    ));
    assert_eq!(finish(new).await.0, Ok(()));
}

#[tokio::test]
async fn a_slow_flush_has_its_own_deadline() {
    let (tx, rx) = channel::channel();
    let (ready, start) = tokio::sync::oneshot::channel();
    let small = Duration::from_millis(150);
    let req = Disk::default().dispatch(copy(512), small, move |_, w| {
        w.commit(|| {
            ready.send(()).unwrap();
            rx.recv_timeout(BOUND).map_err(|_| Error::Io)
        })
    });
    timeout(BOUND, start).await.unwrap().unwrap();
    let complete = async {
        let mut clock = tokio::time::interval(small * 2);
        clock.tick().await;
        clock.tick().await;
        tx.send(()).unwrap();
    };
    let (_, result) = tokio::join!(complete, finish(req));
    assert_eq!(result, (Ok(()), 0));
}

#[tokio::test]
async fn a_completed_publication_survives_cancellation() {
    let (tx, rx) = channel::channel();
    let (entered, ready) = tokio::sync::oneshot::channel();
    let req = Disk::default().dispatch(copy(605), LIMIT, move |_, w| {
        w.publish(|| {
            entered.send(()).unwrap();
            rx.recv_timeout(BOUND).map_err(|_| Error::Io)
        })
    });
    timeout(BOUND, ready).await.unwrap().unwrap();
    req.cancel();
    tx.send(()).unwrap();
    assert_eq!(finish(req).await, (Ok(()), 0));
}

#[tokio::test]
async fn a_quiet_monitor_wakes_only_on_cancellation() {
    let (tx, rx) = channel::channel();
    let (ready, waiting) = tokio::sync::oneshot::channel();
    let (stopped, end) = tokio::sync::oneshot::channel();
    let mut req = Disk::default().dispatch(Operation::Roots, LIMIT, move |_, w| {
        w.list(
            folder(606),
            || Ok(()),
            || Ok(()),
            |_| {
                w.on_cancel(move || {
                    let _ = tx.send(());
                })?;
                ready.send(()).unwrap();
                let result = rx.recv_timeout(BOUND);
                stopped.send(result).unwrap();
                w.check()
            },
        )
    });
    timeout(BOUND, waiting).await.unwrap().unwrap();
    let mut end = end;
    assert!(timeout(Duration::from_millis(250), &mut end).await.is_err());
    req.cancel();
    timeout(Duration::from_secs(1), end)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(
        next(&mut req).await,
        Update::Finished {
            result: Err(Error::Cancelled),
            ..
        }
    ));
}

#[tokio::test]
async fn dirty_bytes_are_bounded_even_on_slow_media() {
    use std::io::{Read, Write};
    #[derive(Default)]
    struct Slow {
        dirty: u64,
        flushed: u64,
    }
    impl Write for Slow {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.dirty += b.len() as u64;
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let req = Disk::default().dispatch(copy(607), LIMIT, |_, w| {
        let mut out = Slow::default();
        let bytes = SYNC_BYTES * 32 + 1;
        w.stage(io::repeat(1).take(bytes), 607, &mut out, 607, |sink| {
            // One MiB/s. A single final sync would exceed the commit budget.
            let seconds = sink.dirty.div_ceil(1024 * 1024);
            if Duration::from_secs(seconds) > COMMIT {
                return Err(Error::Timeout);
            }
            assert!(sink.dirty <= SYNC_BYTES);
            sink.flushed += std::mem::take(&mut sink.dirty);
            Ok(())
        })?;
        assert_eq!(out.flushed, bytes);
        Ok(())
    });
    assert_eq!(finish(req).await, (Ok(()), 0));
}

#[tokio::test]
async fn shortening_a_flush_deadline_wakes_the_receiver() {
    let (entered, flushing) = tokio::sync::oneshot::channel();
    let (release, held) = channel::channel();
    let (finish, blocked) = channel::channel::<()>();
    let mut req = Disk::default().dispatch(copy(701), Duration::from_millis(150), move |_, w| {
        w.commit(|| {
            entered.send(()).unwrap();
            held.recv_timeout(BOUND).unwrap();
            Ok(())
        })?;
        let _ = blocked.recv_timeout(BOUND);
        w.check()
    });
    timeout(BOUND, flushing).await.unwrap().unwrap();
    let mut wait = Box::pin(req.next());
    // Arm the long timer before allowing the next disk call to stall.
    assert!(
        wait.as_mut()
            .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
            .is_pending()
    );
    release.send(()).unwrap();
    let result = timeout(Duration::from_secs(1), wait).await;
    drop(finish);
    assert!(matches!(
        result,
        Ok(Some(Update::Finished {
            result: Err(Error::Timeout),
            ..
        }))
    ));
}

#[tokio::test]
async fn failed_source_work_releases_its_turn_before_cleanup() {
    let request = Disk::default().dispatch(copy(712), LIMIT, |_, work| {
        work.on_volume(713)?;
        let src = Lane::for_volume(Volume::Known(713));
        assert_eq!(src.queue.lock().unwrap().len(), 1);
        work.cleanup(712)?;
        assert!(src.queue.lock().unwrap().is_empty());
        let dest = Lane::for_volume(Volume::Known(712));
        assert_eq!(dest.queue.lock().unwrap().len(), 1);
        Err(Error::Changed)
    });
    assert_eq!(finish(request).await, (Err(Error::Changed), 0));
}

#[tokio::test]
async fn no_identity_disables_changes_and_uncertain_writes_are_never_retried() {
    use moke_app::files::{Answer, Update as Panel};
    let mut dir = folder(75);
    dir.id.file = u128::MAX;
    assert!(matches!(panel::listed(Update::Opened(dir)), Some(Panel::Opened(d)) if !d.writable()));
    for error in [Error::Io, Error::Timeout, Error::Unavailable] {
        let operation = copy(75);
        let mut request =
            Disk::default().dispatch(operation.clone(), BOUND, move |_, _| Err(error));
        let update = next(&mut request).await;
        assert!(matches!(
            request.change(&operation, update),
            Some(Answer::Uncertain { .. })
        ));
    }
}

#[tokio::test]
async fn stopping_waits_for_the_workers_count_and_only_times_out_without_a_receipt() {
    use moke_app::files::Answer;
    for stalled in [false, true] {
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, held) = channel::channel();
        let operation = remove(if stalled { 714 } else { 715 });
        let mut req = Disk::default().dispatch(operation.clone(), BOUND, move |_, w| {
            entered.send(()).unwrap();
            held.recv_timeout(BOUND).unwrap();
            // A deletion already in the system call was acknowledged.
            w.removed()
        });
        timeout(BOUND, ready).await.unwrap().unwrap();
        req.cancel();
        let mut waiting = Box::pin(req.next());
        assert!(
            waiting
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        if !stalled {
            release.send(()).unwrap();
        }
        let reply = timeout(Duration::from_secs(4), waiting)
            .await
            .unwrap()
            .unwrap();
        if stalled {
            release.send(()).unwrap();
            assert!(matches!(
                req.change(&operation, reply),
                Some(Answer::Uncertain { .. })
            ));
        } else {
            assert!(matches!(
                req.change(&operation, reply),
                Some(Answer::Partial {
                    removed: 1,
                    cause: "files.cancelled"
                })
            ));
        }
        assert!(req.next().await.is_none());
    }
}

#[tokio::test]
async fn cancelling_a_staged_copy_is_definitive() {
    let op = copy(716);
    let mut req = Disk::default().dispatch(op.clone(), BOUND, |_, w| {
        w.copied(40)?;
        Err(Error::Cancelled)
    });
    let _ = next(&mut req).await;
    let update = next(&mut req).await;
    assert!(matches!(
        req.change(&op, update),
        Some(moke_app::files::Answer::Refused("files.cancelled"))
    ));
}
