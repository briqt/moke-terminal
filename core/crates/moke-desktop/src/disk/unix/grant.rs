// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Transfer grants live inside the encrypted queue. A resumed write must
//! reopen the same regular file under the same directory, never a symlink.
use super::*;
use moke_domain::files::candidate;
use serde::{Deserialize, Serialize};

// Mount and device numbers can change when the same disk is mounted
// again. The kernel also checks the recorded length and modification time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Persistent {
    inode: u64,
    birth: u64,
}
impl From<Identity> for Persistent {
    fn from(id: Identity) -> Self {
        // On Linux the high half of file contains the device number.
        Self {
            inode: id.file as u64,
            birth: id.generation,
        }
    }
}
impl Persistent {
    fn verify(self, stat: &Stat) -> Result<()> {
        if self == Self::from(stat.id) {
            Ok(())
        } else {
            Err(Error::Changed)
        }
    }
}

fn measured(info: &Stat) -> Result<(u64, i64)> {
    let modified = info
        .modified
        .checked_mul(1_000_000_000)
        .and_then(|s| s.checked_add(info.mtime_nsec));
    Ok((info.size, modified.ok_or(Error::Invalid)?))
}

fn numbered(original: &[u8], index: u32) -> Vec<u8> {
    if index == 0 {
        return original.to_vec();
    }
    if let Ok(name) = std::str::from_utf8(original) {
        return candidate(name, index).into_bytes();
    }
    let suffix = format!("-{index}");
    let mut next = original[..original.len().min(255 - suffix.len())].to_vec();
    next.extend(suffix.as_bytes());
    next
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Use {
    Upload,
    Save,
    Download,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Grant {
    usage: Use,
    parent: Vec<u8>,
    folder: Persistent,
    name: Vec<u8>,
    selected: Option<(Persistent, Version)>,
    // A confirmed replacement is downloaded to a new sibling first.
    replace: Option<(Vec<u8>, Persistent, Version)>,
}
const PREFIX: &str = "unix-file:";
impl Grant {
    pub(in crate::disk) fn free_bytes(&self) -> Result<u64> {
        let dir = self.checked()?;
        let mut info = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: the verified parent and the result buffer span this call.
        if unsafe { libc::fstatvfs(dir.as_raw_fd(), info.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: fstatvfs succeeded.
        let info = unsafe { info.assume_init() };
        let bytes = u128::from(info.f_bavail) * u128::from(info.f_frsize);
        Ok(bytes.try_into().unwrap_or(u64::MAX))
    }

    fn parent(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.parent))
    }
    fn checked(&self) -> Result<File> {
        let dir = folder(self.parent()).map_err(changed)?;
        self.folder.verify(&stat(&dir, None)?)?;
        Ok(dir)
    }
    pub(crate) fn stage_path(&self) -> PathBuf {
        self.parent().join(OsStr::from_bytes(&self.name))
    }
    fn leaf(&self) -> Result<CString> {
        Ok(leaf(OsStr::from_bytes(&self.name))?)
    }
    pub(crate) fn path(&self) -> PathBuf {
        let name = self.replace.as_ref().map_or(&self.name, |r| &r.0);
        self.parent().join(OsStr::from_bytes(name))
    }
    pub(crate) fn encode(&self) -> Result<String> {
        serde_json::to_string(self)
            .map(|v| format!("{PREFIX}{v}"))
            .map_err(|_| Error::Invalid)
    }
    pub(crate) fn decode(uri: &str) -> Result<Self> {
        let data = uri.strip_prefix(PREFIX).ok_or(Error::Invalid)?;
        let grant: Self = serde_json::from_str(data).map_err(|_| Error::Invalid)?;
        grant.leaf()?;
        Ok(grant)
    }
    pub(crate) fn capture(path: &Path, save: bool) -> Result<Self> {
        let parent = path.parent().ok_or(Error::Invalid)?;
        let name = path.file_name().ok_or(Error::Invalid)?;
        let dir = folder(parent)?;
        let folder = stat(&dir, None)?.id.into();
        let selected = match stat(&dir, Some(&leaf(name)?)) {
            Err(Error::Missing) if save => None,
            Err(e) => return Err(e),
            Ok(info) if info.offline => return Err(Error::Offline),
            Ok(info) if info.kind() == EntryKind::Regular => Some((info.id.into(), info.version())),
            _ => return Err(Error::Unsupported),
        };
        Ok(Self {
            usage: if save { Use::Save } else { Use::Upload },
            parent: parent.as_os_str().as_bytes().to_vec(),
            folder,
            name: name.as_bytes().to_vec(),
            selected,
            replace: None,
        })
    }
    fn check(&self, dir: &File) -> Result<Stat> {
        let (id, version) = self.selected.ok_or(Error::Changed)?;
        let current = stat(dir, Some(&self.leaf()?)).map_err(changed)?;
        id.verify(&current)?;
        if current.kind() != EntryKind::Regular
            || self.usage != Use::Download && current.version() != version
        {
            return Err(Error::Changed);
        }
        if current.offline {
            return Err(Error::Offline);
        }
        Ok(current)
    }
    pub(crate) fn open(&self, upload: bool, write: bool) -> Result<File> {
        if (upload && (write || self.usage != Use::Upload))
            || (!upload && self.usage != Use::Download)
        {
            return Err(Error::Denied);
        }
        let parent = self.checked()?;
        let before = self.check(&parent)?;
        let file = at(
            &parent,
            &self.leaf()?,
            if write { libc::O_RDWR } else { libc::O_RDONLY },
        )?;
        let info = stat(&file, None)?;
        info.verify(before.id)?;
        if info.kind() != EntryKind::Regular
            || info.offline
            || !write && info.version() != before.version()
        {
            return Err(Error::Changed);
        }
        Ok(file)
    }
    pub(crate) fn inspect(&self) -> Result<(u64, i64)> {
        measured(&self.check(&self.checked()?)?)
    }
    /// The file this download created, if that is what has its name now.
    fn partial(&self) -> Result<(File, Stat)> {
        let (id, _) = self.selected.ok_or(Error::Invalid)?;
        if self.usage != Use::Download || self.staged() {
            return Err(Error::Invalid);
        }
        let dir = self.checked()?;
        let info = stat(&dir, Some(&self.leaf()?))?;
        id.verify(&info)?;
        if info.kind() != EntryKind::Regular || info.links != 1 {
            return Err(Error::Changed);
        }
        Ok((dir, info))
    }
    /// Its length and time of change now, in nanoseconds.
    pub(crate) fn measure(&self) -> Result<(u64, i64)> {
        measured(&self.partial()?.1)
    }
    /// Delete that file if it still has this length and time. Otherwise it
    /// stays, and they are returned as they are now.
    pub(crate) fn discard(&self, left: (u64, i64)) -> Result<Option<(u64, i64)>> {
        let (dir, info) = self.partial()?;
        let name = self.leaf()?;
        // While it is open, no other file can get its number.
        let file = at(&dir, &name, libc::O_RDONLY)?;
        let opened = stat(&file, None)?;
        opened.verify(info.id)?;
        let now = measured(&opened)?;
        if now != left {
            return Ok(Some(now));
        }
        verify(&dir, &name, info.id)?;
        // SAFETY: one terminated name under its verified parent.
        mutate::status(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) })?;
        Ok(None)
    }
    #[cfg(test)]
    pub(crate) fn download(
        default: &Path,
        name: &str,
        choice: Option<&str>,
    ) -> Result<(Self, File)> {
        Self::download_with_mode(default, name, choice, None)
    }
    pub(crate) fn download_with_mode(
        default: &Path,
        name: &str,
        choice: Option<&str>,
        mode: Option<u32>,
    ) -> Result<(Self, File)> {
        let mut grant = if let Some(choice) = choice {
            let mut save = Self::decode(choice)?;
            if save.usage != Use::Save || save.replace.is_some() {
                return Err(Error::Invalid);
            }
            if let Some((id, version)) = save.selected {
                let temp = format!(".moke-copy-{}", crate::new_id().map_err(|_| Error::Io)?);
                save.replace = Some((
                    std::mem::replace(&mut save.name, temp.into_bytes()),
                    id,
                    version,
                ));
            }
            save
        } else {
            if !moke_domain::files::valid_unix_name(name.as_bytes()) {
                return Err(Error::Invalid);
            }
            let dir = folder(default)?;
            Self {
                usage: Use::Download,
                parent: default.as_os_str().as_bytes().to_vec(),
                folder: stat(&dir, None)?.id.into(),
                name: name.as_bytes().to_vec(),
                selected: None,
                replace: None,
            }
        };
        let parent = grant.checked()?;
        let original = grant.name.clone();
        for index in 0..=u32::MAX {
            if index != 0 {
                // A restart must retain the earlier file, including when
                // the user chose a different name in the save dialog.
                grant.name = numbered(&original, index);
            }
            let entry = grant.leaf()?;
            let created = if grant.staged() {
                at(&parent, &entry, libc::O_CREAT | libc::O_EXCL | libc::O_RDWR)
                    .map_err(Error::from)
            } else {
                mutate::create_file(&parent, &entry, libc::O_RDWR, mode.unwrap_or(0o666))
            };
            match created {
                Err(Error::Exists) if !grant.staged() => continue,
                Err(error) => return Err(error),
                Ok(file) => {
                    let info = stat(&file, None)?;
                    grant.selected = Some((info.id.into(), info.version()));
                    grant.usage = Use::Download;
                    return Ok((grant, file));
                }
            }
        }
        Err(Error::Exists)
    }
    pub(crate) fn staged(&self) -> bool {
        self.replace.is_some()
    }
    pub(crate) fn replaces(&self) -> bool {
        self.staged() || (self.usage == Use::Save && self.selected.is_some())
    }
    /// Only a complete download may replace the confirmed destination.
    /// Any failure to replace it falls back to publishing under a free name.
    pub(crate) fn publish(&self, expected: u64) -> Result<PathBuf> {
        self.publish_with(expected, rename::exclusive)
    }

    pub(super) fn publish_with(
        &self,
        expected: u64,
        exclusive: impl Fn(&File, &CStr, &CStr) -> Result<()>,
    ) -> Result<PathBuf> {
        let (name, id, version) = self.replace.as_ref().ok_or(Error::Invalid)?;
        let dir = self.checked()?;
        let ready = self.check(&dir)?;
        let entry = self.leaf()?;
        let original = leaf(OsStr::from_bytes(name))?;
        let check = || -> Result<()> {
            self.checked()?;
            let current = verify(&dir, &entry, ready.id)?;
            if current.size != expected || current.links != 1 {
                return Err(Error::Changed);
            }
            Ok(())
        };
        check()?;
        let staged = self.open(false, true)?;
        let check_target = |old: Stat| -> Result<()> {
            id.verify(&old)?;
            if old.version() != *version || old.kind() != EntryKind::Regular || old.offline {
                return Err(Error::Changed);
            }
            Ok(())
        };
        let replace = || -> Result<()> {
            check_target(stat(&dir, Some(&original))?)?;
            let old = at(&dir, &original, libc::O_RDONLY)?;
            check_target(stat(&old, None)?)?;
            attributes::apply(&staged, &ready, &staged, Some(&old))?;
            mutate::sync_file(&staged)?;
            check()?;
            check_target(stat(&dir, Some(&original))?)?;
            rename::replace(&dir, &entry, &original)
        };
        if replace().is_ok() {
            return Ok(self.path());
        }
        mutate::sync_file(&staged)?;
        for index in 0..=u32::MAX {
            let next = numbered(name, index);
            let to = leaf(OsStr::from_bytes(&next))?;
            check()?;
            // A locked existing target may report permission denied even
            // for an exclusive rename. Never retry it as a replacement.
            if stat(&dir, Some(&to)).is_ok() {
                continue;
            }
            let result = match exclusive(&dir, &entry, &to) {
                Err(Error::Unsupported) => rename::reserved(&dir, &entry, &to, check),
                other => other,
            };
            match result {
                Ok(()) => return Ok(self.parent().join(OsStr::from_bytes(&next))),
                Err(Error::Exists) => continue,
                Err(_) if index == 0 => continue,
                Err(error) => return Err(error),
            }
        }
        Err(Error::Exists)
    }
    pub(crate) fn remove_stage(&self) -> Result<()> {
        if !self.staged() || self.usage != Use::Download || !self.name.starts_with(b".moke-copy-") {
            return Err(Error::Invalid);
        }
        let dir = self.checked()?;
        let name = self.leaf()?;
        let current = match stat(&dir, Some(&name)) {
            Err(Error::Missing) => return Ok(()),
            other => other?,
        };
        let (id, _) = self.selected.ok_or(Error::Invalid)?;
        id.verify(&current)?;
        if current.kind() != EntryKind::Regular || current.links != 1 {
            return Err(Error::Changed);
        }
        // SAFETY: one generated name under its verified parent.
        mutate::status(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) })
    }
    /// Reclaim only an unclaimed, still empty creation, never a user's
    /// chosen original or a partial download.
    pub(crate) fn abandon(&self) -> Result<()> {
        if self.usage != Use::Download {
            return Err(Error::Invalid);
        }
        let dir = self.checked()?;
        let info = self.check(&dir)?;
        if info.size != 0 || self.selected != Some((info.id.into(), info.version())) {
            return Err(Error::Changed);
        }
        let name = self.leaf()?;
        // SAFETY: checked parent and original single native component.
        mutate::status(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) })
    }
}

