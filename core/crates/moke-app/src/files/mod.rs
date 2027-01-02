// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! File panel workflows. The host owns the disk, connection and clock.
//! A native name is a key within one listed directory, never display text.
mod listing;
pub use listing::{Anchor, Attributes, Block, Detail, Entry, Key, Listing, Row, View};

#[cfg(test)]
mod tests;

mod browse;
pub use browse::{
    Binding, Browser, Directory, Event, Interaction, Link, Path, RefreshBlock, Scope, Update,
};

mod changes;
pub use changes::{
    Action, Answer, Batch, Change, Decision, Edit, Item, Outcome, Question, Request, RetainedCopy,
    Step,
};

mod remote;
pub use remote::{Identity, RemoteChange};

/// Object identity for renaming, deleting and reading a selected entry.
/// Overwriting also requires equality of the captured content version.
pub trait SameFile {
    fn same_file(&self, other: &Self) -> bool;
}

impl<I: SameFile> SameFile for Identity<I> {
    fn same_file(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(a), Self::Local(b)) => a.same_file(b),
            (Self::Remote(a), Self::Remote(b)) => {
                a.path == b.path && a.is_dir == b.is_dir && a.is_link == b.is_link
            }
            _ => false,
        }
    }
}

mod preview;
pub use preview::{Content, Copies, CopyAction, File, PreviewAction, Sample, Viewer};

mod jobs;
pub use jobs::folders;
pub use jobs::{
    Close, CloseState, Connection, Download, Jobs, Task, TransferEvent, Upload, Uploads,
};

mod failure;
pub use failure::{Context, Recovery, recovery, remote_error, transfer_code, transfer_error};
