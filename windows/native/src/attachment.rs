// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::session::Result;
use moke_desktop::{local_shell::ShellId, windows::storage::images};

pub enum Attachment {
    Files(Vec<String>),
    Image(images::Image),
}

impl Attachment {
    /// Called after releasing the clipboard. Image I/O stays on its worker.
    pub fn arguments(self, local: Option<&ShellId>) -> Result<String> {
        let shell = local.ok_or("stale")?;
        let paths = match self {
            Self::Files(paths) => paths,
            Self::Image(image) => {
                let path = images::save(image).map_err(|_| "clipboard")?;
                vec![
                    path.into_os_string()
                        .into_string()
                        .map_err(|_| "clipboard")?,
                ]
            }
        };
        shell.pasted_paths(&paths).ok_or("clipboard")
    }
}
