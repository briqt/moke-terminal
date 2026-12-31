// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    Catalog, KeyInput, Result, Semaphore,
    config::{READS, reading},
};
use serde_json::Value;
use std::{fs::File, path::Path, sync::atomic::AtomicBool};
use zeroize::Zeroizing;

/// Opens an ordinary file and nothing else. To open a pipe or a device can take forever.
pub(super) fn open_file(path: &Path) -> Option<File> {
    std::fs::metadata(path).ok()?.is_file().then_some(())?;
    let file = File::open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

fn read_file(path: &str) -> Result<Zeroizing<String>> {
    use std::io::Read;
    let mut text = Zeroizing::new(String::new());
    open_file(Path::new(path))
        .ok_or("keyFile")?
        .take((crate::catalog::KEY_LIMIT + 1) as u64)
        .read_to_string(&mut text)
        .map_err(|_| "keyFile")?;
    Ok(text)
}

impl Catalog {
    pub async fn save_key(&self, input: KeyInput, cancel: &AtomicBool) -> Result<Value> {
        self.shared
            .save_key(input, cancel, |path| async move {
                static FILES: Semaphore = Semaphore::const_new(READS);
                reading(&FILES, move || read_file(&path)).await
            })
            .await
    }
}
