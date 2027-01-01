// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

use moke_app::files::Sample;
use moke_domain::files::{self, Preview};
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::{check_links, check_ranges};

pub(super) enum Range {
    Exact(u64, usize),
    Preview(bool),
}

pub(super) struct Snapshot {
    pub size: u64,
    pub version: platform::Version,
    pub changed: bool,
}

pub(super) fn preview(item: Item, request: Range, work: &Work) -> Result<()> {
    if !item.identifiable()
        || !(item.kind == EntryKind::Regular
            || item.kind == EntryKind::Symlink && matches!(request, Range::Preview(_)))
    {
        return Err(Error::Unsupported);
    }
    if item.offline {
        return Err(Error::Offline);
    }
    let name = item.name.to_string_lossy();
    if let Range::Exact(_, limit) = request
        && limit > moke_domain::plan_preview(&name, 0, true, None).hard_bytes as usize
    {
        return Err(Error::Invalid);
    }
    work.check()?;
    let mut file = platform::open_preview(&item, work)?;
    let before = platform::verify_preview(&item, &file, work)?;
    let size = before.size;
    let (offset, length) = match request {
        Range::Exact(offset, limit) => (
            offset,
            size.checked_sub(offset)
                .ok_or(Error::Invalid)?
                .min(limit as u64) as usize,
        ),
        Range::Preview(confirmed) => {
            match files::preview(EntryKind::Regular, false, &name, size, confirmed, &[]) {
                Preview::Info => return work.emit(Update::Sample(Sample::Binary)),
                Preview::ConfirmImage => {
                    return work.emit(Update::Sample(Sample::ConfirmImage(size)));
                }
                Preview::Tail(n) => (size - n as u64, n),
                Preview::Text if size == 0 => (0, 1_000_000),
                Preview::Text | Preview::Image => (0, size as usize),
            }
        }
    };
    let bytes = range(&mut file, offset, length, work)?;
    #[cfg(test)]
    tests::AFTER_READ.with_borrow_mut(|hook| {
        if let Some(change) = hook.take() {
            change();
        }
    });
    let after = platform::verify_preview(&item, &file, work)?;
    drop(file);
    let changed = before.changed
        || after.changed
        || before.version != after.version
        || bytes.len() != length.min(size as usize);
    work.emit(Update::Sample(Sample::Bytes {
        bytes: bytes.into(),
        offset,
        size,
        changed,
    }))
}

// A concurrent truncation can shorten the read. Verify identity again
// before handing any of the bytes to the caller.
fn range(file: &mut File, offset: u64, len: usize, work: &Work) -> Result<Vec<u8>> {
    work.check()?;
    if offset != 0 {
        file.seek(SeekFrom::Start(offset))?;
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| Error::Io)?;
    bytes.resize(len, 0);
    let mut used = 0;
    while used < len {
        work.check()?;
        let end = len.min(used + 256 * 1024);
        match file.read(&mut bytes[used..end]) {
            Ok(0) => break,
            Ok(n) => used += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
        work.progress()?;
    }
    bytes.truncate(used);
    Ok(bytes)
}
