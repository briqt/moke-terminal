// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Storage, private};
use crate::window::{Invalid, MAX_BYTES, Window};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read},
    path::Path,
};

pub struct WindowFile {
    store: Storage,
    name: &'static str,
    admin: bool,
    version: Option<[u8; 32]>,
}

impl WindowFile {
    pub fn open(profile: Option<&Path>) -> io::Result<(Self, Window)> {
        let store = profile.map_or_else(Storage::open, Storage::open_profile)?;
        Self::load(store, private::elevated()?)
    }
    fn load(store: Storage, admin: bool) -> io::Result<(Self, Window)> {
        let mut file = Self {
            store,
            admin,
            name: if admin {
                "window.admin.json"
            } else {
                "window.json"
            },
            version: None,
        };
        let _lock = file.store.lock()?;
        let window = match file.read()? {
            None => Window::default(),
            Some(bytes) => match Window::decode(&bytes) {
                Ok(window) => {
                    file.version = Some(Sha256::digest(&bytes).into());
                    window
                }
                Err(Invalid::Unsupported) => return Err(io::ErrorKind::Unsupported.into()),
                Err(Invalid::Corrupt) => {
                    let bad = format!(
                        "{}.bad-{}",
                        file.name,
                        crate::new_id().map_err(|e| io::Error::other(e.to_string()))?
                    );
                    private::replace(
                        &file.store.root.join(file.name),
                        &file.store.root.join(bad),
                        false,
                    )?;
                    Window::default()
                }
            },
        };
        Ok((file, window))
    }

    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        let path = self.store.root.join(self.name);
        let file = match private::read(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if self.admin && !private::admin_owned(&file)? {
            drop(file);
            std::fs::remove_file(path)?;
            return Ok(None);
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    pub fn save(&mut self, data: &[u8], current: &dyn Fn() -> bool) -> io::Result<()> {
        let _lock = self.store.lock()?;
        if !current() {
            return Ok(());
        }
        let version = self.read()?.map(|b| <[u8; 32]>::from(Sha256::digest(b)));
        if self.version != version {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        if self
            .store
            .write_file(self.name, data, self.admin, || true, current)?
        {
            self.version = Some(Sha256::digest(data).into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn interrupted_and_obsolete_writes_leave_the_complete_record_in_place() {
        let dir = std::env::temp_dir().join(crate::new_id().unwrap());
        let root = dir.join(".moke");
        fs::create_dir(&dir).unwrap();
        let open = || Storage::open_profile(&dir).unwrap();
        let name = root.join("window.json");
        {
            let (mut first, _) = WindowFile::load(open(), false).unwrap();
            let (mut stale, _) = WindowFile::load(open(), false).unwrap();
            let complete = Window::default().encode().unwrap();
            first.save(&complete, &|| true).unwrap();
            // Let the staging write finish, then freeze at replacement.
            let writing = std::cell::Cell::new(true);
            first
                .save(b"interrupted", &|| writing.replace(false))
                .unwrap();
            assert_eq!(fs::read(&name).unwrap(), complete);
            assert!(stale.save(b"obsolete", &|| true).is_err());
            assert_eq!(fs::read(&name).unwrap(), complete);
            fs::write(root.join("window.admin.json"), &complete).unwrap();
            assert!(
                !private::admin_owned(&private::read(&root.join("window.admin.json")).unwrap())
                    .unwrap()
            );
            let _ = WindowFile::load(open(), true).unwrap();
            assert!(!root.join("window.admin.json").exists());
            if private::elevated().unwrap() {
                let (mut elevated, _) = WindowFile::load(open(), true).unwrap();
                elevated.save(&complete, &|| true).unwrap();
                assert!(
                    private::admin_owned(&private::read(&root.join("window.admin.json")).unwrap())
                        .unwrap()
                );
            }
            fs::write(&name, b"{").unwrap();
            let (_, window) = WindowFile::load(open(), false).unwrap();
            assert!(window.tabs.is_empty() && !name.exists());
            fs::write(&name, br#"{"v":2}"#).unwrap();
            assert!(WindowFile::load(open(), false).is_err());
            assert!(name.is_file());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
