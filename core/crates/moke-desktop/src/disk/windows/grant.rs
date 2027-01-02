// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Only the encrypted queue carries these grants. A name alone can neither
//! resume a write nor authorize replacement of a selected file.
use super::*;
pub(crate) use super::handles::open_backup;
use moke_domain::files::{System, candidate, download_name};
use serde::{Deserialize, Serialize};

/// Mark a newly created external-viewer copy through its original handle.
pub(crate) fn mark_remote_copy(file: &File) -> io::Result<()> {
    use std::io::Write;
    let mut stream = handles::zone(file, true)
        .map_err(|_| io::Error::other("cannot open the origin stream"))?;
    stream.set_len(0)?;
    stream.write_all(b"[ZoneTransfer]\r\nZoneId=3\r\n")
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
enum Purpose {
    Upload,
    Save,
    Download,
}

// Neither the drive letter nor the volume number is a persistent file ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Object {
    file: u128,
    created: u64,
}
impl Object {
    fn read(file: &File, id: Identity) -> Self {
        // Some servers derive creation time from mutable timestamps. Even
        // adding a child may change the reported birth time of its directory.
        let derived = metadata::remote(file)
            || handles::filesystem(file).is_some_and(|fs| fs.eq_ignore_ascii_case("9P"));
        Self {
            file: id.file,
            created: if derived { 0 } else { id.generation },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    object: Object,
    version: Version,
    changed: i64,
    attributes: u32,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grant {
    purpose: Purpose,
    parent: Vec<u16>,
    folder: Object,
    name: Vec<u16>,
    selected: Option<Stamp>,
    replace: Option<(Vec<u16>, Stamp)>,
    /// A private local file, separate from the selected destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local: Option<(Vec<u16>, Object)>,
}

fn folder(path: &Path) -> Result<File> {
    open(
        path,
        FILE_LIST_DIRECTORY | FILE_TRAVERSE,
        SHARE & !FILE_SHARE_DELETE,
        0,
    )
}
fn regular(file: &File) -> Result<Stamp> {
    let info = basic(file)?;
    if offline(info.FileAttributes) {
        return Err(Error::Offline);
    }
    if handles::file_kind(file, info.FileAttributes)? != EntryKind::Regular {
        return Err(Error::Unsupported);
    }
    let id = identity(file, info.CreationTime)?;
    if id.file == u128::MAX {
        return Err(Error::Unsupported);
    }
    Ok(Stamp {
        object: Object::read(file, id),
        version: Version::read(file, info)?,
        changed: info.ChangeTime,
        attributes: info.FileAttributes,
    })
}
fn measured(v: Version) -> Result<(u64, i64)> {
    let ns = v
        .modified
        .checked_sub(116_444_736_000_000_000)
        .and_then(|n| n.checked_mul(100));
    Ok((v.size, ns.ok_or(Error::Invalid)?))
}
fn single(file: &File) -> Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the open file and the fixed-size result live through this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(last());
    }
    if info.nNumberOfLinks != 1 {
        return Err(Error::Changed);
    }
    Ok(())
}

pub(crate) fn download_handle(file: File) -> moke_kernel::files::local::HostFd {
    use moke_kernel::files::local::HostFd;
    let fat = handles::fat(&file) && !metadata::remote(&file);
    let mut fd = HostFd::from(OwnedHandle::from(file));
    fd.rounds_time_up = fat;
    fd
}

fn free_bytes(dir: &Path) -> Result<u64> {
    let path = names::path(dir)?;
    let mut free = 0;
    // SAFETY: the absolute path is terminated and free is writable.
    if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, null_mut(), null_mut()) } == 0 {
        return Err(last());
    }
    Ok(free)
}

impl Grant {
    pub(in crate::disk) fn free_bytes(&self) -> Result<u64> {
        let _dir = self.directory()?;
        free_bytes(&self.parent())
    }

