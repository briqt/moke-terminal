// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Identify the affected operation before choosing an explanation. The
//! message for a missing directory does not apply to a missing file.
use super::{Action, Answer, Directory, Request};
use moke_domain::{TransferEffect, TransferResult, TransferStage};
use moke_kernel::files::{FileError, LocalRefusal, page::Changed, queue::Failure};
use moke_ssh::{IoKind, SshError, TailscaleAuthKind};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Context {
    List,
    Attributes,
    Read,
    Create,
    Rename,
    Remove,
    RemoveTree,
    Copy,
    Upload,
    Download,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Recovery {
    ShowHidden,
    ShowCopy,
    ExitAnyway,
    ClearFilter,
    Parent,
    Home,
    Retry,
    Refresh,
    Reconnect,
}

pub fn recovery(code: &str) -> Option<Recovery> {
    use Recovery::*;
    Some(match code {
        "files.unsavedExit" => ExitAnyway,
        "files.onlyHidden" => ShowHidden,
        "files.copyLeft" | "files.backupKept" => ShowCopy,
        "files.noMatches" => ClearFilter,
        "files.remoteDenied"
        | "files.localDenied"
        | "files.folderMissing"
        | "files.notDirectory" => Parent,
        "files.diskDisconnected" => Home,
        "files.inUse"
        | "files.locationTimeout"
        | "files.channelLimit"
        | "files.busy"
        | "files.stopping"
        | "files.recordsUnreadable"
        | "files.recordsElsewhere"
        | "files.recordsLocked"
        | "files.remoteIo"
        | "files.sftpStatus"
        | "hostUnreachable"
        | "hostRefused"
        | "unknownHost"
        | "connectTimeout"
        | "connect"
        | "reset"
        | "files.connectionLost" => Retry,
        "files.stale"
        | "files.listRead"
        | "files.requestEnded"
        | "files.partlyCopied"
        | "files.itemChanged"
        | "files.keyChanged"
        | "files.serverChanged"
        | "files.unknownPending"
        | "files.partlyDeleted"
        | "files.deleteIncomplete" => Refresh,
        "files.disconnected" | "auth" | "authInput" => Reconnect,
        code if moke_domain::network::codes::NetCode::parse(code).as_str() == code
            && moke_domain::network::codes::NetCode::parse(code).retryable() =>
        {
            Retry
        }
        _ => return None,
    })
}

pub fn remote_error(context: Context, error: &FileError) -> &'static str {
    use FileError as F;
    use SshError as S;
    let connecting = matches!(error, F::Connect { .. });
    match error {
        F::Directory if context == Context::Download => "files.downloadFolder",
        F::Directory => "files.expectedFile",
        F::Busy => "files.busy",
        F::Gone => "files.requestEnded",
        F::OtherServer => "files.serverChanged",
        F::OtherConnection | F::Stale => "files.stale",
        F::Cancelled => "files.cancelled",
        F::PartlyDeleted => "files.deleteIncomplete",
        F::Local { kind } => match kind {
            LocalRefusal::Denied => "files.fileDenied",
            LocalRefusal::Missing => "files.itemMissing",
            LocalRefusal::Unreadable => "files.localRead",
            LocalRefusal::Busy => "files.busy",
            LocalRefusal::Other if context == Context::Download => "files.localWrite",
            LocalRefusal::Other => "files.localOpen",
        },
        F::Connect { error, .. } | F::Operation { error } => match error {
            S::OtherHostKey => "files.serverChanged",
            S::HostKeyChanged => "changed",
            S::HostKeyRejected => "refused",
            S::AuthInput => "authInput",
            S::AuthFailed => "auth",
            S::TailscaleAuth { kind, .. } => match kind {
                TailscaleAuthKind::TimedOut => "timeout",
                TailscaleAuthKind::Cancelled => "cancelled",
                TailscaleAuthKind::Rejected => "auth",
            },
            S::Cancelled => "files.cancelled",
            S::Callback => "files.requestEnded",
            S::NoSftp => "files.noSftp",
            S::NoChannel { .. } => "files.channelLimit",
            S::NoCommonAlgorithm { .. } => "incompatible",
            S::Protocol { .. } if connecting => "protocol",
            S::Protocol { .. } => "files.protocol",
            S::Dial { code } => moke_domain::network::codes::NetCode::parse(code).as_str(),
            S::Io { kind } => match kind {
                IoKind::Timeout => "connectTimeout",
                IoKind::Refused => "hostRefused",
                IoKind::Unreachable => "hostUnreachable",
                IoKind::UnknownHost => "unknownHost",
                IoKind::Reset if connecting => "reset",
                IoKind::Reset => "files.connectionLost",
                IoKind::Other if connecting => "connect",
                IoKind::Other => "files.remoteIo",
            },
            S::Sftp { status } => match status {
                2 if context == Context::List => "files.folderMissing",
                2 => "files.itemMissing",
                3 if context == Context::List => "files.remoteDenied",
                3 => "files.remoteItemDenied",
                6 | 7 => "files.connectionLost",
                11 => "files.exists",
                _ => "files.sftpStatus",
            },
        },
    }
}

