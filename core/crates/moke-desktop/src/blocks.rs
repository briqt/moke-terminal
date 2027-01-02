// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::Storage;
#[cfg(unix)]
pub(super) use crate::storage::FILES;
use crate::storage::version;
pub(super) use crate::storage::{Blocks, Round};
use moke_kernel::store::{StoreCall, StoreReply};
use std::io;

pub(super) const SYNC: &str = "sync.bin";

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
                // The kernel treats invalid settings with a physical version
                // as unreadable but replaceable. Never expose the ciphertext.
                Err(_) if name == SYNC => Present {
                    version: version(&cipher),
                    bytes: Vec::new().into(),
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
        if let Err(reply) = self.before_write(name, expected) {
            return reply;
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

    fn remove_sync(&self, name: &str, expected: u64) -> StoreReply {
        use StoreReply::*;
        let Ok(_lock) = self.lock() else { return Io };
        if let Err(reply) = self.before_write(name, expected) {
            return reply;
        }
        match self.remove(name) {
            Ok(()) => Durable { version: 0 },
            Err(_) => Io,
        }
    }

    fn own(&self) -> Result<Box<dyn Send>, StoreReply> {
        match self.try_lock("transfers.lock") {
            Ok(lock) => Ok(Box::new(lock)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Err(StoreReply::Conflict),
            Err(_) => Err(StoreReply::Io),
        }
    }

    fn set_aside(&self, name: &str, expected: u64) -> StoreReply {
        let Ok(_lock) = self.lock() else {
            return StoreReply::Io;
        };
        match self.read(name) {
            Ok(Some(cipher)) if version(&cipher) == expected => match self.keep(name, &cipher) {
                Ok(()) => StoreReply::Durable { version: expected },
                Err(_) => StoreReply::Io,
            },
            Ok(_) => StoreReply::Conflict,
            Err(_) => StoreReply::Io,
        }
    }

    fn clear(&self, name: &str, opened: bool) -> StoreReply {
        let Ok(_lock) = self.lock() else {
            return StoreReply::Io;
        };
        let cleared = if opened {
            self.remove(name).and_then(|()| self.remove(&copy(name)))
        } else {
            self.read(name).and_then(|cipher| match cipher {
                Some(cipher) => self.keep(name, &cipher).and_then(|()| self.remove(name)),
                None => Ok(()),
            })
        };
        match cleared {
            Ok(()) => StoreReply::Durable { version: 0 },
            Err(_) => StoreReply::Io,
        }
    }
}

fn copy(name: &str) -> String {
    format!("{name}.old")
}

impl Storage {
    /// Check the caller's version under the writer lock. A damaged backup
    /// configuration stays in place until a byte-for-byte copy is durable.
    fn before_write(&self, name: &str, expected: u64) -> Result<(), StoreReply> {
        use StoreReply::*;
        let bytes = match self.snapshot(name) {
            Present { version, bytes } if version == expected => bytes,
            Missing { version } if version == expected => return Ok(()),
            Present { .. } | Missing { .. } => return Err(Conflict),
            error => return Err(error),
        };
        if name == SYNC {
            #[derive(serde::Deserialize)]
            struct Address {
                url: String,
            }
            if !serde_json::from_slice::<Address>(bytes.as_ref())
                .is_ok_and(|a| !a.url.trim().is_empty())
            {
                let Some(cipher) = self.read(name).map_err(|_| Io)? else {
                    return Err(Conflict);
                };
                if version(&cipher) != expected {
                    return Err(Conflict);
                }
                let mut path = copy(name);
                if let Some(first) = self.read(&path).map_err(|_| Io)? {
                    if first == cipher {
                        return Ok(());
                    }
                    path = format!("{path}-{expected:016x}");
                    if let Some(previous) = self.read(&path).map_err(|_| Io)? {
                        return if previous == cipher {
                            Ok(())
                        } else {
                            Err(Conflict)
                        };
                    }
                }
                if !self.write(&path, &cipher, || true).map_err(|_| Io)? {
                    return Err(Io);
                }
            }
        }
        Ok(())
    }
    /// Preserve unreadable directory records before starting a new set.
    /// Recheck under the writer lock so a concurrent repair wins.
    pub(crate) fn recover_folders(&self) -> io::Result<()> {
        let name = "folder-transfers.bin";
        let _lock = self.lock()?;
        if let Some(bytes) = self.read(name)? {
            if self.transform(name, &bytes, false).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            self.keep(name, &bytes)?;
            self.remove(name)?;
        }
        Ok(())
    }

    /// Under the store lock. The first copy is the most likely to be whole.
    fn keep(&self, name: &str, cipher: &[u8]) -> io::Result<()> {
        let copy = copy(name);
        if self.read(&copy)?.is_none() {
            self.write(&copy, cipher, || true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "blocks_tests.rs"]
mod tests;
