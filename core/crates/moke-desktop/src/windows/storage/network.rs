// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Storage, dpapi, private};
use crate::network::{Options, Vault};
use std::{
    fs::{self, File},
    io,
    path::Path,
};
use zeroize::Zeroizing;

const NAME: &str = "node-state.bin";

struct NodeStore {
    storage: Storage,
    _lock: File,
    _directory: File,
}

impl Vault for NodeStore {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        self.storage
            .read(NAME)?
            .map(|bytes| dpapi::transform(NAME, &bytes, false).map(Zeroizing::new))
            .transpose()
    }
    fn save(&mut self, data: &[u8]) -> io::Result<()> {
        let cipher = dpapi::transform(NAME, data, true)?;
        let _guard = self.storage.lock()?;
        self.storage.write(NAME, &cipher, || true).map(|_| ())
    }
}

impl Storage {
    /// Only the installed sibling can receive credentials. Keep the profile
    /// exclusively bound for the lifetime of the node store and its callbacks.
    pub fn network_options(self) -> io::Result<Options> {
        let executable = std::env::current_exe()?.with_file_name("moke-netbridge.exe");
        let lock = private::try_lock(&self.root.join("network.lock"))?;
        let temp = self.root.join("network-tmp");
        let directory = private::directory(&temp)?;
        cleanup(&temp)?;
        Ok(Options {
            executable,
            temp,
            vault: Box::new(NodeStore {
                storage: self,
                _lock: lock,
                _directory: directory,
            }),
        })
    }
}

// A forced job shutdown can leave the helper's empty directories. Only
// remove named, empty working directories, and never descend through a link.
fn cleanup(root: &Path) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry
            .file_name()
            .to_str()
            .and_then(|s| s.strip_prefix("moke-netbridge-"))
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
            || !entry.file_type()?.is_dir()
        {
            continue;
        }
        let path = entry.path();
        let Ok(guard) = private::directory(&path) else {
            continue;
        };
        for child in fs::read_dir(&path)? {
            let child = child?;
            if child.file_type()?.is_dir()
                && child.file_name().to_str().is_some_and(|name| {
                    !name.is_empty() && name.bytes().all(|c| c.is_ascii_hexdigit())
                })
            {
                let _ = fs::remove_dir(child.path());
            }
        }
        drop(guard);
        let _ = fs::remove_dir(path);
    }
    Ok(())
}

#[test]
fn node_data_is_exclusive_encrypted_and_never_treated_as_missing_on_corruption() {
    let root = std::env::temp_dir().join(crate::new_id().unwrap());
    std::fs::create_dir(&root).unwrap();
    let open = || Storage::at(root.clone()).unwrap().network_options();
    let mut active = open().unwrap();
    assert!(open().is_err());
    let sample = b"synthetic node state";
    assert!(active.vault.load().unwrap().is_none());
    active.vault.save(sample).unwrap();
    drop(active);
    let cipher = std::fs::read(root.join(NAME)).unwrap();
    assert!(!cipher.windows(sample.len()).any(|w| w == sample));
    let reopened = open().unwrap();
    assert_eq!(reopened.vault.load().unwrap().unwrap().as_slice(), sample);
    std::fs::write(root.join(NAME), []).unwrap();
    assert!(reopened.vault.load().is_err());
    drop(reopened);
    std::fs::remove_dir_all(root).unwrap();
}
