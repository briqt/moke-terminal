// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Native directory grants are created by the host. Each step reopens
//! the same directory and addresses a single leaf relative to its handle.
use super::*;
use grant::Folder;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

/// A local file number can satisfy just one remote entry per directory.
/// This also covers spelling aliases and two different sanitized names.
#[derive(Clone, Default)]
pub(crate) struct Claims(Arc<Mutex<HashSet<u128>>>);
impl Claims {
    fn take(&self, id: u128) -> bool {
        self.0.lock().unwrap().insert(id)
    }
}

pub(crate) struct Child {
    pub name: OsString,
    pub entry: Result<Entry>,
}

pub(crate) enum Entry {
    Folder(Folder),
    File {
        grant: String,
        size: u64,
        number: u128,
    },
}

impl Folder {
    pub(crate) fn encode(&self) -> Result<String> {
        serde_json::to_string(self).map_err(|_| Error::Invalid)
    }
    pub(crate) fn decode(encoded: &str) -> Result<Self> {
        let folder: Self = serde_json::from_str(encoded).map_err(|_| Error::Invalid)?;
        if !folder.path().is_absolute() {
            return Err(Error::Invalid);
        }
        Ok(folder)
    }
    pub(crate) async fn validate(&self) -> Result<()> {
        let dir = self.clone();
        Disk::step(self.path(), false, move |_| dir.check_root()).await
    }
    pub(crate) async fn children(&self) -> Result<Vec<Child>> {
        let dir = self.clone();
        Disk::step(self.path(), false, move |work| dir.list(work)).await
    }
    pub(crate) async fn create(&self, name: &str, claims: Option<Claims>) -> Result<Self> {
        let dir = self.clone();
        let name = name.to_owned();
        Disk::step(self.path(), true, move |work| {
            for n in 0..=u32::MAX {
                work.check()?;
                let item = moke_domain::files::candidate(&name, n);
                if let Some(seen) = &claims {
                    match dir.entry(OsStr::new(&item)) {
                        Ok(Entry::Folder(child)) if seen.take(child.number()) => return Ok(child),
                        Ok(_) => continue,
                        Err(Error::Missing) => (),
                        Err(e) => return Err(e),
                    }
                }
                match dir.mkdir(OsStr::new(&item), work) {
                    Err(Error::Exists) => continue,
                    Ok(child) => {
                        if let Some(seen) = &claims {
                            seen.take(child.number());
                        }
                        return Ok(child);
                    }
                    Err(e) => return Err(e),
                }
            }
            Err(Error::Exists)
        })
        .await
    }
    /// A fresh save grant has no overwrite approval, even if a file
    /// appears between this decision and the eventual exclusive create.
    pub(crate) async fn destination(
        &self,
        name: &str,
        completed_size: Option<u64>,
        claims: Option<Claims>,
    ) -> Result<Option<String>> {
        let Some(seen) = claims else {
            return self.fresh(OsStr::new(name)).map(Some);
        };
        let dir = self.clone();
        let name = name.to_owned();
        Disk::step(self.path(), false, move |work| {
            for n in 0..=u32::MAX {
                work.check()?;
                let item = moke_domain::files::candidate(&name, n);
                let leaf = OsStr::new(&item);
                match dir.entry(leaf) {
                    Ok(Entry::File { size, number, .. }) if seen.take(number) => {
                        if completed_size == Some(size) {
                            return Ok(None);
                        }
                        return dir.fresh(leaf).map(Some);
                    }
                    Ok(_) => continue,
                    Err(Error::Missing) => return dir.fresh(leaf).map(Some),
                    Err(e) => return Err(e),
                }
            }
            Err(Error::Exists)
        })
        .await
    }
}

pub(crate) async fn capture(path: PathBuf) -> Result<Folder> {
    Disk::step(path.clone(), false, move |_| Folder::capture(&path)).await
}

/// Recheck the actual destination volume only after creation or a write
/// failed. A failed space query is not evidence that the volume is full.
pub(crate) async fn full(tree: &str, needed: u64) -> bool {
    let Ok(grant) = grant::Grant::decode(tree) else {
        return false;
    };
    Disk::step(grant.path(), false, move |_| grant.free_bytes())
        .await
        .is_ok_and(|n| n < needed.max(1))
}
