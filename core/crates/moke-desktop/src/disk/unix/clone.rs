// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl Staging<'_> {
    #[cfg(target_os = "linux")]
    pub(super) fn clone_from(&mut self, source: &File) -> Result<bool> {
        self.file = Some(at(
            self.parent,
            &self.name,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
        )?);
        let out = self.file.as_ref().unwrap();
        // SAFETY: both files are open, and only the new staging file is altered.
        if unsafe { libc::ioctl(out.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) } == 0 {
            return Ok(true);
        }
        out.set_len(0)?;
        Ok(false)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn clone_from(&mut self, source: &File) -> Result<bool> {
        use std::os::{macos::fs::MetadataExt, unix::fs::PermissionsExt};
        // sys/clonefile.h. Leave ownership and ACL inheritance to the
        // destination. Never request the source's ACL.
        const CLONE_NOOWNERCOPY: u32 = 2;
        // SAFETY: both descriptors are open. The destination is an
        // exclusive, generated leaf relative to the verified directory.
        if unsafe {
            libc::fclonefileat(
                source.as_raw_fd(),
                self.parent.as_raw_fd(),
                self.name.as_ptr(),
                CLONE_NOOWNERCOPY,
            )
        } != 0
        {
            return Ok(false);
        }
        let id = stat(self.parent, Some(&self.name))?.id;
        self.sealed = Some(id);
        let copy = at(self.parent, &self.name, libc::O_RDONLY)?;
        let info = stat(&copy, None)?;
        info.verify(id)?;
        if info.kind() != EntryKind::Regular || info.links != 1 {
            return Err(Error::Changed);
        }
        let flags = copy.metadata()?.st_flags();
        let keep = flags & !(libc::UF_IMMUTABLE | libc::UF_APPEND);
        if keep != flags {
            // SAFETY: clear copy-inherited flags only on our verified leaf.
            status(unsafe { libc::fchflags(copy.as_raw_fd(), keep) })?;
        }
        copy.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        let out = at(self.parent, &self.name, libc::O_WRONLY)?;
        stat(&out, None)?.verify(id)?;
        self.file = Some(out);
        Ok(true)
    }
}
