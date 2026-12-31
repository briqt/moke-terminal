// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::Storage;
#[cfg(unix)]
pub(super) use crate::storage::FILES;
use crate::storage::version;
pub(super) use crate::storage::{Blocks, Round};
use moke_kernel::store::{StoreCall, StoreReply};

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
