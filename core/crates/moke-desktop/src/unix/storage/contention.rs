// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Storage, tests::Profile};
use crate::{control::Desktop, remote::Catalog};
use moke_kernel::store::{Block, StoreCall, StoreReply};
use std::{
    fs,
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::DirBuilderExt, net::UnixStream},
    },
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
    thread,
    time::Duration,
};
use zeroize::Zeroizing;

const LIMIT: Duration = Duration::from_secs(15);
const CHILD: &str = "MOKE_TEST_LOCK_HOLDER";

fn holder() {
    let gate = UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned().unwrap());
    gate.set_read_timeout(Some(LIMIT)).unwrap();
    let home = std::env::current_dir().unwrap();
    assert_eq!(home.file_name(), std::env::var_os(CHILD).as_deref());
    let mut store = Storage::open_directory(&home.join("profile"), Zeroizing::new([1; 32]))
        .unwrap()
        .into_store();
    let call = StoreCall::Write {
        name: Block::Trust,
        round: 1,
        commit: 1,
        expected: 0,
        bytes: Some(b"{}".to_vec().into()),
        waiter: Some(7),
    };
    let result = store(call, &|_| {
        // The first writer is at its commit point under the real file lock.
        (&gate).write_all(b"L").unwrap();
        let mut release = [0];
        (&gate).read_exact(&mut release).unwrap();
        if release == *b"X" {
            // Exit without dropping the lock or running any cleanup.
            std::process::exit(42);
        }
        true
    });
    assert!(matches!(result, StoreReply::Durable { .. }));
}

#[test]
fn concurrent_writers_wait_off_the_caller_and_survive_holder_exit() {
    if std::env::var_os(CHILD).is_some() {
        return holder();
    }
    for crash in [false, true] {
        let home = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        let _profile = Profile(home.clone());
        let (mut gate, other) = UnixStream::pair().unwrap();
        gate.set_read_timeout(Some(LIMIT)).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(thread::current().name().unwrap())
            .env(CHILD, home.file_name().unwrap())
            .stdout(Stdio::null())
            .current_dir(&home)
            .stdin(Stdio::from(OwnedFd::from(other)))
            .spawn()
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send(child.wait());
        });
        let mut locked = [0];
        gate.read_exact(&mut locked).unwrap();
        assert_eq!(locked, *b"L");

        let (tx, mut waiting) = tokio::sync::mpsc::unbounded_channel();
        let dir = home.clone();
        let desktop = Desktop::new(Catalog::open, move || {
            let mut store =
                Storage::open_directory(&dir.join("profile"), Zeroizing::new([1; 32])).unwrap();
            store.waiting = Some(tx.clone());
            Some(store.into_store())
        });
        let caller = thread::current().id();
        desktop.handle().block_on(async {
            tokio::time::timeout(LIMIT, async {
                let cancel = AtomicBool::new(false);
                let draft = serde_json::json!({"address": "node", "user": "user"});
                let mut save = std::pin::pin!(desktop.catalog.save(&draft, &cancel));
                tokio::select! {
                    result = &mut save => panic!("write completed while another process held the lock: {result:?}"),
                    worker = waiting.recv() => assert_ne!(worker.unwrap(), caller),
                }
                // Only this caller can release the other process.
                gate.write_all(if crash { b"X" } else { b"C" }).unwrap();
                let card = save.await.unwrap();
                desktop.catalog.resolve(&card).await.unwrap();
                desktop.catalog.finish().await;
            })
            .await
            .unwrap()
        });
        let status = rx.recv_timeout(LIMIT).unwrap().unwrap();
        assert_eq!(status.code(), Some(if crash { 42 } else { 0 }));
        let mut reopened = Storage::open_directory(&home.join("profile"), Zeroizing::new([1; 32]))
            .unwrap()
            .into_store();
        let mut read = |name| reopened(StoreCall::Read { name, round: 1 }, &|_| false);
        assert!(matches!(read(Block::Hosts), StoreReply::Present { .. }));
        assert!(matches!(
            (crash, read(Block::Trust)),
            (true, StoreReply::Missing { .. }) | (false, StoreReply::Present { .. })
        ));
    }
}
