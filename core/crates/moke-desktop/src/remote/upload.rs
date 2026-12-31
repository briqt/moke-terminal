// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop file selection and local sources for remote uploads.
use crate::catalog::upload;
use moke_kernel::{
    Kernel,
    files::{attach::LocalPaths, local::Lane},
};
use std::{any::Any, sync::Arc};
pub use upload::{Goal, Item, Report, Tell, destination};

/// What to send, and what has to stay until it was sent.
#[derive(Clone, Default)]
pub struct Batch {
    pub items: Vec<Item>,
    /// Such as a temporary picture, deleted with the last owner.
    pub keep: Option<Arc<dyn Any + Send + Sync>>,
}

impl Batch {
    /// What `paths` are now. Reads the disk, so it belongs on a worker. A
    /// folder refuses the whole selection: nothing is left out silently.
    pub fn of(paths: &[String]) -> Result<Self, &'static str> {
        let mut items = Vec::new();
        for path in paths {
            let info = std::fs::metadata(path).map_err(|_| "source")?;
            if info.is_dir() {
                return Err("folder");
            }
            if !info.is_file() {
                return Err("source");
            }
            let name = std::path::Path::new(path).file_name();
            items.push(Item {
                path: path.clone(),
                name: name.ok_or("source")?.to_string_lossy().into_owned(),
                size: info.len(),
            });
        }
        Ok(Self { items, keep: None })
    }
}

impl From<Batch> for upload::Batch {
    fn from(batch: Batch) -> Self {
        Self {
            items: batch.items,
            keep: batch.keep,
        }
    }
}

fn local(lane: Lane) -> LocalPaths {
    LocalPaths { lane }
}

#[derive(Clone)]
pub struct Uploads(upload::Uploads);

impl std::ops::Deref for Uploads {
    type Target = upload::Uploads;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Uploads {
    pub fn new(kernel: &Kernel, tell: Tell) -> Self {
        Self(upload::Uploads::new(kernel, tell, local))
    }
    pub fn for_target(
        desktop: &crate::control::Desktop,
        target: &moke_domain::EffectiveTarget,
        tell: Tell,
    ) -> Self {
        Self(upload::Uploads::for_target(
            desktop,
            &desktop.catalog,
            target,
            tell,
            local,
        ))
    }
    /// Shows the files first. They can be large or the wrong ones.
    /// `read` looks them up on a worker, and is told whether anybody still
    /// waits for it.
    pub fn ask(
        &self,
        read: impl FnOnce(&dyn Fn() -> bool) -> Result<Batch, &'static str> + Send + 'static,
    ) -> Result<(), &'static str> {
        self.0.ask(move |wanted| read(wanted).map(Into::into))
    }

    /// Sends at once, for a picture: pasting it was the decision.
    pub fn send(
        &self,
        read: impl FnOnce(&dyn Fn() -> bool) -> Result<Batch, &'static str> + Send + 'static,
        goal: Goal,
    ) -> Result<(), &'static str> {
        self.0
            .send(move |wanted| read(wanted).map(Into::into), goal)
    }

    pub async fn finish(all: &[Self]) {
        upload::Uploads::finish(all.iter().map(|view| &view.0)).await
    }
}

#[cfg(test)]
mod tests;