/// The picker explicitly authorized fetching this one file. Reject devices
/// before opening and never wait for a pipe substituted in the meantime.
pub(crate) fn open_backup(path: &Path) -> Result<File> {
    let parent = folder(path.parent().ok_or(Error::Invalid)?)?;
    let name = leaf(path.file_name().ok_or(Error::Invalid)?)?;
    if stat(&parent, Some(&name))?.kind() != EntryKind::Regular {
        return Err(Error::Unsupported);
    }
    let file = at(&parent, &name, libc::O_RDONLY)?;
    if !file.metadata()?.is_file() {
        return Err(Error::Changed);
    }
    Ok(file)
}

/// A portable ciphertext inherits the same creation mask as a new document.
pub(crate) fn save_backup(path: &Path, data: &[u8], overwrite: bool) -> Result<()> {
    use std::io::Write;
    let grant = Grant::capture(path, true)?;
    if grant.selected.is_some() && !overwrite {
        return Err(Error::Exists);
    }
    let dir = grant.checked()?;
    let destination = grant.leaf()?;
    let tmp = CString::new(format!(".moke-{}", crate::new_id().map_err(|_| Error::Io)?)).unwrap();
    let mut file = mutate::new_file(&dir, &tmp, libc::O_WRONLY)?;
    let id = stat(&file, None)?.id;
    let check = || {
        grant.checked()?;
        let entry = verify(&dir, &tmp, id)?;
        if entry.links != 1 || entry.size != data.len() as u64 {
            return Err(Error::Changed);
        }
        Ok(())
    };
    let result = (|| {
        file.write_all(data)?;
        mutate::sync_file(&file)?;
        check()?;
        if grant.selected.is_some() {
            grant.check(&dir)?;
            rename::replace(&dir, &tmp, &destination)
        } else {
            match rename::exclusive(&dir, &tmp, &destination) {
                Err(Error::Unsupported) => rename::reserved(&dir, &tmp, &destination, check),
                other => other,
            }
        }
    })();
    if result.is_err() && verify(&dir, &tmp, id).is_ok() {
        // SAFETY: a verified temporary leaf in the retained directory.
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), tmp.as_ptr(), 0);
        }
    }
    result
}

