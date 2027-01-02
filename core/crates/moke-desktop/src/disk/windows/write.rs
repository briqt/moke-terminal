// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::io::{Read, Write};

// Prevent a name swap while operating on the pinned item.
const PIN: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;

pub(super) fn create(dir: &Directory, name: &OsStr, folder: bool, work: &Work) -> Result<()> {
    let mut units = names::new_name(name)?;
    let root = parent(dir, work)?;
    work.publish(|| {
        handles::create(&root, &mut units, folder, FILE_READ_ATTRIBUTES, SHARE).map(drop)
    })
}

pub(super) fn rename(item: &Item, name: &OsStr, work: &Work) -> Result<()> {
    let target = names::new_name(name)?;
    let root = parent(&item.directory, work)?;
    let (file, _) = handles::selected(&root, item, DELETE, PIN, work)?;
    if item.name == name {
        return Ok(());
    }
    #[cfg(test)]
    tests::at("rename")?;
    // FAT can report success without changing the spelling. It has no
    // hard links. Require both names to resolve to the same pinned entry.
    if handles::fat(&file)
        && let Ok(alias) = child(&root, name, FILE_READ_ATTRIBUTES, SHARE)
        && identity(&alias, basic(&alias)?.CreationTime)? == item.id
    {
        drop(alias);
        let backup = backup_name(&item.name)?;
        let intermediate = leaf(&backup)?;
        let original = leaf(&item.name)?;
        return work.publish(|| {
            handles::rename(&file, &root, &intermediate, false)?;
            work.backup(Some(item.directory.path.join(&backup)));
            let result = handles::rename(&file, &root, &target, false);
            // Never overwrite another arrival during recovery. Both steps
            // and any rollback use the original protected file handle.
            if result.is_ok() || handles::rename(&file, &root, &original, false).is_ok() {
                work.backup(None);
            }
            result
        });
    }
    work.publish(|| handles::rename(&file, &root, &target, false))
}

const DIRECTORY_ACCESS: u32 = DELETE | FILE_LIST_DIRECTORY | FILE_TRAVERSE;

struct Folder {
    file: File,
    name: OsString,
    entries: std::vec::IntoIter<(OsString, Option<Identity>, u32)>,
    scan_needed: bool,
}

impl Folder {
    fn new(file: File, name: OsString) -> Self {
        Self {
            file,
            name,
            entries: Default::default(),
            scan_needed: true,
        }
    }

    // Only directory identities guard descent. Removing a hard link can
    // change the timestamps of every remaining link to that file.
    fn refill(&mut self, volume: u64, work: &Work) -> Result<()> {
        self.scan_needed = false;
        #[cfg(test)]
        if let Some(name) = tests::stale_name() {
            self.entries = vec![(name, None, 0)].into_iter();
            return work.progress();
        }
        let mut entries = Vec::new();
        entries::scan(&self.file, work, |name, info| {
            leaf(&name)?;
            let is_dir = kind(info.FileAttributes, info.ReparsePointTag) == EntryKind::Directory;
            if is_dir && listed_offline(info.FileAttributes) {
                return Err(Error::Offline);
            }
            let directory = if !is_dir {
                None
            } else if info.FileId.Identifier == [0; 16] {
                // The fallback directory information class has no file IDs.
                match child(&self.file, &name, FILE_READ_ATTRIBUTES, SHARE) {
                    Ok(file) => Some(handles::directory(&file)?),
                    Err(Error::Missing) => return Ok(()),
                    Err(e) => return Err(e),
                }
            } else {
                Some(handles::make_id(volume, info.FileId, info.CreationTime)?)
            };
            entries.push((name, directory, info.FileAttributes));
            Ok(())
        })?;
        self.entries = entries.into_iter();
        Ok(())
    }
}

