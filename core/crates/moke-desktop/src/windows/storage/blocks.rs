// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{BlockAnswer, Storage, dpapi};
use moke_kernel::store::{Block, StoreCall, StoreReply};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Round {
    active: Option<u64>,
    sealed: u64,
    slots: HashMap<Block, Slot>,
}

#[derive(Default)]
struct Slot {
    fence: u64,
    last: Option<(u64, StoreReply)>,
}

fn file(name: Block) -> Option<&'static str> {
    Some(match name {
        Block::Hosts => "hosts.bin",
        Block::Networks => "networks.bin",
        Block::Keys => "keys.bin",
        Block::Trust => "trust.bin",
        Block::Layout => "layout.bin",
        Block::Sync | Block::Transfers => return None,
    })
}

fn version(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(Sha256::digest(bytes)[..8].try_into().unwrap()).max(1)
}

impl Storage {
    /// Serialize answers, including late writes, with resolve and seal.
    /// A fingerprint waiter is claimed only after the version check and
    /// immediately before replacement. Other calls never invoke claim.
    pub fn answer(&self, call: StoreCall, claim: impl FnOnce(u64) -> bool) -> BlockAnswer {
        let reply = self.dispatch(call, claim);
        BlockAnswer {
            reply,
            access: self.directory_access(),
        }
    }

    fn dispatch(&self, call: StoreCall, claim: impl FnOnce(u64) -> bool) -> StoreReply {
        use StoreReply::*;
        let Ok(mut state) = self.round.lock() else {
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
        let slot = state.slots.entry(block).or_default();
        match call {
            StoreCall::Read { .. } => self.snapshot(name),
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
                let reply =
                    self.commit(name, expected, bytes.as_ref(), || waiter.is_none_or(claim));
                slot.last = Some((commit, reply.clone()));
                reply
            }
            StoreCall::Seal { .. } | StoreCall::Transfers { .. } => unreachable!(),
        }
    }

    fn snapshot(&self, name: &str) -> StoreReply {
        use StoreReply::*;
        match self.read(name) {
            Ok(None) => Missing { version: 0 },
            Ok(Some(cipher)) => match dpapi::transform(name, &cipher, false) {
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
        claim: impl FnOnce() -> bool,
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
        let Ok(cipher) = dpapi::transform(name, data, true) else {
            return SealFailed;
        };
        match self.write(name, &cipher, claim) {
            Ok(true) => Durable {
                version: version(&cipher),
            },
            Ok(false) => Refused,
            Err(_) => Io,
        }
    }
}
