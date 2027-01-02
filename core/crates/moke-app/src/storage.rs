// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_kernel::store::{Block, StoreCall, StoreReply, TransferBlock};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Mutex};

#[derive(Default)]
pub struct Round {
    active: Option<u64>,
    sealed: u64,
    slots: HashMap<Block, Slot>,
    transfers: Option<u64>,
    sealed_run: u64,
    saved: Option<u64>,
    /// Held from the first read of a queue's records to its seal.
    owner: Option<Box<dyn Send>>,
    /// Of the records in the file, if that is certain.
    content: Option<[u8; 32]>,
}

#[derive(Default)]
struct Slot {
    observed: Option<u64>,
    fence: u64,
    last: Option<(u64, StoreReply)>,
}
impl Slot {
    /// The answer to a commit that came before, or comes too late.
    fn settled(&self, commit: u64) -> Option<StoreReply> {
        if commit <= self.fence {
            return Some(StoreReply::Refused);
        }
        let (id, reply) = self.last.as_ref()?;
        match commit.cmp(id) {
            std::cmp::Ordering::Less => Some(StoreReply::Refused),
            std::cmp::Ordering::Equal => Some(reply.clone()),
            std::cmp::Ordering::Greater => None,
        }
    }
}

const TRANSFERS: &str = "transfers.bin";

pub const FILES: [(Block, &str); 6] = [
    (Block::Hosts, "hosts.bin"),
    (Block::Networks, "networks.bin"),
    (Block::Keys, "keys.bin"),
    (Block::Trust, "trust.bin"),
    (Block::Layout, "layout.bin"),
    (Block::Sync, "sync.bin"),
];

fn file(name: Block) -> Option<&'static str> {
    FILES
        .iter()
        .find_map(|&(block, path)| (block == name).then_some(path))
}

pub fn version(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(Sha256::digest(bytes)[..8].try_into().unwrap()).max(1)
}

/// The list without any record. It says as much as no file at all.
const EMPTY: &[u8] = b"[]";
fn content(records: &[u8]) -> [u8; 32] {
    Sha256::digest(records).into()
}

/// Where the blocks are kept.
pub trait Blocks {
    fn snapshot(&self, name: &str) -> StoreReply;
    /// Replaces the expected version. The other block, if there is one, must still be the one
    /// that was seen.
    fn commit(
        &self,
        name: &str,
        expected: u64,
        data: &[u8],
        dependency: Option<(&str, u64)>,
        claim: Option<impl FnOnce() -> bool>,
    ) -> StoreReply;
    /// Only clear settings if the version the user chose to remove is current.
    fn remove_sync(&self, _name: &str, _expected: u64) -> StoreReply {
        StoreReply::Refused
    }
    /// Keeps other processes from the transfer records until the result is
    /// dropped. `Conflict` while another one has them.
    fn own(&self) -> Result<Box<dyn Send>, StoreReply>;
    /// Keeps the stored bytes of this version as a copy beside the block, and
    /// leaves the block. There is one copy, and an earlier one stays.
    fn set_aside(&self, name: &str, version: u64) -> StoreReply;
    /// Removes the block and its copy. A block that could not be opened is set
    /// aside first, and its copy stays.
    fn clear(&self, name: &str, opened: bool) -> StoreReply;

