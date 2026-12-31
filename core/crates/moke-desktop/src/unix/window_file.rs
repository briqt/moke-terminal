// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A snapshot lives beside the settings. Two running instances must not overwrite
//! one another's newer file, including when they both started with no file.
use super::directory::Directory;
use crate::window::{Invalid, MAX_BYTES, Window};
use sha2::{Digest, Sha256};
use std::{io, sync::Arc};

const NAME: &str = "window.json";

pub(super) struct WindowFile {
    directory: Arc<Directory>,
    version: Option<[u8; 32]>,
}

impl WindowFile {
    pub(super) fn load(directory: Arc<Directory>) -> io::Result<(Self, Window)> {
        let _lock = directory.lock()?;
        let mut version = None;
        let snapshot = match directory.read(NAME, MAX_BYTES)? {
            None => Window::default(),
            Some(bytes) => match Window::decode(&bytes) {
                Ok(window) => {
                    version = Some(Sha256::digest(&bytes).into());
                    window
                }
                Err(Invalid::Unsupported) => return Err(io::ErrorKind::Unsupported.into()),
                Err(Invalid::Corrupt) => {
                    let name = format!(
                        "{NAME}.bad-{}",
                        crate::new_id().map_err(|_| io::ErrorKind::Other)?
                    );
                    directory.write(&name, &bytes)?;
                    directory.remove(NAME)?;
                    Window::default()
                }
            },
        };
        Ok((Self { directory, version }, snapshot))
    }

    pub(super) fn save(&mut self, bytes: &[u8], current: &dyn Fn() -> bool) -> io::Result<()> {
        let _lock = self.directory.lock()?;
        if !current() {
            return Ok(());
        }
        let on_disk = self
            .directory
            .read(NAME, MAX_BYTES)?
            .map(|data| Sha256::digest(data).into());
        if self.version != on_disk {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        if self.directory.write_if(NAME, bytes, current)? {
            self.version = Some(Sha256::digest(bytes).into());
        }
        Ok(())
    }
}

#[test]
fn corrupt_windows_are_put_aside_but_unknown_and_newer_ones_are_not_replaced() {
    let root = std::env::temp_dir().join(crate::new_id().unwrap());
    std::fs::create_dir(&root).unwrap();
    let path = root.join("settings");
    let dir = Arc::new(Directory::open(&path).unwrap());
    dir.write(NAME, b"{").unwrap();
    let (mut a, empty) = WindowFile::load(dir.clone()).unwrap();
    assert!(empty.tabs.is_empty());
    assert!(
        dir.names()
            .unwrap()
            .iter()
            .any(|s| s.starts_with("window.json.bad-"))
    );
    let (mut b, _) = WindowFile::load(dir.clone()).unwrap();
    let bytes = empty.encode().unwrap();
    a.save(&bytes, &|| false).unwrap();
    assert!(!path.join(NAME).exists());
    a.save(&bytes, &|| true).unwrap();
    assert!(b.save(&bytes, &|| true).is_err());
    dir.write(NAME, br#"{"v":999}"#).unwrap();
    assert!(WindowFile::load(dir).is_err());
    assert_eq!(std::fs::read(path.join(NAME)).unwrap(), br#"{"v":999}"#);
    std::fs::remove_dir_all(root).unwrap();
}
