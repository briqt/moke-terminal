// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One adapter per kernel. Dispatch HostRequest::Storage on a blocking worker.
//! Desktop preferences have no representation in the kernel's backup blocks.
#[path = "../blocks.rs"]
mod blocks;
pub mod copies;
pub mod crashes;
mod dpapi;
pub mod images;
mod network;
mod private;
mod window;
pub use private::elevated;
pub(crate) use private::{recovery_file, redirects, retry_if};
pub use window::WindowFile;

use crate::preferences::document;
pub use crate::preferences::{Settings, Terminal};
use moke_kernel::store::StoreCall;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectoryAccess {
    Private,
    TooBroad,
    Unverified,
}

#[must_use = "surface directory warnings and forward the kernel reply"]
pub struct BlockAnswer {
    pub access: DirectoryAccess,
    pub reply: moke_kernel::store::StoreReply,
}

#[must_use = "surface directory warnings and the recovery path"]
pub struct Loaded {
    pub settings: Settings,
    pub recovered: Option<PathBuf>,
    pub access: DirectoryAccess,
    opaque: document::Opaque,
}

impl Loaded {
    /// A valid document with a different root must be reported to the user
    /// and preserved intact. Defaults are only a read-only projection.
    pub fn unsupported_root(&self) -> bool {
        self.opaque.unsupported_root
    }
}

pub struct Storage {
    root: PathBuf,
    directory: File,
    round: Mutex<blocks::Round>,
}

const SETTINGS: &str = "settings.json";
impl Storage {
    fn transform(&self, name: &str, bytes: &[u8], seal: bool) -> io::Result<Vec<u8>> {
        dpapi::transform(name, bytes, seal)
    }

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

    pub fn open() -> io::Result<Self> {
        Self::at(super::profile()?.join(".moke"))
    }
    /// Use a separate profile for an isolated host. Never accept this path
    /// from terminal output or a settings document.
    pub fn open_profile(profile: &std::path::Path) -> io::Result<Self> {
        if !profile.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Self::at(profile.join(".moke"))
    }
    fn at(root: PathBuf) -> io::Result<Self> {
        let directory = private::directory(&root)?;
        let store = Self {
            root,
            directory,
            round: Mutex::default(),
        };
        store.cleanup();
        Ok(store)
    }

    pub fn directory_access(&self) -> DirectoryAccess {
        private::access(&self.directory)
    }

    pub fn load(&self) -> io::Result<Loaded> {
        // Atomic replacement lets readers keep a complete snapshot without
        // opening a writable lock file. Only quarantine needs serialization.
        self.read_settings(false)
    }

    pub fn update(&self, edit: impl FnOnce(&mut Settings)) -> io::Result<Loaded> {
        self.edit(|s, _| edit(s)).map(|(loaded, ())| loaded)
    }

    pub(crate) fn backup(
        &self,
        change: crate::preferences::backup::Change,
    ) -> crate::remote::Result<moke_kernel::store::SyncReply> {
        let _lock = self.lock().map_err(|_| "write")?;
        let mut latest = self.read_settings(true).map_err(|_| "read")?;
        if latest.unsupported_root() || latest.recovered.is_some() {
            return Err("read");
        }
        change.run(&mut latest.settings, &mut latest.opaque, |s, o| {
            let bytes = o.encode(s).map_err(|_| "write")?;
            self.write(SETTINGS, &bytes, || true)
                .map(|_| ())
                .map_err(|_| "write")
        })
    }

    pub fn apply_patch(&self, patch: crate::preferences::Patch<'_>) -> io::Result<Loaded> {
        self.edit(|s, opaque| patch.apply(s, opaque))
            .map(|(loaded, ())| loaded)
    }

    /// Probe without holding the store lock, then merge into a fresh snapshot.
    pub fn refresh_shells(&self) -> io::Result<(Loaded, crate::local_shell::Catalog)> {
        let first = self.load()?;
        let probe = super::probe(&first.settings.shells)?;
        let (mut loaded, catalog) = self.edit(|s, _| probe.merge(&mut s.shells))?;
        loaded.recovered = loaded.recovered.or(first.recovered);
        Ok((loaded, catalog))
    }