fn erase(file: File, parent: &File, name: &OsStr, check_close: bool, work: &Work) -> Result<()> {
    crate::windows::storage::retry_if(
        || {
            work.check()?;
            handles::delete_tree_entry(&file)
        },
        |e| *e == Error::Changed,
    )?;
    handles::close(file)?;
    // 9P can acknowledge deletion of a mounted directory and still return
    // the same entry. Do not count that as progress and loop indefinitely.
    if check_close {
        match child(parent, name, FILE_READ_ATTRIBUTES, SHARE) {
            Err(Error::Missing) => (),
            Err(e) => return Err(e),
            Ok(_) => return Err(Error::Changed),
        }
    }
    work.removed()
}

pub(super) fn remove(item: &Item, work: &Work) -> Result<()> {
    let root = parent(&item.directory, work)?;
    let volume = item.directory.id.volume;
    if item.id.volume != volume {
        return Err(Error::Mount);
    }
    if item.kind != EntryKind::Directory {
        #[cfg(test)]
        tests::at("remove_selected")?;
        // Keep the selected name pinned while allowing its writer to continue.
        let (file, _) = handles::selected(&root, item, DELETE, PIN, work)?;
        return work.publish(|| {
            handles::delete(&file)?;
            handles::close(file)?;
            work.removed()
        });
    }
    let (file, info) = handles::selected(&root, item, DIRECTORY_ACCESS, PIN, work)?;
    let file = if info.FileAttributes & FILE_ATTRIBUTE_READONLY != 0 {
        drop(file);
        handles::selected(
            &root,
            item,
            DIRECTORY_ACCESS | FILE_WRITE_ATTRIBUTES,
            PIN,
            work,
        )?
        .0
    } else {
        file
    };
    let selected = handles::directory(&file)?;
    let check_close = metadata::wsl(&file, &item.directory.path);
    let mut stack = vec![Folder::new(file, item.name.clone())];
    while let Some(folder) = stack.last_mut() {
        work.check()?;
        // Restart only after an actual removal. A stale share can keep
        // returning absent names forever. Let the directory delete decide.
        if folder.entries.len() == 0 && folder.scan_needed {
            folder.refill(volume, work)?;
        }
        let Some((name, expected, flags)) = folder.entries.next() else {
            let done = stack.pop().unwrap();
            if let Some(parent) = stack.last_mut() {
                erase(done.file, &parent.file, &done.name, check_close, work)?;
                parent.scan_needed = true;
                continue;
            }
            #[cfg(test)]
            tests::at("remove_directory")?;
            // Descendant removals changed the directory timestamps.
            // Check its identity under the selected path, not its contents.
            let root = parent(&item.directory, work)?;
            let current = child(&root, &item.name, FILE_READ_ATTRIBUTES, SHARE).map_err(changed)?;
            if handles::directory(&current)? != selected {
                return Err(Error::Changed);
            }
            drop(current);
            return work.publish(|| erase(done.file, &root, &item.name, check_close, work));
        };
        #[cfg(test)]
        tests::at("descend")?;
        let mut access = if expected.is_some() {
            DIRECTORY_ACCESS
        } else {
            DELETE
        };
        if flags & FILE_ATTRIBUTE_READONLY != 0 {
            access |= FILE_WRITE_ATTRIBUTES;
        }
        let file = match child(&folder.file, &name, access, PIN) {
            Ok(file) => file,
            Err(Error::Missing) => continue,
            Err(e) => return Err(e),
        };
        let info = basic(&file)?;
        let id = identity(&file, info.CreationTime)?;
        if id.volume != volume {
            return Err(Error::Mount);
        }
        let is_directory = handles::file_kind(&file, info.FileAttributes)? == EntryKind::Directory;
        if is_directory.then_some(id) != expected {
            return Err(Error::Changed);
        }
        if is_directory {
            if offline(info.FileAttributes) {
                return Err(Error::Offline);
            }
            stack.push(Folder::new(file, name));
        } else {
            erase(file, &folder.file, &name, check_close, work)?;
            folder.scan_needed = true;
        }
    }
    Ok(())
}