    /// The rules for all of them: one round at a time, and no write once its result was asked for.
    fn serve(
        &self,
        round: &Mutex<Round>,
        call: StoreCall,
        claim: impl FnOnce(u64) -> bool,
    ) -> StoreReply {
        use StoreReply::*;
        let Ok(mut state) = round.lock() else {
            return Io;
        };
        let state = &mut *state;
        let (block, round) = match &call {
            StoreCall::Seal { round } => {
                if *round <= state.sealed {
                    return Sealed;
                }
                if state.active.is_some_and(|active| active != *round) {
                    return Refused;
                }
                *state = Round {
                    sealed: *round,
                    ..Default::default()
                };
                return Sealed;
            }
            StoreCall::Read { name, round }
            | StoreCall::Write { name, round, .. }
            | StoreCall::Resolve { name, round, .. } => (*name, *round),
            StoreCall::Transfers { round, .. } => (Block::Transfers, *round),
        };
        let name = match (&call, block) {
            (StoreCall::Transfers { .. } | StoreCall::Resolve { .. }, Block::Transfers) => {
                TRANSFERS
            }
            _ => match file(block) {
                Some(name) => name,
                None => return Refused,
            },
        };
        if round <= state.sealed || *state.active.get_or_insert(round) != round {
            return Refused;
        }
        // A queue is a subround of the open profile. Sealing it must not
        // invalidate host/key observations, and a late write from it must
        // never be accepted by a later queue.
        let mut sequence = None;
        let call = if let StoreCall::Transfers {
            run, op, commit, ..
        } = call
        {
            if matches!(op, TransferBlock::Seal) {
                if run <= state.sealed_run {
                    return Sealed;
                }
                if state.transfers.is_some_and(|active| active != run) {
                    return Refused;
                }
                state.transfers = None;
                state.sealed_run = run;
                state.saved = None;
                state.owner = None;
                state.content = None;
                state.slots.remove(&block);
                return Sealed;
            }
            if run <= state.sealed_run || state.transfers.is_some_and(|active| active != run) {
                return Refused;
            }
            if matches!(op, TransferBlock::Read | TransferBlock::Clear) {
                if matches!(op, TransferBlock::Read) && state.saved.is_some() {
                    return Refused;
                }
                state.transfers = Some(run);
                if state.owner.is_none() {
                    match self.own() {
                        Ok(owner) => state.owner = Some(owner),
                        Err(reply) => return reply,
                    }
                }
            }
            match op {
                TransferBlock::Read => StoreCall::Read { name: block, round },
                TransferBlock::Write { seq, bytes } => {
                    let Some(slot) = state.slots.get(&block) else {
                        return Refused;
                    };
                    let Some(expected) = slot.observed else {
                        return Refused;
                    };
                    if state.transfers != Some(run) || state.saved.is_some_and(|saved| seq < saved)
                    {
                        return Refused;
                    }
                    sequence = Some(seq);
                    StoreCall::Write {
                        name: block,
                        round,
                        commit,
                        expected,
                        bytes: Some(bytes),
                        waiter: None,
                    }
                }
                // The decoder could not take over every record. What was read
                // stays as it is until a copy of it is safe.
                TransferBlock::Backup { version } => {
                    let seen = state.slots.get(&block).and_then(|slot| slot.observed);
                    if state.saved.is_some() || seen != Some(version) {
                        return Refused;
                    }
                    return self.set_aside(name, version);
                }
                TransferBlock::Clear => {
                    let slot = state.slots.entry(block).or_default();
                    if let Some(reply) = slot.settled(commit) {
                        return reply;
                    }
                    let reply = self.clear(name, slot.observed.is_some());
                    state.content = None;
                    if let Durable { version } = reply {
                        slot.observed = Some(version);
                        state.content = Some(content(EMPTY));
                    }
                    slot.last = Some((commit, reply.clone()));
                    return reply;
                }
                TransferBlock::Seal => unreachable!(),
            }
        } else {
            call
        };
        // Host edits and key deletion inspect the other block under the
        // catalog's write guard. Keep that observation valid across processes
        // until replacement, under the same filesystem lock as the writer.
        let related = match block {
            Block::Hosts => Some(Block::Keys),
            Block::Keys => Some(Block::Hosts),
            _ => None,
        };
        let dependency = related.and_then(|other| {
            let seen = state.slots.get(&other)?.observed?;
            Some((file(other)?, seen))
        });
        let slot = state.slots.entry(block).or_default();
        match call {
            StoreCall::Read { .. } => {
                let reply = self.snapshot(name);
                slot.observed = match &reply {
                    Present { version, .. } | Missing { version } => Some(*version),
                    _ => None,
                };
                if block != Block::Transfers {
                    return reply;
                }
                state.content = match &reply {
                    Present { bytes, .. } => Some(content(bytes.as_ref())),
                    Missing { .. } => Some(content(EMPTY)),
                    _ => None,
                };
                match reply {
                    // Reading it again can ask the user for the key again.
                    Unreadable => Refused,
                    reply => reply,
                }
            }
            StoreCall::Resolve { commit, .. } => {
                if let Some((id, reply)) = &slot.last
                    && *id == commit
                {
                    return reply.clone();
                }
                slot.fence = slot.fence.max(commit);
                NotApplied
            }
            StoreCall::Write {
                commit,
                expected,
                bytes,
                waiter,
                ..
            } => {
                if waiter.is_some() && block != Block::Trust {
                    return Refused;
                }
                if let Some(reply) = slot.settled(commit) {
                    return reply;
                }
                let Some(bytes) = bytes else {
                    if block != Block::Sync {
                        return Refused;
                    }
                    let reply = self.remove_sync(name, expected);
                    if let Durable { version } = reply {
                        slot.observed = Some(version);
                    }
                    slot.last = Some((commit, reply.clone()));
                    return reply;
                };
                let next = sequence.map(|_| content(bytes.as_ref()));
                if let Some(seq) = sequence
                    && state.content == next
                {
                    let reply = Durable { version: expected };
                    slot.last = Some((commit, reply.clone()));
                    state.saved = Some(seq);
                    return reply;
                }
                let reply = self.commit(
                    name,
                    expected,
                    bytes.as_ref(),
                    dependency,
                    waiter.map(|id| move || claim(id)),
                );
                if let Some(seq) = sequence {
                    let reply = match reply {
                        Durable { version } => {
                            slot.observed = Some(version);
                            state.saved = Some(seq);
                            state.content = next;
                            Durable { version }
                        }
                        Conflict => Conflict,
                        SealFailed => SealFailed,
                        _ => {
                            // It can be in place and only not known to be durable.
                            // The next write has to replace it, not the one before.
                            state.content = None;
                            if let Present {
                                version,
                                bytes: now,
                            } = self.snapshot(name)
                                && now.as_ref() == bytes.as_ref()
                            {
                                slot.observed = Some(version);
                            }
                            Io
                        }
                    };
                    slot.last = Some((commit, reply.clone()));
                    return reply;
                }
                slot.last = Some((commit, reply.clone()));
                slot.observed = None;
                if let Some(other) = related.and_then(|b| state.slots.get_mut(&b)) {
                    other.observed = None;
                }
                reply
            }
            StoreCall::Seal { .. } | StoreCall::Transfers { .. } => unreachable!(),
        }
    }
}

