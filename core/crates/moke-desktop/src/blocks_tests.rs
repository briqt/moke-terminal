// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What both adapters do with the transfer records.
use super::*;
use moke_kernel::store::{Block, StoreReply::*, TransferBlock};
use std::{fs, path::PathBuf};

struct Profile(PathBuf);
impl Profile {
    fn new() -> Self {
        let root = std::env::temp_dir().join(crate::new_id().unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        }
        #[cfg(windows)]
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn open(&self) -> Store {
        let dir = self.0.join("profile");
        #[cfg(unix)]
        let storage = Storage::open_directory(&dir, zeroize::Zeroizing::new([4; 32]));
        #[cfg(windows)]
        let storage = Storage::at(dir);
        Store {
            storage: storage.unwrap(),
            run: 1,
            commit: 0,
        }
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join("profile").join(name)
    }
    fn records(&self) -> Option<Vec<u8>> {
        fs::read(self.file("transfers.bin")).ok()
    }
    fn copy(&self) -> Option<Vec<u8>> {
        fs::read(self.file("transfers.bin.old")).ok()
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Store {
    storage: Storage,
    run: u64,
    commit: u64,
}
impl Store {
    fn send(&mut self, op: TransferBlock) -> StoreReply {
        self.commit += 1;
        self.repeat(op)
    }
    fn repeat(&mut self, op: TransferBlock) -> StoreReply {
        let call = StoreCall::Transfers {
            round: 1,
            run: self.run,
            commit: self.commit,
            op,
        };
        self.storage.dispatch(call, |_| false)
    }
    fn write(&mut self, seq: u64, records: &[u8]) -> StoreReply {
        self.send(TransferBlock::Write {
            seq,
            bytes: records.to_vec().into(),
        })
    }
    /// The next queue of the same process.
    fn next(&mut self) {
        assert!(matches!(self.send(TransferBlock::Seal), Sealed));
        self.run += 1;
    }
    fn read(&mut self) -> StoreReply {
        self.send(TransferBlock::Read)
    }
}

#[test]
fn one_process_at_a_time_has_the_transfer_records() {
    let home = Profile::new();
    let (mut first, mut second) = (home.open(), home.open());
    assert!(matches!(first.read(), Missing { .. }));
    assert!(matches!(first.write(1, b"[1]"), Durable { .. }));
    let saved = home.records();
    assert!(matches!(second.read(), Conflict));
    assert!(matches!(second.write(1, b"[2]"), Refused));
    assert!(matches!(second.send(TransferBlock::Clear), Conflict));
    assert_eq!(home.records(), saved);
    let hosts = StoreCall::Read {
        name: Block::Hosts,
        round: 1,
    };
    assert!(matches!(
        second.storage.dispatch(hosts, |_| false),
        Missing { .. }
    ));
    // The end of the queue is enough, the process can go on.
    first.next();
    assert!(matches!(second.read(), Present { bytes, .. } if bytes.as_ref() == b"[1]"));
    assert!(matches!(first.read(), Conflict));
    drop(second);
    assert!(matches!(first.read(), Present { .. }));
}

#[test]
fn records_that_did_not_change_are_not_written() {
    let home = Profile::new();
    let mut store = home.open();
    assert!(matches!(store.read(), Missing { .. }));
    assert!(matches!(store.write(1, b"[]"), Durable { .. }));
    assert_eq!(home.records(), None);
    assert!(matches!(store.write(2, b"[1]"), Durable { .. }));
    // Sealing the same records twice never gives the same bytes.
    let saved = home.records().unwrap();
    assert!(matches!(store.write(3, b"[1]"), Durable { .. }));
    assert!(matches!(store.write(2, b"[2]"), Refused));
    store.next();
    assert!(matches!(store.read(), Present { .. }));
    assert!(matches!(store.write(1, b"[1]"), Durable { .. }));
    assert_eq!(home.records().unwrap(), saved);
    assert!(matches!(store.write(2, b"[]"), Durable { .. }));
    assert_ne!(home.records().unwrap(), saved);
    store.next();
    assert!(matches!(store.read(), Present { bytes, .. } if bytes.as_ref() == b"[]"));
}

#[test]
fn the_first_backup_stays_until_the_records_are_cleared() {
    let home = Profile::new();
    let mut store = home.open();
    assert!(matches!(store.read(), Missing { .. }));
    assert!(matches!(store.write(1, b"[1]"), Durable { .. }));
    let first = home.records().unwrap();
    for (records, next) in [(&b"[1]"[..], &b"[2]"[..]), (b"[2]", b"[3]")] {
        store.next();
        let Present { version, bytes } = store.read() else {
            panic!("records expected")
        };
        assert_eq!(bytes.as_ref(), records);
        let other = TransferBlock::Backup {
            version: version ^ 1,
        };
        assert!(matches!(store.send(other), Refused));
        let same = TransferBlock::Backup { version };
        assert!(matches!(store.send(same), Durable { version: v } if v == version));
        assert_eq!(home.copy().unwrap(), first);
        assert!(matches!(store.write(1, next), Durable { .. }));
        // Too late, the records are not the ones that were read any more.
        let late = TransferBlock::Backup { version };
        assert!(matches!(store.send(late), Refused));
    }
    assert!(matches!(store.send(TransferBlock::Clear), Durable { .. }));
    assert_eq!((home.records(), home.copy()), (None, None));
    assert!(matches!(store.write(2, b"[4]"), Durable { .. }));
    // The receipt of a clear that was given before does not repeat it.
    store.commit -= 1;
    assert!(matches!(store.repeat(TransferBlock::Clear), Refused));
    assert!(home.records().is_some());
}

#[test]
fn records_that_cannot_be_opened_are_left_alone_until_they_are_cleared() {
    let home = Profile::new();
    let mut store = home.open();
    assert!(matches!(store.read(), Missing { .. }));
    assert!(matches!(store.write(1, b"[1]"), Durable { .. }));
    let mut damaged = home.records().unwrap();
    damaged[0] ^= 1;
    let mut kept = None;
    for _ in 0..2 {
        store.next();
        fs::write(home.file("transfers.bin"), &damaged).unwrap();
        // Not a failure of the disk, which would be tried again.
        assert!(matches!(store.read(), Refused));
        assert!(matches!(store.write(1, b"[2]"), Refused));
        assert_eq!(home.records().unwrap(), damaged);
        assert_eq!(home.copy(), kept);
        assert!(matches!(store.send(TransferBlock::Clear), Durable { .. }));
        assert!(matches!(store.repeat(TransferBlock::Clear), Durable { .. }));
        assert_eq!(home.records(), None);
        kept = Some(kept.unwrap_or_else(|| damaged.clone()));
        assert_eq!(home.copy(), kept);
        assert!(matches!(store.write(2, b"[2]"), Durable { .. }));
        damaged.push(0);
    }
    assert!(matches!(store.send(TransferBlock::Clear), Durable { .. }));
    assert_eq!((home.records(), home.copy()), (None, None));
}
