// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::System;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Parent {
    Root,
    Drives,
    Directory(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Parts {
    pub root: String,
    pub names: Vec<String>,
}

impl Parts {
    pub fn parent(&self) -> Parent {
        let Some((_, above)) = self.names.split_last() else {
            return if self.root.ends_with(":\\") {
                Parent::Drives
            } else {
                Parent::Root
            };
        };
        let sep = if self.root == "/" { "/" } else { "\\" };
        Parent::Directory(format!("{}{}", self.root, above.join(sep)))
    }
}

/// Breadcrumbs for absolute paths as shown. Never reinterpret a drive-relative
/// path, a device namespace or a lone server as a directory.
pub fn split_path(system: System, path: &str) -> Option<Parts> {
    if path.contains('\0') {
        return None;
    }
    if system != System::Windows {
        if !path.starts_with('/') {
            return None;
        }
        let path = crate::normalize_remote_path(path);
        return Some(Parts {
            root: "/".into(),
            names: path
                .split('/')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        });
    }
    let path = path.replace('/', "\\");
    let (root, rest) = if let Some(share) = path.strip_prefix("\\\\") {
        let mut parts = share.splitn(3, '\\');
        let server = parts.next()?;
        let volume = parts.next()?;
        if [server, volume]
            .iter()
            .any(|v| matches!(*v, "" | "." | ".." | "?") || v.contains(':'))
        {
            return None;
        }
        (
            format!("\\\\{server}\\{volume}\\"),
            parts.next().unwrap_or(""),
        )
    } else {
        let prefix = path.get(..3)?;
        if !prefix.as_bytes()[0].is_ascii_alphabetic() || !prefix.ends_with(":\\") {
            return None;
        }
        (prefix.to_owned(), &path[3..])
    };
    let mut names = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => (),
            ".." => {
                names.pop();
            }
            _ => names.push(part.to_owned()),
        }
    }
    Some(Parts { root, names })
}