// A normal sibling inherits the directory permissions. An in-place
// overwrite needs a private local recovery file even after a disconnect.
struct Staging<'a> {
    work: &'a Work,
    root: &'a File,
    name: OsString,
    file: Option<File>,
    sealed: Option<Snapshot>,
    volume: u64,
    keep: bool,
}
impl<'a> Staging<'a> {
    fn create(
        root: &'a File,
        volume: u64,
        work: &'a Work,
        recovery: Option<&Path>,
    ) -> Result<Self> {
        let name = temporary_name()?;
        let file = if let Some(dir) = recovery {
            crate::windows::storage::recovery_file(&dir.join(&name))?
        } else {
            handles::create(
                root,
                &mut names::new_name(&name)?,
                false,
                FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES | DELETE,
                0,
            )?
        };
        Ok(Self {
            work,
            root,
            name,
            file: Some(file),
            sealed: None,
            volume,
            keep: false,
        })
    }
}

fn temporary_name() -> Result<OsString> {
    Ok(format!(".moke-copy-{}", crate::new_id().map_err(|_| Error::Io)?).into())
}

pub(super) fn backup_name(name: &OsStr) -> Result<OsString> {
    let suffix = format!(".moke-backup-{}", crate::new_id().map_err(|_| Error::Io)?);
    let mut prefix: Vec<u16> = name.encode_wide().take(255 - suffix.len()).collect();
    if prefix.last().is_some_and(|c| (0xd800..=0xdbff).contains(c)) {
        prefix.pop();
    }
    prefix.extend(suffix.encode_utf16());
    Ok(OsString::from_wide(&prefix))
}

// A rename can update ChangeTime. Check everything else again before
// publishing a closed file or acting on a backup under its new name.
#[derive(PartialEq, Eq)]
struct Snapshot {
    id: Identity,
    size: u64,
    modified: i64,
}

impl Snapshot {
    fn read(file: &File) -> Result<Self> {
        let info = basic(file)?;
        if handles::file_kind(file, info.FileAttributes)? != EntryKind::Regular {
            return Err(Error::Changed);
        }
        Ok(Self {
            id: identity(file, info.CreationTime)?,
            size: file.metadata()?.len(),
            modified: info.LastWriteTime,
        })
    }

    fn reopen(&self, root: &File, name: &OsStr) -> Result<File> {
        let file = child(root, name, DELETE, FILE_SHARE_READ)?;
        if Self::read(&file)? != *self {
            return Err(Error::Changed);
        }
        Ok(file)
    }
}

impl Staging<'_> {
    // ReplaceFile can merge the old creation time into staging even when
    // it fails. Only staging may ignore this field, never the original.
    fn reopen(&self, access: u32) -> Result<File> {
        let file =
            child(self.root, &self.name, DELETE | access, FILE_SHARE_READ).map_err(changed)?;
        let expected = self.sealed.as_ref().ok_or(Error::Changed)?;
        let now = Snapshot::read(&file)?;
        if now.id.volume != expected.id.volume
            || now.id.file != expected.id.file
            || now.size != expected.size
            || now.modified != expected.modified
        {
            return Err(Error::Changed);
        }
        Ok(file)
    }
}

impl Drop for Staging<'_> {
    fn drop(&mut self) {
        if self.keep || self.work.cleanup(self.volume).is_err() {
            return;
        }
        if let Some(file) = &self.file {
            let _ = handles::delete(file);
        } else if let Ok(file) = self.reopen(0) {
            let _ = handles::delete(&file);
        }
    }
}