impl Answer {
    /// Interpret the retained outcome of a single page mutation. The
    /// transport may have lost an acknowledgement after making the change.
    pub(super) fn remote(context: Context, result: &Result<Changed, FileError>) -> Self {
        match result {
            Ok(Changed::Invalid) => Self::Refused("files.invalidName"),
            Ok(Changed::Exists) => Self::Refused("files.exists"),
            Ok(_) => Self::Done {
                removed: u64::from(matches!(context, Context::Remove | Context::RemoveTree)),
            },
            Err(error) => {
                let code = remote_error(context, error);
                match error {
                    FileError::PartlyDeleted => Self::Uncertain {
                        removed: 0,
                        cause: "files.deleteIncomplete",
                    },
                    FileError::Connect { .. }
                    | FileError::OtherServer
                    | FileError::OtherConnection
                    | FileError::Stale
                    | FileError::Busy => Self::Refused(code),
                    _ if context == Context::RemoveTree => Self::Uncertain {
                        removed: 0,
                        cause: "files.deleteIncomplete",
                    },
                    FileError::Operation {
                        error: SshError::Sftp { status },
                    } if !matches!(status, 6 | 7) => Self::Refused(code),
                    _ => Self::Uncertain {
                        removed: 0,
                        cause: "files.unknownPending",
                    },
                }
            }
        }
    }
}

pub fn transfer_error(reason: &Failure, upload: bool, done: i64) -> &str {
    if let Failure::Text(text) = reason
        && !text.is_empty()
    {
        return text;
    }
    transfer_code(reason, upload, done)
}

pub fn transfer_code(reason: &Failure, upload: bool, done: i64) -> &'static str {
    use TransferResult as R;
    match reason {
        Failure::Text(_) => "files.requestEnded",
        Failure::Interrupted => "files.interrupted",
        Failure::Destination { missing: true, .. } => "files.destinationMissing",
        Failure::Destination { .. } => "files.destinationChanged",
        Failure::OtherServer => "files.serverChanged",
        Failure::OtherFolder => "files.stale",
        Failure::Result(result) => match result {
            R::Completed { .. } => "files.completed",
            R::Interrupted => "files.interrupted",
            R::Cancelled => "files.cancelled",
            R::Changed => "files.sourceChanged",
            R::Unverifiable => "files.unverifiable",
            R::NeedsConfirmation if !upload => "files.restartDownload",
            R::NeedsConfirmation if done > 0 => "files.restartUpload",
            R::NeedsConfirmation => "files.exists",
            R::LengthMismatch { .. } => "files.lengthMismatch",
            R::Failed {
                effect: TransferEffect::Unknown,
                ..
            } => "files.unknownPending",
            R::Failed {
                effect: TransferEffect::PossiblyPartial,
                ..
            } => "files.partial",
            R::Failed { stage, .. } => match stage {
                TransferStage::Open => "files.transferOpen",
                TransferStage::Read => "files.transferRead",
                TransferStage::Write => "files.transferWrite",
                TransferStage::Flush | TransferStage::Close => "files.transferClose",
                TransferStage::Verify => "files.unverifiable",
            },
        },
    }
}

impl<D, I> Request<D, I> {
    pub fn context(&self) -> Context {
        match &self.action {
            Action::Remove(item) if item.kind == moke_domain::EntryKind::Directory => {
                Context::RemoveTree
            }
            Action::Remove(_) | Action::Trash(_) => Context::Remove,
            Action::Create { .. } => Context::Create,
            Action::Rename { .. } => Context::Rename,
            Action::Copy { .. } => Context::Copy,
            Action::Check(_) | Action::CheckAlias { .. } => Context::Attributes,
        }
    }

    /// The kernel retains the outcome by serial. Never resubmit the write to
    /// find out whether a generic server refusal meant a name collision.
    pub async fn remote_answer(
        &self,
        page: &moke_kernel::files::page::Page,
        result: &Result<Changed, FileError>,
    ) -> Answer {
        self.resolve(result, |dir, name, server| page.inspect(dir, name, server))
            .await
    }

    pub(super) async fn resolve<F>(
        &self,
        result: &Result<Changed, FileError>,
        inspect: impl FnOnce(moke_kernel::files::page::Directory, String, moke_ssh::HostKeys) -> F,
    ) -> Answer
    where
        F: std::future::Future<Output = Result<Option<moke_ssh::SftpAttrs>, FileError>>,
    {
        let target = match &self.action {
            Action::Rename { name, .. } | Action::Create { name, folder: true } => Some(name),
            _ => None,
        };
        if let (
            Some(name),
            Directory::Remote { directory, server },
            Err(FileError::Operation {
                error: SshError::Sftp { status: 4 },
            }),
        ) = (target, &self.directory, result)
            && matches!(
                inspect(directory.clone(), name.clone(), server.clone()).await,
                Ok(Some(_))
            )
        {
            return Answer::Refused("files.exists");
        }
        self.classify(result)
    }

    pub(super) fn classify(&self, result: &Result<Changed, FileError>) -> Answer {
        // File creation includes a snapshot after the exclusive open. A
        // failed metadata request does not prove that no file was created.
        if matches!(self.action, Action::Create { folder: false, .. })
            && matches!(result, Err(FileError::Operation { .. }))
        {
            return Answer::Uncertain {
                removed: 0,
                cause: "files.unknownPending",
            };
        }
        Answer::remote(self.context(), result)
    }
}
