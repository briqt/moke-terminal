// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::Storage;
use moke_kernel::store::{Block, StoreCall, StoreReply};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Mutex};

#[derive(Default)]
pub(super) struct Round {
    active: Option<u64>,
    sealed: u64,
    slots: HashMap<Block, Slot>,
}

#[derive(Default)]
struct Slot {
    observed: Option<u64>,
    fence: u64,
    last: Option<(u64, StoreReply)>,
}

pub(super) const FILES: [(Block, &str); 5] = [
    (Block::Hosts, "hosts.bin"),
    (Block::Networks, "networks.bin"),
    (Block::Keys, "keys.bin"),
    (Block::Trust, "trust.bin"),
    (Block::Layout, "layout.bin"),
];

fn file(name: Block) -> Option<&'static str> {
    FILES
        .iter()
        .find_map(|&(block, path)| (block == name).then_some(path))
}

fn version(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(Sha256::digest(bytes)[..8].try_into().unwrap()).max(1)
}

/// Where the blocks are kept.
pub(super) trait Blocks {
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
            StoreCall::Transfers { .. } => return Refused,
        };
        let Some(name) = file(block) else {
            return Refused;
        };
        if round <= state.sealed || *state.active.get_or_insert(round) != round {
            return Refused;
        }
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
                reply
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
                if commit <= slot.fence || waiter.is_some() && block != Block::Trust {
                    return Refused;
                }
                if let Some((id, reply)) = &slot.last {
                    if *id == commit {
                        return reply.clone();
                    }
                    if *id > commit {
                        return Refused;
                    }
                }
                let Some(bytes) = bytes else {
                    return Refused;
                };
                let reply = self.commit(
                    name,
                    expected,
                    bytes.as_ref(),
                    dependency,
                    waiter.map(|id| move || claim(id)),
                );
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

impl Storage {
    pub(super) fn dispatch(&self, call: StoreCall, claim: impl FnOnce(u64) -> bool) -> StoreReply {
        self.serve(&self.round, call, claim)
    }
}

impl Blocks for Storage {
    fn snapshot(&self, name: &str) -> StoreReply {
        use StoreReply::*;
        match self.read(name) {
            Ok(None) => Missing { version: 0 },
            Ok(Some(cipher)) => match self.transform(name, &cipher, false) {
                Ok(bytes) => Present {
                    version: version(&cipher),
                    bytes: bytes.into(),
                },
                Err(_) => Unreadable,
            },
            Err(_) => Io,
        }
    }

    fn commit(
        &self,
        name: &str,
        expected: u64,
        data: &[u8],
        dependency: Option<(&str, u64)>,
        mut claim: Option<impl FnOnce() -> bool>,
    ) -> StoreReply {
        use StoreReply::*;
        let Ok(_lock) = self.lock() else {
            return Io;
        };
        match self.snapshot(name) {
            Present { version, .. } | Missing { version } if version == expected => {}
            Present { .. } | Missing { .. } => return Conflict,
            error => return error,
        }
        if let Some((other, seen)) = dependency {
            let Ok(current) = self.read(other) else {
                return Io;
            };
            if current.as_deref().map_or(0, version) != seen {
                return Conflict;
            }
        }
        let Ok(cipher) = self.transform(name, data, true) else {
            return SealFailed;
        };
        let handshake = claim.is_some();
        match self.write(name, &cipher, || claim.take().is_none_or(|f| f())) {
            Ok(true) => Durable {
                version: version(&cipher),
            },
            Ok(false) => Refused,
            // A failure can happen before staging or even after replacement.
            // Only confirm a rollback under the lock, with the original
            // version still readable and a live claim taken exactly once.
            Err(_) if handshake => match self.snapshot(name) {
                Present { version, .. } | Missing { version } if version == expected => {
                    if claim.is_none_or(|f| f()) {
                        TrustRolledBack
                    } else {
                        Refused
                    }
                }
                _ => Io,
            },
            Err(_) => Io,
        }
    }
}
