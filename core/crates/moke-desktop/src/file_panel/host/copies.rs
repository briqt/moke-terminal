// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A read owns everything created for its request until it selects the
//! one token to keep. Open copies are locked across process launches.
#[cfg(unix)]
use crate::unix::file_copy as platform;
#[cfg(windows)]
use crate::windows::storage::copies as platform;
use platform::Copy;
use std::{
    collections::HashMap,
    fs::File,
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
};
#[derive(Default)]
struct State {
    reads: HashMap<u64, HashMap<u64, Copy>>,
    kept: HashMap<u64, (u64, Copy)>,
}
pub(crate) struct Copies {
    home: Option<PathBuf>,
    state: Mutex<State>,
    runtime: tokio::runtime::Handle,
}
impl Copies {
    pub(crate) fn new(home: Option<PathBuf>, runtime: tokio::runtime::Handle) -> Arc<Self> {
        Arc::new(Self {
            home,
            state: Mutex::default(),
            runtime,
        })
    }
    pub(crate) fn clean(&self) -> io::Result<()> {
        platform::clean(self.home.as_deref())
    }
    pub(crate) fn begin(self: &Arc<Self>, pane: u64, id: u64) -> Read {
        self.state.lock().unwrap().reads.insert(id, HashMap::new());
        Read {
            copies: self.clone(),
            id,
            pane,
        }
    }
    pub(crate) fn create(
        &self,
        read: u64,
        token: u64,
        external_name: Option<&str>,
    ) -> io::Result<File> {
        #[cfg(unix)]
        let (copy, output) = Copy::create(self.home.as_deref(), external_name)?;
        #[cfg(windows)]
        let (copy, output) =
            Copy::create(self.home.as_deref(), external_name.unwrap_or("preview"))?;
        let mut state = self.state.lock().unwrap();
        state
            .reads
            .get_mut(&read)
            .ok_or(io::ErrorKind::Interrupted)?
            .insert(token, copy);
        Ok(output)
    }
    pub(crate) fn path(&self, pane: u64, token: u64) -> Option<PathBuf> {
        self.state
            .lock()
            .unwrap()
            .kept
            .get(&token)
            .filter(|(p, _)| *p == pane)
            .map(|(_, c)| c.path().to_owned())
    }
    pub(crate) fn close(&self) {
        let state = std::mem::take(&mut *self.state.lock().unwrap());
        self.runtime.spawn_blocking(move || drop(state));
    }
    pub(crate) fn release(&self, token: u64) {
        if let Some(copy) = self.state.lock().unwrap().kept.remove(&token) {
            self.runtime.spawn_blocking(move || drop(copy));
        }
    }
}
pub(crate) struct Read {
    copies: Arc<Copies>,
    id: u64,
    pane: u64,
}
impl Read {
    pub(crate) fn keep(&self, token: u64) -> bool {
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
