// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop sources and commands for the shared catalog.
use crate::catalog;
pub(crate) use crate::catalog::now;
pub use crate::catalog::{
    ConfigLogin, Directory, Host, HostWrite, InputText, KeyInput, Login, Prompt, Result, mosh_wait,
    sessions, upload,
};
use moke_domain::{EffectiveTarget, SshConfigContext, SshConfigDirectory, SshConfigFile, store::*};
use moke_kernel::Kernel;
use std::sync::{Arc, atomic::AtomicBool};
use tokio::sync::{Mutex, Semaphore};

mod answer;
mod commands;
mod config;
mod defaults;
pub mod editor;
mod import;
mod keys;
pub use answer::{CommandSecrets, split_secrets};
pub(crate) use defaults::listed_default;
pub use defaults::remote_default;
pub use import::ImportList;

pub struct Catalog {
    shared: Arc<catalog::Catalog>,
    config: Option<Arc<config::Source>>,
}

impl Catalog {
    pub fn open(kernel: &Kernel) -> Arc<Self> {
        Self::start(kernel, None)
    }
    /// An isolated profile is a complete replacement for the user and system roots.
    pub fn open_with_profile(kernel: &Kernel, test_home: Option<std::path::PathBuf>) -> Arc<Self> {
        Self::start(kernel, Some(Arc::new(config::Source::new(test_home))))
    }
    fn start(kernel: &Kernel, config: Option<Arc<config::Source>>) -> Arc<Self> {
        let agent = if config.as_ref().is_some_and(|source| source.isolated()) {
            crate::config::isolated_agent
        } else {
            || moke_ssh::Agent::System
        };
        let shared = catalog::Catalog::start(kernel, config.clone().map(|s| s as _), agent);
        Arc::new(Self { shared, config })
    }
    #[cfg(test)]
    pub(crate) fn watches(
        &self,
    ) -> (
        std::sync::Weak<crate::config::Changes>,
        std::sync::Weak<crate::config::Approved>,
    ) {
        self.config
            .as_ref()
            .unwrap()
            .watches
            .lock()
            .unwrap()
            .take()
            .unwrap()
    }
    pub(crate) fn shared(&self) -> Arc<catalog::Catalog> {
        self.shared.clone()
    }
}
impl catalog::CatalogOwner for Catalog {
    fn catalog(self: Arc<Self>) -> Arc<catalog::Catalog> {
        self.shared()
    }
}
impl std::ops::Deref for Catalog {
    type Target = catalog::Catalog;
    fn deref(&self) -> &Self::Target {
        &self.shared
    }
}

#[cfg(test)]
mod wipe_tests;