    pub(crate) fn capture(path: &Path, save: bool) -> Result<Self> {
        let parent = path.parent().ok_or(Error::Invalid)?;
        let name = path.file_name().ok_or(Error::Invalid)?;
        let root = folder(parent)?;
        let id = handles::directory(&root)?;
        let selected = match child(&root, name, FILE_READ_ATTRIBUTES, SHARE) {
            Ok(file) => Some(regular(&file)?),
            Err(Error::Missing) if save => None,
            Err(e) => return Err(e),
        };
        Ok(Self {
            purpose: if save { Purpose::Save } else { Purpose::Upload },
            parent: parent.as_os_str().encode_wide().collect(),
            folder: Object::read(&root, id),
            name: leaf(name)?,
            selected,
            replace: None,
            local: None,
        })
    }

    fn parent(&self) -> PathBuf {
        OsString::from_wide(&self.parent).into()
    }
    fn directory(&self) -> Result<File> {
        let dir = folder(&self.parent()).map_err(changed)?;
        if Object::read(&dir, handles::directory(&dir)?) != self.folder {
            return Err(Error::Changed);
        }
        Ok(dir)
    }
    fn leaf(&self) -> OsString {
        OsString::from_wide(&self.name)
    }
    fn stage_folder(&self) -> Result<File> {
        let Some((directory, expected)) = &self.local else {
            return self.directory();
        };
        let path = PathBuf::from(OsString::from_wide(directory));
        let root = folder(&path).map_err(changed)?;
        if Object::read(&root, handles::directory(&root)?) != *expected {
            return Err(Error::Changed);
        }
        Ok(root)
    }

