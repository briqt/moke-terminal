// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A read owns everything created for its request until it selects the
//! one token to keep. Open copies are locked across process launches.
use crate::unix::directory::Directory;
use std::{
    collections::HashMap,
    fs::{File, Permissions},
    io,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
    sync::{Arc, Mutex},
};

struct Copy {
    directory: Directory,
    file: File,
    path: PathBuf,
    name: String,
}
impl Drop for Copy {
    fn drop(&mut self) {
        if let (Ok(expected), Ok(current)) = (
            self.file.metadata(),
            self.directory
                .file(&self.name, libc::O_RDONLY)
                .and_then(|f| f.metadata()),
        ) && (expected.dev(), expected.ino()) == (current.dev(), current.ino())
        {
            let _ = self.directory.remove(&self.name);
        }
    }
}
#[derive(Default)]
struct State {
    reads: HashMap<u64, HashMap<u64, Copy>>,
    kept: HashMap<u64, (u64, Copy)>,
}
pub(super) struct Copies {
    home: Option<PathBuf>,
    state: Mutex<State>,
    runtime: tokio::runtime::Handle,
}
impl Copies {
    pub(super) fn new(home: Option<PathBuf>, runtime: tokio::runtime::Handle) -> Arc<Self> {
        Arc::new(Self {
            home,
            state: Mutex::default(),
            runtime,
        })
    }
    fn root(&self) -> io::Result<PathBuf> {
        let root = self
            .home
            .clone()
            .unwrap_or_else(std::env::temp_dir)
            .canonicalize()?;
        // SAFETY: geteuid has no preconditions.
        Ok(root.join(format!("moke-files-{}", unsafe { libc::geteuid() })))
    }
    pub(super) fn clean(&self) -> io::Result<()> {
        let root = self.root()?;
        if !root.exists() {
            return Ok(());
        }
        let dir = Directory::temporary(&root)?;
        for name in dir.names()? {
            if let Some((id, _)) = name.strip_prefix("copy-").and_then(|s| s.split_once('-'))
                && id.len() == 32
                && id.bytes().all(|b| b.is_ascii_hexdigit())
                && let Ok(file) = dir.file(&name, libc::O_RDONLY)
                && file.try_lock().is_ok()
            {
                let _ = dir.remove(&name);
            }
        }
        Ok(())
    }
    pub(super) fn begin(self: &Arc<Self>, pane: u64, id: u64) -> Read {
        self.state.lock().unwrap().reads.insert(id, HashMap::new());
        Read {
            copies: self.clone(),
            id,
            pane,
        }
    }
    pub(super) fn create(&self, read: u64, token: u64, name: &str) -> io::Result<File> {
        let root = self.root()?;
        let directory = Directory::temporary(&root)?;
        let suffix = &name[name.ceil_char_boundary(name.len().saturating_sub(208))..];
        let name = format!(
            "copy-{}-{suffix}",
            crate::new_id().map_err(|_| io::ErrorKind::Other)?
        );
        let file = directory.file(&name, libc::O_CREAT | libc::O_EXCL | libc::O_RDWR)?;
        let copy = Copy {
            directory,
            file,
            path: root.join(&name),
            name,
        };
        copy.file.try_lock()?;
        copy.file.set_permissions(Permissions::from_mode(0o400))?;
        if copy.file.metadata()?.nlink() != 1 {
            return Err(io::ErrorKind::NotFound.into());
        }
        let output = copy.file.try_clone()?;
        let mut state = self.state.lock().unwrap();
        state
            .reads
            .get_mut(&read)
            .ok_or(io::ErrorKind::Interrupted)?
            .insert(token, copy);
        Ok(output)
    }
    pub(super) fn path(&self, pane: u64, token: u64) -> Option<PathBuf> {
        self.state
            .lock()
            .unwrap()
            .kept
            .get(&token)
            .filter(|(p, _)| *p == pane)
            .map(|(_, c)| c.path.clone())
    }
    pub(super) fn close(&self) {
        let state = std::mem::take(&mut *self.state.lock().unwrap());
        self.runtime.spawn_blocking(move || drop(state));
    }
    pub(super) fn release(&self, token: u64) {
        if let Some(copy) = self.state.lock().unwrap().kept.remove(&token) {
            self.runtime.spawn_blocking(move || drop(copy));
        }
    }
}
pub(super) struct Read {
    copies: Arc<Copies>,
    id: u64,
    pane: u64,
}
impl Read {
    pub(super) fn keep(&self, token: u64) -> bool {
        let mut state = self.copies.state.lock().unwrap();
        let Some(copy) = state.reads.get_mut(&self.id).and_then(|r| r.remove(&token)) else {
            return false;
        };
        state.kept.insert(token, (self.pane, copy));
        true
    }
}
impl Drop for Read {
    fn drop(&mut self) {
        if let Some(files) = self.copies.state.lock().unwrap().reads.remove(&self.id)
            && !files.is_empty()
        {
            self.copies.runtime.spawn_blocking(move || drop(files));
        }
    }
}