    fn edit<T>(
        &self,
        edit: impl FnOnce(&mut Settings, &mut document::Opaque) -> T,
    ) -> io::Result<(Loaded, T)> {
        let _lock = self.lock()?;
        let mut loaded = self.read_settings(true)?;
        let result = edit(&mut loaded.settings, &mut loaded.opaque);
        let bytes = loaded.opaque.encode(&loaded.settings)?;
        self.write(SETTINGS, &bytes, || true)?;
        Ok((loaded, result))
    }

    fn read_settings(&self, locked: bool) -> io::Result<Loaded> {
        let mut loaded = Loaded {
            settings: Settings::default(),
            recovered: None,
            access: self.directory_access(),
            opaque: Default::default(),
        };
        let Some(bytes) = self.read(SETTINGS)? else {
            return Ok(loaded);
        };
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        match serde_json::from_slice::<Value>(bytes) {
            Ok(doc) => (loaded.settings, loaded.opaque) = document::Opaque::decode(doc),
            Err(_) if !locked => {
                let _lock = self.lock()?;
                return self.read_settings(true);
            }
            Err(_) => {
                for i in 1u64.. {
                    let path = self.root.join(format!("{SETTINGS}.bad-{i}"));
                    match private::replace(&self.root.join(SETTINGS), &path, false) {
                        Ok(()) => {
                            loaded.recovered = Some(path);
                            break;
                        }
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        Ok(loaded)
    }

    fn cleanup(&self) {
        // A live writer owns this lock. Skip cleanup if read-only or busy.
        let Ok(lock) = private::read(&self.root.join("store.lock")) else {
            return;
        };
        if lock.try_lock().is_err() {
            return;
        }
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_str().is_some_and(temporary_name)
                && entry.file_type().is_ok_and(|t| t.is_file())
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    fn lock(&self) -> io::Result<File> {
        private::lock(&self.root.join("store.lock"))
    }
    /// Stays locked until it is dropped, for data that one process at a time
    /// may use. `WouldBlock` while another one does.
    fn try_lock(&self, name: &str) -> io::Result<File> {
        private::try_lock(&self.root.join(name))
    }
    /// Call under store.lock.
    fn remove(&self, name: &str) -> io::Result<()> {
        match fs::remove_file(self.root.join(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
    fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        let mut file = match private::read(&self.root.join(name)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    /// Call under store.lock. Retry only the rename, never the authorization.
    fn write(
        &self,
        name: &str,
        bytes: &[u8],
        authorize: impl FnOnce() -> bool,
    ) -> io::Result<bool> {
        self.write_file(name, bytes, false, authorize, &|| true)
    }
    fn write_file(
        &self,
        name: &str,
        bytes: &[u8],
        admin: bool,
        authorize: impl FnOnce() -> bool,
        current: &dyn Fn() -> bool,
    ) -> io::Result<bool> {
        let tmp = self.root.join(temporary()?);
        let mut f = if admin {
            private::stage_admin(&tmp)?
        } else {
            private::stage(&tmp)?
        };
        let result = (|| {
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            if !authorize() {
                return Ok(false);
            }
            private::replace_if(&tmp, &self.root.join(name), true, current)
        })();
        if !matches!(result, Ok(true)) {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

fn temporary() -> io::Result<String> {
    Ok(format!(
        ".moke-write-{}.tmp",
        crate::new_id().map_err(|e| io::Error::other(e.to_string()))?
    ))
}

fn temporary_name(name: &str) -> bool {
    name.strip_prefix(".moke-write-")
        .and_then(|s| s.strip_suffix(".tmp"))
        .is_some_and(|s| {
            s.len() == 32
                && s.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        })
}

#[cfg(test)]
mod tests;
