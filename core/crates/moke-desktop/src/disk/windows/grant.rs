// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Only the encrypted queue carries these grants. A name alone can neither
//! resume a write nor authorize replacement of a selected file.
use super::*;
use moke_domain::files::{System, candidate, download_name};
use serde::{Deserialize, Serialize};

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
impl From<Identity> for Object {
    fn from(id: Identity) -> Self {
        Self {
            file: id.file,
            created: id.generation,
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
        object: id.into(),
        version: Version::read(file, info)?,
        changed: info.ChangeTime,
        attributes: info.FileAttributes,
    })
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

impl Grant {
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
            folder: id.into(),
            name: leaf(name)?,
            selected,
            replace: None,
        })
    }

    fn parent(&self) -> PathBuf {
        OsString::from_wide(&self.parent).into()
    }
    fn directory(&self) -> Result<File> {
        let dir = folder(&self.parent())?;
        if Object::from(handles::directory(&dir)?) != self.folder {
            return Err(Error::Changed);
        }
        Ok(dir)
    }
    fn leaf(&self) -> OsString {
        OsString::from_wide(&self.name)
    }
    pub(crate) fn stage_path(&self) -> PathBuf {
        self.parent().join(self.leaf())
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
        let root = self.directory()?;
        let file = child(&root, &self.leaf(), access, sharing)?;
        let data = regular(&file)?;
        if data.object != expected.object || self.purpose != Purpose::Download && data != expected {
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
        self.checked(access, FILE_SHARE_READ).map(|(file, _)| file)
    }
    pub(crate) fn inspect(&self) -> Result<(u64, i64)> {
        let v = self.checked(FILE_READ_ATTRIBUTES, SHARE)?.1.version;
        let ns = v
            .modified
            .checked_sub(116_444_736_000_000_000)
            .and_then(|n| n.checked_mul(100))
            .ok_or(Error::Invalid)?;
        Ok((v.size, ns))
    }

    pub(crate) fn download(default: &Path, name: &str, choice: Option<&str>) -> Result<(Self, File)> {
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
                folder: handles::directory(&dir)?.into(),
                name: download_name(System::Windows, name)
                    .encode_utf16()
                    .collect(),
                selected: None,
                replace: None,
            }
        };
        let root = grant.directory()?;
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
            grant.selected = Some(regular(&file).inspect_err(|_| {
                let _ = handles::delete(&file);
            })?);
            grant.purpose = Purpose::Download;
            return Ok((grant, file));
        }
        Err(Error::Exists)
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
            Err(Error::Missing) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Hold the completed file without write or delete sharing. If the
    /// selected entry changed, publish under a fresh name by handle instead.
    pub(crate) fn publish(&self, expected: u64) -> Result<PathBuf> {
        let (original, stamp) = self.replace.as_ref().ok_or(Error::Invalid)?;
        if self.purpose != Purpose::Download {
            return Err(Error::Denied);
        }
        let name = OsString::from_wide(original);
        let root = self.directory()?;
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
                None,
            )
        };
        if replace().is_ok() {
            return Ok(self.path());
        }

        // ReplaceFile can move a name even when it reports an error.
        // Reopen only our unchanged staging file, never an incoming one.
        let (file, after) = self.checked(DELETE, FILE_SHARE_READ)?;
        if after.version != current.version {
            return Err(Error::Changed);
        }
        // Try the chosen spelling first, without replacement. A missing
        // destination or a conflicting arrival needs no separate existence test.
        if handles::rename(&file, &root, original, false).is_ok() {
            return Ok(self.path());
        }
        self.save_beside(&root, &file, &name)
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
