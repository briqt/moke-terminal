// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::io::{Read, Write};

impl Work {
    /// Fill a private staging file. The caller checks the destination and
    /// publishes separately. Even the final sync covers at most SYNC_BYTES.
    pub(super) fn stage<W: Write>(
        &self,
        mut input: impl Read,
        from: u64,
        mut output: W,
        to: u64,
        sync: impl Fn(&mut W) -> Result<()>,
    ) -> Result<u64> {
        let mut buffer = vec![0u8; 256 * 1024];
        let (mut total, mut dirty) = (0u64, 0u64);
        loop {
            if from != to {
                self.on_volume(from)?;
            }
            self.check()?;
            let size = buffer.len().min((SYNC_BYTES - dirty) as usize);
            let n = input.read(&mut buffer[..size])?;
            self.progress()?;
            if from != to {
                self.on_volume(to)?;
            }
            if n == 0 {
                break;
            }
            let mut rest = &buffer[..n];
            while !rest.is_empty() {
                self.check()?;
                let n = output.write(rest)?;
                if n == 0 {
                    return Err(Error::Io);
                }
                total += n as u64;
                dirty += n as u64;
                rest = &rest[n..];
                self.copied(total)?;
            }
            if dirty == SYNC_BYTES {
                self.commit(|| sync(&mut output))?;
                dirty = 0;
            }
        }
        if dirty != 0 || total == 0 {
            self.commit(|| sync(&mut output))?;
        }
        Ok(total)
    }
}
