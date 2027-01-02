// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::directory::Directory;
use crate::{
    local_shell::Catalog,
    preferences::{Patch, Settings, default_id, document::Opaque, read},
    remote::Result,
};
use serde_json::Value;
use std::{io, path::Path};

const SETTINGS: &str = "settings.json";
const LIMIT: usize = 1 << 20;

pub struct Preferences(pub(super) std::sync::Arc<Directory>);
impl Preferences {
    pub fn open_directory(path: &Path) -> io::Result<Self> {
        Directory::open(path).map(|dir| Self(std::sync::Arc::new(dir)))
    }

    fn load(&self) -> Result<(Settings, Opaque)> {
        let Some(bytes) = self.0.read(SETTINGS, LIMIT).map_err(|_| "read")? else {
            return Ok(Default::default());
        };
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let value = serde_json::from_slice(bytes).map_err(|_| "read")?;
        let (settings, opaque) = Opaque::decode(value);
        if opaque.unsupported_root {
            return Err("read");
        }
        Ok((settings, opaque))
    }

    pub(crate) fn shell_preferences(&self) -> Result<crate::local_shell::Preferences> {
        Ok(self.load()?.0.shells)
    }

    pub(crate) fn host_menu(&self, list: &mut Value) -> Result<()> {
        self.load()?.0.host_menu(list);
        Ok(())
    }

    pub(crate) fn touch_config(&self, id: &str) -> Result<()> {
        let _lock = self.0.lock().map_err(|_| "write")?;
        let (mut latest, opaque) = self.load()?;
        latest.touch_config(id, crate::remote::now());
        self.write(&latest, &opaque)
    }

    pub fn settings(&self) -> Result<Value> {
        self.load().map(|(settings, _)| read(&settings))
    }

    pub(crate) fn backup(
        &self,
        change: crate::preferences::backup::Change,
    ) -> Result<moke_kernel::store::SyncReply> {
        let _lock = change
            .writing()
            .then(|| self.0.lock())
            .transpose()
            .map_err(|_| "write")?;
        let (mut latest, mut opaque) = self.load()?;
        change.run(&mut latest, &mut opaque, |s, o| self.write(s, o))
    }

    pub fn set(&self, patch: &Value, catalog: Option<&Catalog>) -> Result<Value> {
        let change = Patch::new(patch, |key| default_id(catalog, key))?;
        let _lock = self.0.lock().map_err(|_| "write")?;
        let (mut latest, mut opaque) = self.load()?;
        change.apply(&mut latest, &mut opaque);
        self.write(&latest, &opaque)?;
        Ok(read(&latest))
    }
    fn write(&self, latest: &Settings, opaque: &Opaque) -> Result<()> {
        let encoded = opaque.encode(latest).map_err(|_| "write")?;
        if encoded.len() > LIMIT {
            return Err("write");
        }
        self.0.write(SETTINGS, &encoded).map_err(|_| "write")
    }
}