use crate::disk::folders::{Child, Entry};

/// A directory approved by the user or found by descending from one.
/// Mount numbers are checked within a run but may change across remounts.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Folder {
    path: Vec<u8>,
    id: Persistent,
    #[serde(skip)]
    volume: Option<u64>,
}
/// Keep the selection evidence without copying the parent path per file.
#[derive(Clone, Copy)]
pub(crate) struct Source((Persistent, Version));

impl Folder {
    pub(crate) fn path(&self) -> PathBuf {
        OsString::from_vec(self.path.clone()).into()
    }
    pub(crate) fn capture(path: &Path) -> Result<Self> {
        if !path.is_absolute() {
            return Err(Error::Invalid);
        }
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let info = stat(&dir, None)?;
        Ok(Self {
            path: path.as_os_str().as_bytes().to_vec(),
            id: info.id.into(),
            volume: Some(info.id.volume),
        })
    }
    fn checked(&self) -> Result<(File, u64)> {
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path())
            .map_err(Error::from)
            .map_err(changed)?;
        let info = stat(&dir, None)?;
        self.id.verify(&info)?;
        if self.volume.is_some_and(|v| v != info.id.volume) {
            return Err(Error::Mount);
        }
        Ok((dir, info.id.volume))
    }
    pub(crate) fn upload(&self, name: &OsStr, source: Source) -> Result<String> {
        Grant {
            usage: Use::Upload,
            parent: self.path.clone(),
            folder: self.id,
            name: name.as_bytes().to_vec(),
            selected: Some(source.0),
            replace: None,
        }
        .encode()
    }
    fn inspect(&self, dir: &File, volume: u64, name: &OsStr) -> Result<Entry> {
        let info = stat(dir, Some(&leaf(name)?))?;
        if info.id.volume != volume {
            return Err(Error::Mount);
        }
        if info.offline {
            return Err(Error::Offline);
        }
        match info.kind() {
            EntryKind::Directory => Ok(Entry::Folder(Self {
                path: self.path().join(name).as_os_str().as_bytes().to_vec(),
                id: info.id.into(),
                volume: Some(volume),
            })),
            EntryKind::Regular => Ok(Entry::File {
                number: info.id.file,
                source: Source((info.id.into(), info.version())),
                size: info.size,
            }),
            _ => Err(Error::Unsupported),
        }
    }
    pub(in crate::disk) fn number(&self) -> u128 {
        u128::from(self.id.inode)
    }
    pub(in crate::disk) fn check_root(&self) -> Result<()> {
        self.checked().map(|_| ())
    }
    pub(in crate::disk) fn list(&self, work: &Work) -> Result<Vec<Child>> {
        let (root, volume) = self.checked()?;
        work.on_volume(volume)?;
        let mut children = Vec::new();
        let mut entries = Entries::open(root.try_clone()?)?;
        while let Some((name, _)) = entries.next_typed()? {
            work.progress()?;
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let name = OsString::from_vec(name.to_bytes().to_vec());
            children.push(Child {
                entry: self.inspect(&root, volume, &name),
                name,
            });
        }
        self.checked()?;
        Ok(children)
    }
    pub(in crate::disk) fn entry(&self, name: &OsStr) -> Result<Entry> {
        let (dir, volume) = self.checked()?;
        self.inspect(&dir, volume, name)
    }
    pub(in crate::disk) fn mkdir(&self, name: &OsStr, work: &Work) -> Result<Self> {
        let (dir, volume) = self.checked()?;
        let entry = leaf(name)?;
        work.publish(|| {
            // SAFETY: a live parent and a checked single leaf.
            mutate::status(unsafe { libc::mkdirat(dir.as_raw_fd(), entry.as_ptr(), 0o777) })
        })?;
        let Entry::Folder(child) = self.inspect(&dir, volume, name)? else {
            return Err(Error::Changed);
        };
        Ok(child)
    }
    pub(crate) fn fresh(&self, name: &OsStr) -> Result<String> {
        leaf(name)?;
        Grant {
            usage: Use::Save,
            parent: self.path.clone(),
            folder: self.id,
            name: name.as_bytes().to_vec(),
            selected: None,
            replace: None,
        }
        .encode()
    }
}
