// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Translate disk evidence into file panel replies without touching the disk.
use super::*;
use moke_app::files::{self, Answer, Context, Identity as Selected};

pub type Browser = crate::file_panel::Model;

impl Error {
    pub fn message(self, context: Context) -> &'static str {
        match self {
            Self::Changed if context == Context::Read => "files.fileChanged",
            Self::Changed => "files.stale",
            Self::Missing if context == Context::List => "files.folderMissing",
            Self::Missing => "files.itemMissing",
            Self::Disconnected => "files.diskDisconnected",
            Self::NotDirectory => "files.notDirectory",
            Self::Denied | Self::NotPermitted if context == Context::List => "files.localDenied",
            Self::Denied | Self::NotPermitted => "files.fileDenied",
            Self::ReadOnly => "files.readOnly",
            Self::Timeout | Self::Busy | Self::Unavailable => "files.locationTimeout",
            Self::Exists => "files.exists",
            Self::InUse => "files.inUse",
            Self::Full => "files.full",
            Self::Mount => "files.mountBoundary",
            Self::Unsupported => "files.unsupportedItem",
            Self::Offline => "files.notDownloaded",
            Self::Cancelled => "files.cancelled",
            Self::Invalid if matches!(context, Context::Rename | Context::Create) => {
                if cfg!(windows) {
                    "files.invalidWindowsName"
                } else {
                    "files.invalidName"
                }
            }
            Self::Invalid | Self::Io => match context {
                Context::List => "files.listRead",
                Context::Attributes => "files.attributesRead",
                Context::Create => "files.createFailed",
                Context::Rename => "files.renameFailed",
                Context::Remove | Context::RemoveTree => "files.deleteFailed",
                Context::Copy => "files.copyFailed",
                Context::Read | Context::Upload => "files.localRead",
                Context::Download => "files.localWrite",
            },
        }
    }
}

/// A refresh can prove loss of a previously listed volume. An unrelated
/// navigation has no such evidence, even for a path on the same drive.
pub fn listing(path: PathBuf, previous: Option<&Directory>) -> Operation {
    match previous {
        Some(dir) if dir.path() == path => Operation::Refresh(dir.clone()),
        _ => Operation::List(path),
    }
}

pub fn listed(update: Update) -> Option<files::Update<Directory, Selected<Item>>> {
    use files::Update as Panel;
    Some(match update {
        Update::Opened(directory) => Panel::Opened(files::Directory::Local {
            path: directory.path.clone(),
            writable: directory.identifiable(),
            directory,
        }),
        Update::Names(names) => {
            Panel::Names(names.into_iter().map(|n| (n.name.into(), n.kind)).collect())
        }
        Update::Details(details) => Panel::Details(
            details
                .into_iter()
                .map(|d| {
                    let details = d
                        .attributes
                        .map(|a| {
                            (
                                Selected::Local(a.item),
                                files::Detail {
                                    size: a.size,
                                    modified: a.modified,
                                    mode: a.mode,
                                    hidden: a.hidden,
                                    offline: a.offline,
                                    package: a.package,
                                    link_directory: a.link_directory,
                                },
                            )
                        })
                        .map_err(|e| e.message(Context::Attributes));
                    (d.name.into(), details)
                })
                .collect(),
        ),
        Update::Listed { watching } => Panel::Listed { watching },
        Update::Changed => Panel::Changed,
        Update::Finished { result, .. } => {
            Panel::Finished(result.map_err(|e| e.message(Context::List)))
        }
        _ => return None,
    })
}

impl Disk {
    /// A shell acknowledgement, or the loss of one, cannot prove a move.
    /// Loss of the entire parent gives no evidence about the selected leaf.
    pub async fn verify_trash(&self, item: Item) -> Result<Presence> {
        if !item.identifiable() {
            return Err(Error::Unsupported);
        }
        let mut request = self.start(Operation::VerifyTrash(item));
        let mut seen = None;
        while let Some(update) = request.next().await {
            match update {
                Update::Presence(p) if seen.is_none() => seen = Some(p),
                Update::Finished { result, .. } => {
                    result?;
                    return seen.ok_or(Error::Io);
                }
                _ => return Err(Error::Invalid),
            }
        }
        Err(Error::Cancelled)
    }
}

impl Request {
    /// Wait for the final result too. A cancellation or timeout discards queued bytes.
    pub async fn read(mut self) -> Result<files::Sample> {
        let mut bytes = None;
        while let Some(update) = self.next().await {
            match update {
                Update::Sample(data) if bytes.is_none() => bytes = Some(data),
                Update::Finished { result, .. } => {
                    result?;
                    return bytes.ok_or(Error::Io);
                }
                _ => return Err(Error::Invalid),
            }
        }
        Err(Error::Cancelled)
    }

    /// Keep the recovery path on both success and failure. A failed
    /// replacement may have written part of the original in place.
    pub fn change(&self, operation: &Operation, update: Update) -> Option<Answer> {
        let context = match operation {
            Operation::Check(_) | Operation::CheckAlias { .. } => Context::Attributes,
            Operation::Create { .. } => Context::Create,
            Operation::Rename { .. } => Context::Rename,
            Operation::Remove(_) => Context::Remove,
            Operation::Copy { .. } => Context::Copy,
            _ => return None,
        };
        let (result, removed) = match update {
            Update::Removed(n) => return Some(Answer::Removed(n)),
            Update::Copied(n) => return Some(Answer::Copied(n)),
            Update::Finished { result, removed } => (result, removed),
            _ => return None,
        };
        if matches!(operation, Operation::CheckAlias { .. }) {
            return Some(match result {
                Ok(()) => Answer::Alias(true),
                Err(Error::Missing) => Answer::Alias(false),
                Err(e) => Answer::Refused(e.message(context)),
            });
        }
        if let Some(path) = self.backup_path() {
            return Some(Answer::Retained {
                path,
                result: result.map_err(|e| e.message(context)),
            });
        }
        Some(match result {
            Ok(()) if matches!(operation, Operation::Check(_)) => Answer::Checked,
            Ok(()) => Answer::Done { removed },
            Err(error) => {
                let cause = error.message(context);
                if context != Context::Attributes
                    && matches!(error, Error::Timeout | Error::Unavailable | Error::Io)
                {
                    Answer::Uncertain { removed, cause }
                } else if removed > 0 {
                    Answer::Partial { removed, cause }
                } else {
                    Answer::Refused(cause)
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_errors_preserve_the_operation_and_the_evidence() {
        for error in [Error::Denied, Error::NotPermitted] {
            assert_eq!(error.message(Context::List), "files.localDenied");
            assert_eq!(error.message(Context::Read), "files.fileDenied");
        }
        assert_eq!(Error::ReadOnly.message(Context::Create), "files.readOnly");
        assert_eq!(
            Error::Disconnected.message(Context::List),
            "files.diskDisconnected"
        );
        assert_eq!(Error::Missing.message(Context::List), "files.folderMissing");
        assert_eq!(Error::Missing.message(Context::Read), "files.itemMissing");
        assert_eq!(Error::Busy.message(Context::List), "files.locationTimeout");
        assert_eq!(Error::Invalid.message(Context::Copy), "files.copyFailed");
        assert_eq!(Error::Offline.message(Context::Read), "files.notDownloaded");
    }
}
