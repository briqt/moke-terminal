// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Native directory grants are created by the host. Each step reopens
//! the same directory and addresses a single leaf relative to its handle.
use super::*;
use grant::Folder;

pub(crate) struct Child {
    pub name: OsString,
    pub entry: Result<Entry>,
}

pub(crate) enum Entry {
    Folder(Folder),
    File { grant: String, size: u64 },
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
    pub(crate) async fn create(&self, name: &str, restore: bool) -> Result<Self> {
        let dir = self.clone();
        let name = name.to_owned();
        Disk::step(self.path(), true, move |work| {
            for n in 0..=u32::MAX {
                work.check()?;
                let item = moke_domain::files::candidate(&name, n);
                if n == 0 && restore {
                    match dir.entry(OsStr::new(&item)) {
                        Ok(Entry::Folder(child)) => return Ok(child),
                        Err(Error::Missing) => (),
                        _ => return Err(Error::Changed),
                    }
                }
                match dir.mkdir(OsStr::new(&item), work) {
                    Err(Error::Exists) => continue,
                    result => return result,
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
    ) -> Result<Option<String>> {
        let dir = self.clone();
        let name = OsString::from(name);
        Disk::step(self.path(), false, move |_| {
            if let Some(expected) = completed_size
                && matches!(dir.entry(&name),Ok(Entry::File{size,..}) if size==expected)
            {
                return Ok(None);
            }
            dir.fresh(&name).map(Some)
        })
        .await
    }
}

pub(crate) async fn capture(path: PathBuf) -> Result<Folder> {
    Disk::step(path.clone(), false, move |_| Folder::capture(&path)).await
}
