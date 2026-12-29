// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::session::Result;
use moke_desktop::{local_shell::PasteShell, windows::storage::images};

pub enum Attachment {
    Files(Vec<String>),
    Image(images::Image),
}

impl Attachment {
    /// Called after releasing the clipboard. Image I/O stays on its worker.
    pub fn arguments(self, local: Option<&PasteShell>) -> Result<String> {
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
        shell.pasted_paths(&paths).map_err(|e| match e {
            moke_desktop::local_shell::PathError::UnknownShell => "path_quoting",
            moke_desktop::local_shell::PathError::Invalid => "clipboard",
        })
    }
}
