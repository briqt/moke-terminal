// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One editor save on one subsystem. Metadata checks narrow races but v3 has no
//! compare-and-swap operation or stable file identity.

use super::{MAX_BATCH, OpenFlags, SftpAttrs, SftpClient, SftpFile, SshError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveLink {
    pub raw: String,
    pub resolved: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveEvidence {
    pub path: String,
    pub attrs: Option<SftpAttrs>,
    pub link: Option<SaveLink>,
    /// Only a conflict with a missing entry can authorize recreation.
    pub recreate_mask: Option<u32>,
    /// Where the server says that the directory of `path` leads, or `None` if
    /// it does not say. Through a link, a path that stays the same may lead to
    /// another file with the same attributes.
    pub folder: Option<String>,
}

pub struct SaveRequest {
    pub path: String,
    pub expected: SaveEvidence,
    pub bytes: Vec<u8>,
    pub review_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveStage {
    Verify,
    Create,
    Open,
    Write,
    Permissions,
    Close,
    Rename,
    Truncate,
    Cleanup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveField {
    Size,
    Mtime,
    Mode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveReason {
    MissingAttributes {
        fields: Vec<SaveField>,
    },
    InvalidTarget,
    Denied,
    Failed,
    /// The file is another account's or group's, which can neither be kept nor
    /// passed on without letting somebody else in or shutting them out.
    Ownership,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SaveResult {
    Conflict {
        observed: SaveEvidence,
        temporary_left: bool,
    },
    NotWritten {
        stage: SaveStage,
        reason: SaveReason,
        temporary_left: bool,
    },
    Committed {
        snapshot: SaveEvidence,
    },
    CommittedNeedsRefresh {
        reason: SaveReason,
    },
    PossiblyPartial {
        stage: SaveStage,
    },
    Unknown {
        stage: SaveStage,
        temporary_left: bool,
    },
}

use SaveResult::*;
use SaveStage::*;
type Step<T> = Result<T, Box<SaveResult>>;

fn stopped(stage: SaveStage, reason: SaveReason) -> SaveResult {
    NotWritten {
        stage,
        reason,
        temporary_left: false,
    }
}

fn reason(error: SshError) -> SaveReason {
    match error {
        SshError::Sftp { status: 3 } => SaveReason::Denied,
        _ => SaveReason::Failed,
    }
}

fn failed(stage: SaveStage) -> impl FnOnce(SshError) -> SaveResult {
    move |error| stopped(stage, reason(error))
}

pub(super) fn refused(error: &SshError) -> bool {
    matches!(error, SshError::Sftp { status: 2..=5 | 8 })
}

fn residue(mut result: SaveResult) -> SaveResult {
    match &mut result {
        Conflict { temporary_left, .. } | NotWritten { temporary_left, .. } => {
            *temporary_left = true
        }
        _ => {}
    }
    result
}

pub(super) fn regular(attrs: &SftpAttrs) -> Result<u32, SaveReason> {
    let mut fields = vec![];
    if attrs.size.is_none() {
        fields.push(SaveField::Size);
    }
    if attrs.mtime.is_none() {
        fields.push(SaveField::Mtime);
    }
    if attrs.mode.is_none() {
        fields.push(SaveField::Mode);
    }
    if !fields.is_empty() {
        return Err(SaveReason::MissingAttributes { fields });
    }
    let mode = attrs.mode.unwrap();
    if mode & 0o170000 != 0o100000 || attrs.size.unwrap() > i64::MAX as u64 {
        return Err(SaveReason::InvalidTarget);
    }
    Ok(mode & 0o7777)
}

pub(super) fn owner(attrs: &SftpAttrs) -> Option<(u32, u32)> {
    attrs.uid.zip(attrs.gid)
}

pub(super) fn same(a: &SftpAttrs, b: &SftpAttrs) -> bool {
    a.size == b.size && a.mtime == b.mtime && a.mode == b.mode && owner(a) == owner(b)
}

/// The directory part of a path as it was given. A link in it must not be
/// taken out together with a following `..`.
pub(super) fn folder(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(end) => &path[..end],
        None => ".",
    }
}

impl SaveEvidence {
    /// Whether what was found at the same path later is in the same directory,
    /// as far as that was known before.
    fn stays(&self, now: &Self) -> bool {
        self.folder.is_none() || self.folder == now.folder
    }

    fn mask(&self) -> Result<u32, SaveReason> {
        match &self.attrs {
            Some(attrs) => regular(attrs),
            None if self.link.is_none() => self
                .recreate_mask
                .map(|m| m & 0o600)
                .ok_or(SaveReason::InvalidTarget),
            None => Err(SaveReason::InvalidTarget),
        }
    }
}

impl SftpClient {
    /// Only LSTAT can witness absence. A dangling link fails the entire lookup.
    pub async fn save_evidence(&self, path: &str) -> Result<SaveEvidence, SshError> {
        let mut evidence = SaveEvidence {
            path: path.into(),
            attrs: None,
            link: None,
            recreate_mask: None,
            folder: None,
        };
        // Both are asked at once, for the directory first. The entry decides
        // what went wrong, as a server may well not resolve paths.
        let (folder, entry) = tokio::join!(self.canonicalize(folder(path)), self.lstat(path));
        let entry = match entry {
            Err(SshError::Sftp { status: 2 }) => None,
            entry => Some(entry?),
        };
        evidence.folder = match folder {
            Ok(folder) => Some(folder),
            Err(SshError::Sftp { status }) if !matches!(status, 6 | 7) => None,
            Err(SshError::Protocol { .. }) => None,
            Err(error) => return Err(error),
        };
        let Some(entry) = entry else {
            return Ok(evidence);
        };
        evidence.attrs = Some(if entry.mode.is_some_and(|m| m & 0o170000 == 0o120000) {
            evidence.link = Some(SaveLink {
                raw: self.readlink(path).await?,
                resolved: self.canonicalize(path).await?,
            });
            self.stat(path).await?
        } else {
            entry
        });
        Ok(evidence)
    }

    pub async fn save_text(&self, request: SaveRequest) -> SaveResult {
        let save = Save {
            client: self,
            expected: &request.expected,
            bytes: &request.bytes,
        };
        if request.path != request.expected.path
            || request.path.is_empty()
            || request.path.contains('\0')
        {
            return stopped(Verify, SaveReason::InvalidTarget);
        }
        if let Err(result) = save.verify(request.review_only).await {
            return *result;
        }
        if save.expected.link.is_some() || (save.expected.attrs.is_some() && !self.0.posix_rename) {
            return save.in_place().await;
        }
        save.replace().await
    }
}

/// How a file that is there already gets its new content.
enum Way {
    /// By the new file, which was created with these attributes.
    Replaced(SftpAttrs),
    /// Through this handle of its own.
    InPlace(SftpFile),
}

struct Save<'a> {
    client: &'a SftpClient,
    expected: &'a SaveEvidence,
    bytes: &'a [u8],
}

impl Save<'_> {
    async fn verify(&self, review_only: bool) -> Step<()> {
        let mask = self.expected.mask().map_err(|r| stopped(Verify, r))?;
        let mut observed = self
            .client
            .save_evidence(&self.expected.path)
            .await
            .map_err(failed(Verify))?;
        // What was found names no folder then. A yes to a question about it
        // would count for any, so there is none, and the next save is checked
        // against what this one was.
        if self.expected.folder.is_some() && observed.folder.is_none() {
            return Err(Box::new(stopped(Verify, SaveReason::Failed)));
        }
        if observed.attrs.is_none() {
            observed.recreate_mask = Some(mask & 0o600);
        }
        observed.mask().map_err(|r| stopped(Verify, r))?;
        let matches = match (&self.expected.attrs, &observed.attrs) {
            (None, None) => true,
            (Some(a), Some(b)) => same(a, b),
            _ => false,
        };
        let same = matches && self.expected.link == observed.link && self.expected.stays(&observed);
        if review_only || !same {
            return Err(Box::new(Conflict {
                observed,
                temporary_left: false,
            }));
        }
        Ok(())
    }

    async fn write(&self, file: &SftpFile) -> Result<(), SshError> {
        for (index, chunk) in self.bytes.chunks(MAX_BATCH).enumerate() {
            file.write_at((index * MAX_BATCH) as u64, chunk).await?;
        }
        Ok(())
    }

    /// Adopts the path as the next baseline only while it still is what this
    /// save left, as its own handle last saw it.
    async fn refresh(&self, written: &SftpAttrs) -> SaveResult {
        let snapshot = match self.client.save_evidence(&self.expected.path).await {
            Ok(s) => s,
            Err(error) => {
                return CommittedNeedsRefresh {
                    reason: reason(error),
                };
            }
        };
        let Some(attrs) = &snapshot.attrs else {
            return CommittedNeedsRefresh {
                reason: SaveReason::InvalidTarget,
            };
        };
        let mode = match regular(attrs) {
            Ok(mode) => mode,
            Err(reason) => return CommittedNeedsRefresh { reason },
        };
        if self.expected.mask() != Ok(mode)
            || snapshot.link != self.expected.link
            || !self.expected.stays(&snapshot)
            || attrs.size != Some(self.bytes.len() as u64)
            || !attrs.matches_handle(written)
        {
            return CommittedNeedsRefresh {
                reason: SaveReason::InvalidTarget,
            };
        }
        Committed { snapshot }
    }

    async fn in_place(&self) -> SaveResult {
        if let Err(result) = self.verify(false).await {
            return *result;
        }
        let file = match self
            .client
            .open(&self.expected.path, OpenFlags::WRITE.bits(), None)
            .await
        {
            Ok(file) => file,
            Err(error) => return failed(Open)(error),
        };
        self.write_through(file).await
    }

    /// Writes to the file itself, which `file` was opened for. It is checked
    /// once more before anything of it is lost.
    async fn write_through(&self, file: SftpFile) -> SaveResult {
        let Some(expected) = &self.expected.attrs else {
            return stopped(Verify, SaveReason::InvalidTarget);
        };
        let result = async {
            let handle = file.stat().await.map_err(failed(Verify))?;
            self.verify(false).await.map_err(|e| *e)?;
            regular(&handle).map_err(|r| stopped(Verify, r))?;
            if !expected.matches_handle(&handle) {
                return Err(stopped(Verify, SaveReason::InvalidTarget));
            }
            // Never empty a file just to write it. Leave the old tail until
            // every byte of the draft has been acknowledged on this handle.
            self.write(&file)
                .await
                .map_err(|_| PossiblyPartial { stage: Write })?;
            let length = self.bytes.len() as u64;
            if length < handle.size.unwrap() {
                let mut started = false;
                if let Err(error) = file.set_len_tracked(length, &mut started).await {
                    return Err(if length != 0 {
                        PossiblyPartial { stage: Truncate }
                    } else if !started || refused(&error) {
                        failed(Truncate)(error)
                    } else {
                        Unknown {
                            stage: Truncate,
                            temporary_left: false,
                        }
                    });
                }
            }
            // Whoever writes after the close must not become the baseline.
            Ok((handle, file.stat().await))
        }
        .await;
        let close = file.close().await;
        match result {
            Err(result) => result,
            Ok(_) if close.is_err() => PossiblyPartial { stage: Close },
            Ok((_, Err(error))) => CommittedNeedsRefresh {
                reason: reason(error),
            },
            Ok((handle, Ok(written)))
                if written.mode != handle.mode || owner(&written) != owner(&handle) =>
            {
                CommittedNeedsRefresh {
                    reason: SaveReason::InvalidTarget,
                }
            }
            Ok((_, Ok(written))) => self.refresh(&written).await,
        }
    }

    /// Before writing, check the permissions of the empty temporary. An
    /// existing file can keep its own access rules through an in-place save.
    async fn way(&self, temp: &str, file: &SftpFile, mask: u32) -> Step<Way> {
        let (ownership, created) = match &self.expected.attrs {
            Some(original) => {
                let (owner, attrs) = file.adopt_owner(original).await.map_err(failed(Verify))?;
                (Some(owner), attrs)
            }
            None => (None, file.stat().await.map_err(failed(Verify))?),
        };
        let by_handle = regular(&created).map_err(|r| stopped(Verify, r))?;
        let entry = self.client.lstat(temp).await.map_err(failed(Verify))?;
        let by_name = regular(&entry).map_err(|r| stopped(Verify, r))?;
        if created.size != Some(0) || !entry.matches_handle(&created) {
            return Err(Box::new(stopped(Verify, SaveReason::InvalidTarget)));
        }
        let private = mask & 0o600;
        let Some(ownership) = ownership else {
            // Explicit recreation follows the path permissions. On Windows a
            // file may inherit read access for the Users group even when SFTP
            // v3 reports 0600, indistinguishable from a private file.
            if by_name & !private != 0 {
                return Err(Box::new(stopped(Permissions, SaveReason::InvalidTarget)));
            }
            return Ok(Way::Replaced(created));
        };
        let wide = (by_name | by_handle) & !private != 0;
        if !wide && ownership.kept() {
            return Ok(Way::Replaced(created));
        }
        let path = &self.expected.path;
        match self.client.open(path, OpenFlags::WRITE.bits(), None).await {
            Ok(old) => Ok(Way::InPlace(old)),
            Err(error) if wide || !refused(&error) => Err(Box::new(failed(Open)(error))),
            Err(_) if ownership.allows(mask) => Ok(Way::Replaced(created)),
            Err(_) => Err(Box::new(stopped(Permissions, SaveReason::Ownership))),
        }
    }

    async fn prepare(&self, file: &SftpFile, mask: u32, created: SftpAttrs) -> Step<SftpAttrs> {
        self.write(file).await.map_err(failed(Write))?;
        self.verify(false).await?;
        let final_attrs = if self.expected.attrs.is_some() {
            file.sync_permissions(mask)
                .await
                .map_err(failed(Permissions))?
        } else {
            // The full mask is checked by name after closing, before rename.
            file.set_permissions(mask)
                .await
                .map_err(failed(Permissions))?;
            file.stat().await.map_err(failed(Verify))?
        };
        regular(&final_attrs).map_err(|r| stopped(Verify, r))?;
        if final_attrs.size != Some(self.bytes.len() as u64)
            || owner(&created) != owner(&final_attrs)
        {
            return Err(Box::new(stopped(Verify, SaveReason::InvalidTarget)));
        }
        Ok(final_attrs)
    }

    async fn cleanup(&self, temp: &str, witness: Option<&SftpAttrs>) -> bool {
        let Some(attrs) = witness.filter(|a| regular(a).is_ok()) else {
            return false;
        };
        match self.client.lstat(temp).await {
            Err(SshError::Sftp { status: 2 }) => true,
            Ok(mut current) => {
                // Some servers tell the owner of a path and not of a handle.
                // That is let pass only while the file holds nothing yet.
                if owner(attrs).is_none() && attrs.size == Some(0) {
                    (current.uid, current.gid) = (attrs.uid, attrs.gid);
                }
                current.matches_handle(attrs) && self.client.remove(temp).await.is_ok()
            }
            _ => false,
        }
    }

    async fn replace(&self) -> SaveResult {
        let target = &self.expected.path;
        let overwrite = self.expected.attrs.is_some();
        let mask = self.expected.mask().expect("verified target");
        let mut random = [0; 16];
        if aws_lc_rs::rand::fill(&mut random).is_err() {
            return stopped(Create, SaveReason::Failed);
        }
        let prefix = target.rfind('/').map_or("", |i| &target[..=i]);
        let temp = format!("{prefix}.moke-tmp-{:032x}", u128::from_be_bytes(random));
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        let file = match self
            .client
            .open(&temp, flags.bits(), Some(mask & 0o600))
            .await
        {
            Ok(file) => file,
            Err(SshError::Sftp { status: 3 })
                if overwrite
                    && matches!(
                        self.client.lstat(&temp).await,
                        Err(SshError::Sftp { status: 2 })
                    ) =>
            {
                return self.in_place().await;
            }
            Err(error) if refused(&error) => return failed(Create)(error),
            Err(error) => return residue(failed(Create)(error)),
        };

        let prepared = match self.way(&temp, &file, mask).await {
            Ok(Way::Replaced(created)) => self.prepare(&file, mask, created).await,
            Ok(Way::InPlace(old)) => {
                let witness = file.stat().await.ok();
                let _ = file.close().await;
                if !self.cleanup(&temp, witness.as_ref()).await {
                    return residue(stopped(Cleanup, SaveReason::Failed));
                }
                return self.write_through(old).await;
            }
            Err(result) => Err(result),
        };
        let witness = match &prepared {
            Ok(attrs) => Some(attrs.clone()),
            Err(_) => file.stat().await.ok(),
        };
        let close = file.close().await;
        let ready = async {
            let attrs = prepared.map_err(|e| *e)?;
            close.map_err(failed(Close))?;
            let current = self.client.lstat(&temp).await.map_err(failed(Verify))?;
            if regular(&current) != Ok(mask) || !current.matches_handle(&attrs) {
                return Err(stopped(Verify, SaveReason::InvalidTarget));
            }
            self.verify(false).await.map_err(|e| *e)?;
            Ok(attrs)
        }
        .await;
        let mut started = false;
        let result = match ready {
            Err(result) => result,
            Ok(attrs) => match self
                .client
                .rename_tracked(&temp, target, overwrite, &mut started)
                .await
            {
                Ok(()) => return self.refresh(&attrs).await,
                Err(SshError::Sftp { status: 8 }) if overwrite => {
                    if !self.cleanup(&temp, witness.as_ref()).await {
                        return residue(stopped(Cleanup, SaveReason::Failed));
                    }
                    return self.in_place().await;
                }
                Err(error) if !started => failed(Rename)(error),
                Err(error) if !refused(&error) => {
                    return Unknown {
                        stage: Rename,
                        temporary_left: true,
                    };
                }
                Err(error) if !overwrite => self
                    .verify(false)
                    .await
                    .err()
                    .map(|e| *e)
                    .unwrap_or_else(|| failed(Rename)(error)),
                Err(error) => failed(Rename)(error),
            },
        };
        if self.cleanup(&temp, witness.as_ref()).await {
            result
        } else {
            residue(result)
        }
    }
}