/// The replacement takes place, and only the word about it is lost.
#[test]
fn a_write_of_unknown_durability_is_followed_by_the_next_one() {
    #[derive(Default)]
    struct Disk {
        file: Mutex<Vec<u8>>,
        unsure: std::cell::Cell<bool>,
    }
    impl Blocks for Disk {
        fn snapshot(&self, _: &str) -> StoreReply {
            let bytes = self.file.lock().unwrap().clone();
            StoreReply::Present {
                version: version(&bytes),
                bytes: bytes.into(),
            }
        }
        fn commit(
            &self,
            _: &str,
            expected: u64,
            data: &[u8],
            _: Option<(&str, u64)>,
            _: Option<impl FnOnce() -> bool>,
        ) -> StoreReply {
            let mut file = self.file.lock().unwrap();
            if version(&file) != expected {
                return StoreReply::Conflict;
            }
            *file = data.to_vec();
            if self.unsure.take() {
                return StoreReply::Io;
            }
            StoreReply::Durable {
                version: version(&file),
            }
        }
        fn own(&self) -> Result<Box<dyn Send>, StoreReply> {
            Ok(Box::new(()))
        }
        fn set_aside(&self, _: &str, _: u64) -> StoreReply {
            StoreReply::Io
        }
        fn clear(&self, _: &str, _: bool) -> StoreReply {
            StoreReply::Io
        }
    }
    let (disk, round) = (Disk::default(), Mutex::default());
    let send = |commit, op| {
        let call = StoreCall::Transfers {
            round: 1,
            run: 1,
            commit,
            op,
        };
        disk.serve(&round, call, |_| false)
    };
    let write = |seq, bytes: &[u8]| TransferBlock::Write {
        seq,
        bytes: bytes.to_vec().into(),
    };
    assert!(matches!(
        send(0, TransferBlock::Read),
        StoreReply::Present { .. }
    ));
    disk.unsure.set(true);
    assert!(matches!(send(1, write(1, b"[1]")), StoreReply::Io));
    // The same records again, since they are not known to be safe.
    disk.unsure.set(true);
    assert!(matches!(send(2, write(1, b"[1]")), StoreReply::Io));
    assert!(matches!(
        send(3, write(2, b"[2]")),
        StoreReply::Durable { .. }
    ));
    // Back to what was saved last, over what may have taken its place.
    disk.unsure.set(true);
    assert!(matches!(send(4, write(3, b"[3]")), StoreReply::Io));
    assert!(matches!(
        send(5, write(4, b"[2]")),
        StoreReply::Durable { .. }
    ));
    assert_eq!(*disk.file.lock().unwrap(), b"[2]");
    *disk.file.lock().unwrap() = b"[4]".to_vec();
    assert!(matches!(send(6, write(5, b"[5]")), StoreReply::Conflict));
}
