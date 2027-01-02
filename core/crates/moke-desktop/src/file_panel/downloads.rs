// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Transfer rows retain the original grant. A completed replacement may
//! have been published beside the selected file. Keep its actual location
//! until the row disappears, across panel replays and focus changes.
use super::*;
use crate::disk::grant::Grant;
use moke_domain::CheckpointState as State;
use moke_kernel::files::queue::Row;
use std::sync::{Mutex, OnceLock};

type Cleanup = Box<dyn Fn(Grant) + Send + Sync>;

#[derive(Default)]
pub(crate) struct Downloads {
    cleanup: OnceLock<Cleanup>,
    saved: Mutex<HashMap<String, PathBuf>>,
    // Once an original file may have been written, stopping must leave a
    // failed task and the complete recovery file, even across shutdown.
    #[cfg(windows)]
    pub(super) writing: Mutex<std::collections::HashSet<String>>,
    #[cfg(windows)]
    pub(super) failures: Mutex<HashMap<String, serde_json::Value>>,
}

impl Downloads {
    pub(crate) fn start(&self, cleanup: impl Fn(Grant) + Send + Sync + 'static) {
        let _ = self.cleanup.set(Box::new(cleanup));
    }
    pub(crate) fn release(&self, row: &Row) -> bool {
        if row.upload || row.state == State::Done {
            return false;
        }
        let Ok(file) = Grant::decode(&row.uri) else {
            return false;
        };
        if !file.staged() {
            return false;
        }
        let Some(cleanup) = self.cleanup.get() else {
            return false;
        };
        cleanup(file);
        true
    }
    pub(crate) fn published(&self, id: &str, path: PathBuf) {
        self.saved.lock().unwrap().insert(id.into(), path);
    }
    pub(super) fn forget(&self, id: &str) {
        self.saved.lock().unwrap().remove(id);
        #[cfg(windows)]
        self.failures.lock().unwrap().remove(id);
    }
    pub(super) fn path(&self, task: &Task) -> Option<PathBuf> {
        if task.upload {
            return None;
        }
        if let Some(path) = self.saved.lock().unwrap().get(&task.id) {
            return Some(path.clone());
        }
        Grant::decode(&task.destination).ok().map(|g| g.path())
    }
}

impl Application {
    pub(super) fn download_row(&self, id: &str) -> Option<Row> {
        self.status()
            .ok()?
            .snapshot
            .rows
            .into_iter()
            .find(|r| !r.upload && r.id == id)
    }
    pub(super) fn download_question(&self, id: &str, question: Question) -> Question {
        if matches!(question, Question::Restart { upload: false })
            && let Some(row) = self.download_row(id)
            && let Ok(file) = Grant::decode(&row.uri).or_else(|_| Grant::decode(&row.tree))
            && file.replaces()
            && let Some(name) = file.path().file_name()
        {
            return Question::ReplaceDownload { name: name.into() };
        }
        question
    }
    /// Only release the previous file after the queue accepted a new
    /// attempt and stopped referring to that grant.
    pub(super) fn restarted(&self, old: &Row) {
        if self.download_row(&old.id).is_some_and(|r| r.uri != old.uri) {
            self.downloads.release(old);
        }
    }
    pub(super) fn cancelled(&self, task: &str) {
        if let Ok(status) = self.status()
            && !status.draining.contains(task)
            && let Some(row) = status
                .snapshot
                .rows
                .iter()
                .find(|r| r.id == task && r.state == State::Cancelled)
        {
            self.downloads.release(row);
        }
    }
}