    pub(crate) fn stage_path(&self) -> PathBuf {
        self.local
            .as_ref()
            .map_or_else(
                || self.parent(),
                |(dir, _)| PathBuf::from(OsString::from_wide(dir)),
            )
            .join(self.leaf())
    }
    pub(crate) fn path(&self) -> PathBuf {
        self.parent().join(
            self.replace
                .as_ref()
                .map_or_else(|| self.leaf(), |r| OsString::from_wide(&r.0)),
        )
    }
    pub(crate) fn encode(&self) -> Result<String> {
        serde_json::to_string(self)
            .map(|s| format!("windows-file:{s}"))
            .map_err(|_| Error::Invalid)
    }
    pub(crate) fn decode(uri: &str) -> Result<Self> {
        let grant: Self =
            serde_json::from_str(uri.strip_prefix("windows-file:").ok_or(Error::Invalid)?)
                .map_err(|_| Error::Invalid)?;
        names::path(&grant.parent())?;
        leaf(&grant.leaf())?;
        if let Some((dir, _)) = &grant.local {
            if grant.replace.is_none() {
                return Err(Error::Invalid);
            }
            names::path(Path::new(&OsString::from_wide(dir)))?;
        }
        if let Some((name, ..)) = &grant.replace {
            leaf(&OsString::from_wide(name))?;
            if grant.purpose != Purpose::Download
                || grant.selected.is_none()
                || !grant
                    .leaf()
                    .to_str()
                    .and_then(|n| n.strip_prefix(".moke-copy-"))
                    .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(Error::Invalid);
            }
        }
        Ok(grant)
    }

    fn checked(&self, access: u32, sharing: u32) -> Result<(File, Stamp)> {
        let expected = self.selected.ok_or(Error::Changed)?;
        let root = self.stage_folder()?;
        let file = child(&root, &self.leaf(), access, sharing)?;
        let data = regular(&file)?;
        if data.object != expected.object
            || match self.purpose {
                Purpose::Upload => data.version != expected.version,
                Purpose::Save => data != expected,
                Purpose::Download => false,
            }
        {
            return Err(Error::Changed);
        }
        if self.purpose == Purpose::Download {
            single(&file)?
        }
        Ok((file, data))
    }
    pub(crate) fn open(&self, upload: bool, write: bool) -> Result<File> {
        if !matches!(
            (self.purpose, upload, write),
            (Purpose::Upload, true, false) | (Purpose::Download, false, _)
        ) {
            return Err(Error::Denied);
        }
        let access = FILE_READ_DATA | if write { FILE_WRITE_DATA } else { 0 };
        self.checked(access, if upload { SHARE } else { FILE_SHARE_READ })
            .map(|(file, _)| file)
    }
    pub(crate) fn inspect(&self) -> Result<(u64, i64)> {
        measured(self.checked(FILE_READ_ATTRIBUTES, SHARE)?.1.version)
    }
    /// The length of the file this download created and its time of change
    /// now, in nanoseconds.
    pub(crate) fn measure(&self) -> Result<(u64, i64)> {
        if self.purpose != Purpose::Download || self.staged() {
            return Err(Error::Invalid);
        }
        self.inspect()
    }
    /// Delete that file if it still has this length and time. Otherwise it
    /// stays, and they are returned as they are now.
    pub(crate) fn discard(&self, left: (u64, i64)) -> Result<Option<(u64, i64)>> {
        if self.purpose != Purpose::Download || self.staged() {
            return Err(Error::Invalid);
        }
        // Nothing else can write to it or rename it while it is held.
        let (file, now) = self.checked(DELETE, FILE_SHARE_READ)?;
        let now = measured(now.version)?;
        if now != left {
            return Ok(Some(now));
        }
        handles::delete(&file)?;
        handles::close(file)?;
        Ok(None)
    }

    #[cfg(test)]
    pub(crate) fn download(
        default: &Path,
        name: &str,
        choice: Option<&str>,
    ) -> Result<(Self, File)> {
        Self::download_with_size(default, name, choice, None)
    }
    pub(crate) fn download_with_size(
        default: &Path,
        name: &str,
        choice: Option<&str>,
        size: Option<u64>,
    ) -> Result<(Self, File)> {
        let mut grant = if let Some(choice) = choice {
            let mut target = Self::decode(choice)?;
            if target.purpose != Purpose::Save || target.replace.is_some() {
                return Err(Error::Invalid);
            }
            if let Some(original) = target.selected {
                let random = crate::new_id().map_err(|_| Error::Io)?;
                let temp = format!(".moke-copy-{random}").encode_utf16().collect();
                target.replace = Some((std::mem::replace(&mut target.name, temp), original));
            }
            target
        } else {
            let dir = folder(default)?;
            Self {
                purpose: Purpose::Download,
                parent: default.as_os_str().encode_wide().collect(),
                folder: Object::read(&dir, handles::directory(&dir)?),
                name: download_name(System::Windows, name)
                    .encode_utf16()
                    .collect(),
                selected: None,
                replace: None,
                local: None,
            }
        };
        let root = grant.directory()?;
        let private = grant.staged() && metadata::shared(&root, &grant.parent());
        #[cfg(test)]
        let private = private || (grant.staged() && tests::at("private_download").is_err());
        if private {
            let (dir, local) = crate::windows::storage::copies::downloads()?;
            if metadata::remote(&local) || metadata::wsl(&local, &dir) {
                return Err(Error::Unsupported);
            }
            if let Some(size) = size
                && size > free_bytes(&dir)?
            {
                return Err(Error::Full);
            }
            grant.local = Some((
                dir.as_os_str().encode_wide().collect(),
                Object::read(&local, handles::directory(&local)?),
            ));
            let file = crate::windows::storage::recovery_file(&grant.stage_path())?;
            return grant.created(file);
        }
        let base = grant.leaf();
        for attempt in 0..=u32::MAX {
            if attempt > 0 {
                grant.name = numbered(&base, attempt)?;
            }
            let file = match handles::create(
                &root,
                &mut grant.name,
                false,
                FILE_READ_DATA | FILE_WRITE_DATA | DELETE,
                FILE_SHARE_READ,
            ) {
                Ok(file) => file,
                Err(Error::Exists) if !grant.staged() => continue,
                Err(e) => return Err(e),
            };
            return grant.created(file);
        }
        Err(Error::Exists)
    }
    fn created(mut self, file: File) -> Result<(Self, File)> {
        self.selected = Some(regular(&file).inspect_err(|_| {
            let _ = handles::delete(&file);
        })?);
        self.purpose = Purpose::Download;
        Ok((self, file))
    }
    pub(crate) fn private_stage(&self) -> bool {
        self.local.is_some()
    }
    pub(crate) fn staged(&self) -> bool {
        self.replace.is_some()
    }
    pub(crate) fn replaces(&self) -> bool {
        self.staged() || (self.purpose == Purpose::Save && self.selected.is_some())
    }
    pub(crate) fn abandon(&self) -> Result<()> {
        if self.purpose != Purpose::Download {
            return Err(Error::Denied);
        }
        let (file, v) = self.checked(DELETE, FILE_SHARE_READ)?;
        if v.version.size != 0 || self.selected.is_none_or(|old| old.version != v.version) {
            return Err(Error::Changed);
        }
        handles::delete(&file)
    }

    pub(crate) fn remove_stage(&self) -> Result<()> {
        if self.purpose != Purpose::Download || !self.staged() {
            return Err(Error::Denied);
        }
        match self.checked(DELETE, FILE_SHARE_READ) {
            Ok((file, _)) => handles::delete(&file),
            // A recovery file belongs to the user once its path was reported.
            // Removing a task only ever discards the original staging name.
            Err(Error::Missing) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Hold the completed file without write or delete sharing. If the
    /// selected entry changed, publish under a fresh name by handle instead.
    #[cfg(test)]
    pub(crate) fn publish(&self, expected: u64) -> Result<PathBuf> {
        self.publish_with(expected, |_| Ok(()), &mut None)
    }

    pub(crate) fn publish_with(
        &self,
        expected: u64,
        check: impl Fn(bool) -> Result<()>,
        retained: &mut Option<PathBuf>,
    ) -> Result<PathBuf> {
        let (original, stamp) = self.replace.as_ref().ok_or(Error::Invalid)?;
        if self.purpose != Purpose::Download {
            return Err(Error::Denied);
        }
        let name = OsString::from_wide(original);
        check(false)?;
        let root = self.directory()?;
        if self.local.is_some() {
            return self.write_back(&root, &name, stamp, expected, check, retained);
        }
        let (staged, current) = self.checked(
            DELETE | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES,
            FILE_SHARE_READ,
        )?;
        if current.version.size != expected {
            return Err(Error::Changed);
        }
        metadata::sync(&staged)?;
        // Keep the selected name only when its original owner and metadata
        // still agree. Any refusal to replace it leaves the complete file
        // eligible for an exclusive rename alongside it.
        let replace = || -> Result<()> {
            check(false)?;
            let old = child(&root, &name, DELETE, FILE_SHARE_READ)?;
            if regular(&old)? != *stamp || stamp.attributes & FILE_ATTRIBUTE_READONLY != 0 {
                return Err(Error::Changed);
            }
            if metadata::plain_fat(&root) {
                drop(old);
                return handles::rename(&staged, &root, original, true);
            }
            metadata::stamp(&staged, basic(&staged)?, Some(&old))?;
            write::replace_files(
                &root,
                &self.parent(),
                &name,
                &self.leaf(),
                old,
                staged,
                write::Destination::Download(retained),
            )
        };
        if replace().is_ok() {
            return Ok(self.path());
        }

        // ReplaceFile can move a name even when it reports an error.
        // Reopen only our unchanged staging file, never an incoming one.
        // A failed replacement may have copied the old creation time.
        check(false)?;
        let file = child(&root, &self.leaf(), DELETE, FILE_SHARE_READ)?;
        single(&file)?;
        let after = regular(&file)?;
        if after.object.file != current.object.file || after.version != current.version {
            return Err(Error::Changed);
        }
        // Try the chosen spelling first, without replacement. A missing
        // destination or a conflicting arrival needs no separate existence test.
        if handles::rename(&file, &root, original, false).is_ok() {
            return Ok(self.path());
        }
        self.save_beside(&root, &file, &name)
    }

    // A partial write must never turn back into an ordinary resumable
    // download. Give the complete local file a recovery name on failure.
    fn recovery_name(&self) -> OsString {
        let mut name = self.leaf();
        name.push(".recovery");
        name
    }

    fn write_back(
        &self,
        root: &File,
        name: &OsStr,
        selected: &Stamp,
        size: u64,
        check: impl Fn(bool) -> Result<()>,
        retained: &mut Option<PathBuf>,
    ) -> Result<PathBuf> {
        let (mut source, current) =
            self.checked(FILE_READ_DATA | FILE_WRITE_DATA | DELETE, FILE_SHARE_READ)?;
        if current.version.size != size {
            return Err(Error::Changed);
        }
        metadata::sync(&source)?;
        check(false)?;
        let old = child(root, name, FILE_WRITE_DATA, FILE_SHARE_READ)
            .ok()
            .filter(|file| {
                selected.attributes & FILE_ATTRIBUTE_READONLY == 0
                    && regular(file).as_ref() == Ok(selected)
            });
        // An unavailable or changed original is left alone. Only a new
        // entry may inherit access from the destination directory.
        let (target, path, overwrite) = match old {
            Some(old) => (old, self.path(), true),
            None => {
                let (target, path) = self.create_beside(root, name, || check(false))?;
                (target, path, false)
            }
        };
        let mut touched = false;
        let result = write::write_contents(&mut source, &target, size, None, || {
            check(overwrite && !touched)?;
            touched = true;
            Ok(())
        });
        if result.is_err() && !overwrite {
            let _ = handles::delete(&target);
        }
        let close = handles::close(target);
        if let Err(error) = result.and(close) {
            if touched && overwrite {
                let saved = self.recovery_name();
                *retained = Some(
                    if self
                        .stage_folder()
                        .and_then(|dir| handles::rename(&source, &dir, &leaf(&saved)?, false))
                        .is_ok()
                    {
                        self.stage_path().with_file_name(saved)
                    } else {
                        self.stage_path()
                    },
                );
            }
            return Err(error);
        }
        if handles::delete(&source)
            .and_then(|_| handles::close(source))
            .is_err()
        {
            *retained = Some(self.stage_path());
        }
        Ok(path)
    }

    fn create_beside(
        &self,
        root: &File,
        name: &OsStr,
        check: impl Fn() -> Result<()>,
    ) -> Result<(File, PathBuf)> {
        for index in 0..=u32::MAX {
            check()?;
            let mut target = if index == 0 {
                leaf(name)?
            } else {
                numbered(name, index)?
            };
            match handles::create(
                root,
                &mut target,
                false,
                FILE_WRITE_DATA | DELETE,
                FILE_SHARE_READ,
            ) {
                Ok(file) => return Ok((file, self.parent().join(OsString::from_wide(&target)))),
                Err(Error::Exists) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(Error::Exists)
    }

    fn save_beside(&self, root: &File, file: &File, name: &OsStr) -> Result<PathBuf> {
        for i in 1..=u32::MAX {
            let target = numbered(name, i)?;
            match handles::rename(file, root, &target, false) {
                Ok(()) => return Ok(self.parent().join(OsString::from_wide(&target))),
                Err(Error::Exists) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(Error::Exists)
    }
}

fn numbered(name: &OsStr, index: u32) -> Result<Vec<u16>> {
    if let Some(text) = name.to_str() {
        return names::new_name(OsStr::new(&candidate(text, index)));
    }
    let mut key = leaf(name)?;
    let suffix = format!("-{index}");
    key.truncate(255 - suffix.len());
    key.extend(suffix.encode_utf16());
    Ok(key)
}

/// The export inherits permissions from the destination folder. Create it
/// exclusively and publish by handle only after a successful flush.
pub(crate) fn save_backup(path: &Path, data: &[u8], overwrite: bool) -> Result<()> {
    use std::io::Write;
    let grant = Grant::capture(path, true)?;
    if grant.selected.is_some() && !overwrite {
        return Err(Error::Exists);
    }
    let root = grant.directory()?;
    let mut tmp = leaf(OsStr::new(&format!(
        ".moke-{}",
        crate::new_id().map_err(|_| Error::Io)?
    )))?;
    let mut file = handles::create(&root, &mut tmp, false, FILE_WRITE_DATA | DELETE, 0)?;
    let result = (|| {
        file.write_all(data)?;
        file.sync_all()?;
        grant.directory()?;
        if grant.selected.is_some() {
            grant.checked(FILE_READ_ATTRIBUTES, SHARE)?;
        }
        handles::rename(&file, &root, &grant.name, grant.selected.is_some())
    })();
    if result.is_err() {
        let _ = handles::delete(&file);
    }
    result
}

use crate::disk::folders::{Child, Entry};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Folder {
    path: Vec<u16>,
    id: Object,
    #[serde(skip)]
    volume: Option<u64>,
}
/// Keep the selection evidence without copying the parent path per file.
#[derive(Clone, Copy)]
pub(crate) struct Source(Stamp);

impl Folder {
    pub(crate) fn path(&self) -> PathBuf {
        OsString::from_wide(&self.path).into()
    }
    fn opened(path: &Path, file: &File) -> Result<Self> {
        let id = handles::directory(file)?;
        Ok(Self {
            path: path.as_os_str().encode_wide().collect(),
            id: Object::read(file, id),
            volume: Some(id.volume),
        })
    }
    pub(crate) fn capture(path: &Path) -> Result<Self> {
        if !path.is_absolute() {
            return Err(Error::Invalid);
        }
        let dir = open(
            path,
            FILE_LIST_DIRECTORY | FILE_TRAVERSE,
            SHARE & !FILE_SHARE_DELETE,
            FILE_FLAG_OPEN_REPARSE_POINT,
        )?;
        Self::opened(path, &dir)
    }
    fn checked(&self) -> Result<(File, u64)> {
        let dir = open(
            &self.path(),
            FILE_LIST_DIRECTORY | FILE_TRAVERSE,
            SHARE & !FILE_SHARE_DELETE,
            FILE_FLAG_OPEN_REPARSE_POINT,
        )
        .map_err(changed)?;
        let id = handles::directory(&dir)?;
        if self.id != Object::read(&dir, id) || self.volume.is_some_and(|v| v != id.volume) {
            return Err(Error::Changed);
        }
        Ok((dir, id.volume))
    }
    pub(crate) fn upload(&self, name: &OsStr, source: Source) -> Result<String> {
        Grant {
            purpose: Purpose::Upload,
            parent: self.path.clone(),
            folder: self.id,
            name: leaf(name)?,
            selected: Some(source.0),
            replace: None,
            local: None,
        }
        .encode()
    }
    fn inspect(&self, root: &File, volume: u64, name: &OsStr) -> Result<Entry> {
        let file = child(root, name, FILE_READ_ATTRIBUTES, SHARE & !FILE_SHARE_DELETE)?;
        let info = basic(&file)?;
        if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(Error::Unsupported);
        }
        let id = identity(&file, info.CreationTime)?;
        if id.volume != volume {
            return Err(Error::Mount);
        }
        match handles::file_kind(&file, info.FileAttributes)? {
            EntryKind::Directory => {
                Ok(Entry::Folder(Self::opened(&self.path().join(name), &file)?))
            }
            EntryKind::Regular => {
                let stamp = regular(&file)?;
                Ok(Entry::File {
                    number: id.file,
                    source: Source(stamp),
                    size: stamp.version.size,
                })
            }
            _ => Err(Error::Unsupported),
        }
    }
    pub(in crate::disk) fn number(&self) -> u128 {
        self.id.file
    }
    pub(in crate::disk) fn check_root(&self) -> Result<()> {
        self.checked().map(|_| ())
    }
    pub(in crate::disk) fn list(&self, work: &Work) -> Result<Vec<Child>> {
        let (root, volume) = self.checked()?;
        work.on_volume(volume)?;
        let mut children = Vec::new();
        entries::scan(&root, work, |name, _| {
            children.push(Child {
                entry: self.inspect(&root, volume, &name),
                name,
            });
            Ok(())
        })?;
        Ok(children)
    }
    pub(in crate::disk) fn entry(&self, name: &OsStr) -> Result<Entry> {
        let (dir, volume) = self.checked()?;
        self.inspect(&dir, volume, name)
    }
    pub(in crate::disk) fn mkdir(&self, name: &OsStr, work: &Work) -> Result<Self> {
        let (dir, _) = self.checked()?;
        let mut entry = names::new_name(name)?;
        let mut opened = None;
        work.publish(|| {
            opened = Some(handles::create(
                &dir,
                &mut entry,
                true,
                FILE_LIST_DIRECTORY | FILE_TRAVERSE,
                SHARE & !FILE_SHARE_DELETE,
            )?);
            Ok(())
        })?;
        Self::opened(&self.path().join(name), &opened.ok_or(Error::Io)?)
    }
    pub(crate) fn fresh(&self, name: &OsStr) -> Result<String> {
        Grant {
            purpose: Purpose::Save,
            parent: self.path.clone(),
            folder: self.id,
            name: names::new_name(name)?,
            selected: None,
            replace: None,
            local: None,
        }
        .encode()
    }
}