fn replace(stage: &mut Staging<'_>, original: &Item, work: &Work) -> Result<()> {
    let root = parent(&original.directory, work)?;
    let staged = stage.reopen(0)?;
    let old = handles::checked_version(&root, original, DELETE, FILE_SHARE_READ, work)?;
    replace_files(
        &root,
        &original.directory.path,
        &original.name,
        &stage.name,
        old,
        staged,
        Destination::Copy(work),
    )?;
    stage.keep = true;
    Ok(())
}

pub(super) enum Destination<'a> {
    Copy(&'a Work),
    Download(&'a mut Option<PathBuf>),
}

/// The callers verify both entries and pin their directory. The backup
/// must survive a failed restore even for a completed download.
pub(super) fn replace_files(
    root: &File,
    directory: &Path,
    name: &OsStr,
    stage_name: &OsStr,
    old: File,
    staged: File,
    mut destination: Destination<'_>,
) -> Result<()> {
    let work = match &destination {
        Destination::Copy(work) => Some(*work),
        Destination::Download(_) => None,
    };
    let mut base = match handles::location(root) {
        Ok(path) => path,
        Err(_) => {
            let mut path = names::path(directory)?;
            path.pop();
            path
        }
    };
    if !base.ends_with(&[92]) {
        base.push(92);
    }
    let path = |name: &OsStr| -> Result<Vec<u16>> {
        let mut full = base.clone();
        full.extend(leaf(name)?);
        full.push(0);
        Ok(full)
    };
    let backup = backup_name(name)?;
    let from = path(stage_name)?;
    let to = path(name)?;
    let saved = path(&backup)?;
    let previous = Snapshot::read(&old)?;
    if let Destination::Download(left) = &mut destination {
        **left = Some(directory.join(&backup));
    }
    let publish = || {
        // ReplaceFile needs to reopen the completed writer exclusively.
        // Keep both names pinned until the last moment. Windows provides
        // no conditional replace by file ID, so verify the backup before
        // removing it even when publication reports success.
        if let Some(work) = work {
            work.backup(Some(directory.join(&backup)));
        }
        drop(staged);
        drop(old);
        if let Some(work) = work {
            work.check()?;
        }
        // SAFETY: all three names are terminated siblings of the pinned
        // directory. Without a backup a failed replacement can lose the
        // original (ERROR_UNABLE_TO_MOVE_REPLACEMENT).
        if unsafe {
            ReplaceFileW(
                to.as_ptr(),
                from.as_ptr(),
                saved.as_ptr(),
                0,
                null(),
                null(),
            )
        } == 0
        {
            return Err(last());
        }
        Ok(())
    };
    let result = match work {
        Some(w) => w.publish(publish),
        None => publish(),
    };
    // Never overwrite a later arrival or remove an unverified backup.
    // Keep its path available to the caller if cleanup or recovery fails.
    let recovered = match previous.reopen(root, &backup) {
        Ok(file) if result.is_ok() => {
            #[cfg(test)]
            if tests::at("backup_cleanup").is_err() {
                return result;
            }
            retry(|| handles::delete(&file))
        }
        Ok(file) => handles::rename(&file, root, &leaf(name)?, false),
        Err(Error::Missing) => Ok(()),
        Err(e) => Err(e),
    };
    if recovered.is_ok() {
        match destination {
            Destination::Copy(work) => work.backup(None),
            Destination::Download(left) => *left = None,
        }
    }
    result
}

// When replacing the directory entry would lose its permissions, update
// the verified file itself. Never reopen the destination by path after this.
fn overwrite(
    stage: &mut Staging<'_>,
    dir: &Path,
    original: &Item,
    zone: bool,
    work: &Work,
) -> Result<()> {
    work.on_volume(stage.volume)?;
    let mut source = stage.reopen(FILE_READ_DATA)?;
    let sealed = stage.sealed.as_ref().unwrap();
    let stream = if zone {
        Some(handles::zone(&source, false)?)
    } else {
        None
    };
    let path = dir.join(&stage.name);
    work.on_volume(original.directory.id.volume)?;
    let root = parent(&original.directory, work)?;
    let target = handles::checked_version(
        &root,
        original,
        FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES,
        FILE_SHARE_READ,
        work,
    )?;
    let info = basic(&target)?;
    if info.FileAttributes & FILE_ATTRIBUTE_READONLY != 0 {
        return Err(Error::Denied);
    }
    if offline(info.FileAttributes) {
        return Err(Error::Offline);
    }
    work.publish(|| {
        // A lost reply or a failed close can leave a partial destination.
        // Keep the complete private copy even if cancellation arrives now.
        work.backup(Some(path));
        stage.keep = true;
        let transfer = || -> Result<()> {
            if let Some(mut input) = stream {
                let out = handles::zone(&target, true)?;
                let length = input.metadata()?.len();
                write_contents(&mut input, &out, length, Some(work), || Ok(()))?;
                handles::close(out)?;
            }
            write_contents(&mut source, &target, sealed.size, Some(work), || Ok(()))?;
            // Keep access controls, ownership, flags and all other streams.
            let _ = handles::set_modified(&target, sealed.modified);
            handles::close(target)?;
            Ok(())
        };
        transfer().map_err(|_| Error::Io)?;
        if handles::delete(&source)
            .and_then(|_| handles::close(source))
            .is_ok()
        {
            work.backup(None);
        }
        Ok(())
    })
}

pub(super) fn write_contents(
    input: &mut File,
    mut output: &File,
    size: u64,
    work: Option<&Work>,
    mut check: impl FnMut() -> Result<()>,
) -> Result<()> {
    let mut buffer = vec![0; 256 * 1024];
    let mut written = 0;
    while written < size {
        let limit = (size - written).min(buffer.len() as u64) as usize;
        input.read_exact(&mut buffer[..limit])?;
        check()?;
        output.write_all(&buffer[..limit])?;
        written += limit as u64;
        #[cfg(test)]
        tests::at("mid_write")?;
        if written.is_multiple_of(SYNC_BYTES) {
            metadata::sync(output)?;
            if let Some(work) = work {
                work.published_span()?;
            }
        }
    }
    check()?;
    output.set_len(written)?;
    metadata::sync(output)?;
    if written != size || output.metadata()?.len() != size {
        return Err(Error::Changed);
    }
    Ok(())
}

pub(super) fn copy(
    path: &Path,
    dir: &Directory,
    name: &OsStr,
    original: Option<&Item>,
    work: &Work,
) -> Result<()> {
    let target = names::new_name(name)?;
    check_replacement(dir, name, original)?;
    work.source(path)?;
    let mut input = open(path, FILE_READ_DATA, SHARE, FILE_FLAG_OPEN_REPARSE_POINT)?;
    work.check()?;
    let info = basic(&input)?;
    if offline(info.FileAttributes) {
        return Err(Error::Offline);
    }
    if handles::file_kind(&input, info.FileAttributes)? != EntryKind::Regular {
        return Err(Error::Unsupported);
    }
    let id = identity(&input, info.CreationTime)?;
    if original.is_some_and(|old| old.id.volume == id.volume && old.id.file == id.file) {
        return Err(Error::Invalid);
    }
    work.on_volume(id.volume)?;
    let before = Version::read(&input, info)?;
    let len = before.size;
    work.on_volume(dir.id.volume)?;
    let root = parent(dir, work)?;
    if let Some(old) = original {
        let file = handles::checked_version(&root, old, FILE_READ_ATTRIBUTES, SHARE, work)?;
        let flags = basic(&file)?.FileAttributes;
        if flags & FILE_ATTRIBUTE_READONLY != 0 {
            return Err(Error::Denied);
        }
        if offline(flags) {
            return Err(Error::Offline);
        }
    } else {
        match child(&root, name, FILE_READ_ATTRIBUTES, SHARE) {
            Ok(_) => return Err(Error::Exists),
            Err(Error::Missing) => (),
            Err(e) => return Err(e),
        }
    }
    work.check()?;
    let wsl = metadata::wsl(&root, &dir.path);
    let fat = original.is_some() && metadata::plain_fat(&root);
    let mut in_place = false;
    if let Some(old) = original
        && !fat
    {
        in_place = wsl
            || ((names::unc(&dir.path) || metadata::remote(&root))
                && matches!(
                    child(&root, &old.name, WRITE_DAC, SHARE),
                    Err(Error::Denied)
                ));
        #[cfg(test)]
        if tests::at("in_place").is_err() {
            in_place = true;
        }
    }
    // A sibling could inherit broader permissions than the original.
    // Recovery must also remain accessible after a network disconnect.
    let carry_zone = !wsl && (!in_place || metadata::streams(&root)?);
    let local = if in_place {
        let path = std::env::temp_dir();
        work.source(&path)?;
        let local = open(&path, FILE_LIST_DIRECTORY | FILE_TRAVERSE, PIN, 0)?;
        if metadata::remote(&local) || metadata::wsl(&local, &path) {
            return Err(Error::Unsupported);
        }
        Some((path, local))
    } else {
        None
    };
    let (folder, volume, recovery) = if let Some((path, local)) = &local {
        (
            local,
            handles::directory(local)?.volume,
            Some(path.as_path()),
        )
    } else {
        (&root, dir.id.volume, None)
    };
    work.on_volume(volume)?;
    let mut staging = Staging::create(folder, volume, work, recovery)?;
    let output = staging.file.as_mut().unwrap();
    #[cfg(test)]
    tests::at("before_read")?;
    let written = if id.volume == volume && metadata::clone_data(&mut input, output, len, work)? {
        len
    } else {
        work.stage(&input, id.volume, &*output, volume, |file| {
            metadata::sync(file)
        })?
    };
    if written != len {
        return Err(Error::Changed);
    }
    work.on_volume(id.volume)?;
    let source_wsl = metadata::wsl(&input, path);
    work.on_volume(volume)?;
    let zone =
        !source_wsl && carry_zone && metadata::copy_zone(&input, id.volume, output, volume, work)?;
    let old = original
        .filter(|_| !in_place)
        .map(|item| handles::checked_version(&root, item, DELETE, PIN, work))
        .transpose()?;
    metadata::stamp(output, info, old.as_ref())?;
    drop(old);
    let sealed = Snapshot::read(output)?;
    if sealed.size != written || sealed.id.volume != volume {
        return Err(Error::Changed);
    }
    staging.sealed = Some(sealed);
    work.commit(|| {
        handles::close(staging.file.take().unwrap())?;
        #[cfg(test)]
        tests::at("close")?;
        Ok(())
    })?;
    work.on_volume(id.volume)?;
    let after = basic(&input)?;
    if Version::read(&input, after)? != before
        || after.ChangeTime != info.ChangeTime
        || identity(&input, after.CreationTime)? != id
    {
        return Err(Error::Changed);
    }
    work.on_volume(dir.id.volume)?;
    #[cfg(test)]
    tests::at("replace")?;
    if let Some(item) = original {
        if let Some(path) = recovery {
            return overwrite(&mut staging, path, item, zone, work);
        }
        if !fat {
            return retry(|| replace(&mut staging, item, work));
        }
    }
    let destination = parent(dir, work)?;
    let ready = staging.reopen(0)?;
    // On FAT a longer backup name can change the file ID. There are no
    // persistent ACLs or named streams to merge, so publish by handle
    // without creating a backup whose identity could not be checked.
    let old = original
        .map(|item| handles::checked_version(&destination, item, DELETE, FILE_SHARE_READ, work))
        .transpose()?;
    work.publish(|| {
        drop(old);
        work.check()?;
        handles::rename(&ready, &destination, &target, original.is_some())?;
        staging.keep = true;
        Ok(())
    })
}
