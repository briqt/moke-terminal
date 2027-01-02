// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A configuration source supplies credentials bound to one authorization.
use super::*;
use moke_ssh::{known_hosts::KnownHosts, local::Identities};
use std::{fs::File, io, path::Path, pin::Pin};

pub type Pending<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
pub type Resolved = (Value, EffectiveTarget, ConfigLogin);

pub trait Source: Send + Sync {
    fn list<'a>(
        &'a self,
        saved: Vec<Stored<RestoreHost>>,
        out: &'a mut Value,
        listing: Listing<'a>,
    ) -> Pending<'a, ()>;
    fn resolve<'a>(
        &'a self,
        saved: Vec<Stored<RestoreHost>>,
        reference: &'a Value,
    ) -> Pending<'a, Resolved>;
}

#[derive(Clone, PartialEq)]
pub struct EntryRoute {
    revision: String,
    available: bool,
    pub represented_by: Option<String>,
}

/// Shared by the host list, the new-session menu, defaults and fresh lookups.
pub fn can_open(card: &Value) -> bool {
    card["mode"] == "native" || (card["mode"] == "local" && card["localSsh"] == true)
}

impl EntryRoute {
    pub fn from_card(card: &Value, represented_by: Option<String>) -> Result<Self> {
        Ok(Self {
            revision: card["revision"].as_str().ok_or("conflict")?.to_owned(),
            available: can_open(card),
            represented_by,
        })
    }
    pub fn check(&self, reference: &Value) -> Result<()> {
        if reference["revision"] != self.revision {
            return Err("conflict");
        }
        if !self.available {
            return Err("unsupported");
        }
        Ok(())
    }
}

pub struct Listing<'a>(pub(super) &'a Catalog);
impl Listing<'_> {
    pub fn chinese(&self) -> bool {
        self.0.chinese.load(Ordering::Relaxed)
    }
    pub fn changes(&self) -> watch::Sender<u64> {
        self.0.changes.clone()
    }
    pub fn publish(
        &self,
        groups: Groups,
        routes: Option<std::collections::HashMap<String, EntryRoute>>,
    ) {
        self.0.directory.send_if_modified(|d| {
            if d.configured == groups && d.config_routes == routes {
                return false;
            }
            d.configured = groups;
            d.config_routes = routes;
            true
        });
    }
}

pub fn represents(h: &RestoreHost) -> bool {
    supported(h) && h.host_protocol == RestoreHostProtocol::Ssh && !h.use_mosh
}

/// What the configuration says of one hop by its own name.
pub struct ConfigHop {
    pub identities: Identities,
    pub known_hosts: KnownHosts,
    /// Display paths for the user files at the start of the lookup order.
    pub user_host_files: Vec<String>,
    pub strict: &'static str,
    pub remember: bool,
}

pub trait Authorization: Send + Sync {
    /// Explicit identities absent at the same check that authorized the login.
    fn missing_keys(&self, jump: bool) -> &[String];
    fn login_text(&self, chinese: bool) -> moke_ssh::local::LoginText;
    fn valid(&self) -> bool;
    fn finish(&self);
    fn open_file(&self, jump: bool, path: &Path) -> io::Result<File>;
    fn recheck<'a>(&'a self, host: &'a ConfigHop, jump: Option<&'a ConfigHop>) -> Pending<'a, ()>;
}

/// A one-use terminal connector. A local client authenticates on its own PTY;
/// it does not authorize a second connection for files or management.
pub type Client = Box<dyn FnOnce(bool) -> Result<(String, moke_kernel::session::Connector)> + Send>;

/// A fresh instance for each open or restart. Never send options to the UI.
pub enum ConfigLogin {
    Native {
        host: Box<ConfigHop>,
        jump: Option<Box<ConfigHop>>,
        access: Box<dyn Authorization>,
    },
    Local(std::sync::Mutex<Option<Client>>),
}

/// Display a local path without letting control characters or direction
/// changes become part of a terminal prompt or a failure explanation.
pub(super) fn display_path(name: &str) -> String {
    let mut text = String::new();
    for c in name.chars() {
        if moke_ssh::local::unsafe_for_prompt(c) {
            text.extend(c.escape_unicode());
        } else {
            text.push(c);
        }
    }
    text
}

impl ConfigLogin {
    pub fn new(
        host: ConfigHop,
        jump: Option<ConfigHop>,
        access: impl Authorization + 'static,
    ) -> Self {
        Self::Native {
            host: Box::new(host),
            jump: jump.map(Box::new),
            access: Box::new(access),
        }
    }
    pub fn missing_key_notice(&self, jump: bool, chinese: bool) -> String {
        let Self::Native { access, .. } = self else {
            return String::new();
        };
        let label = if chinese {
            "未找到私钥 "
        } else {
            "Private key not found: "
        };
        access
            .missing_keys(jump)
            .iter()
            .map(|name| format!("{label}{}", display_path(name)))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn hop(&self, jump: bool) -> Option<&ConfigHop> {
        match self {
            Self::Native { jump: hop, .. } if jump => hop.as_deref(),
            Self::Native { host, .. } => Some(host),
            Self::Local(_) => None,
        }
    }
    pub(super) fn login_text(&self, chinese: bool) -> Option<moke_ssh::local::LoginText> {
        match self {
            Self::Native { access, .. } => Some(access.login_text(chinese)),
            Self::Local(_) => None,
        }
    }
    pub fn valid(&self) -> bool {
        match self {
            Self::Native { access, .. } => access.valid(),
            Self::Local(_) => true,
        }
    }
    pub(super) fn finish(&self) {
        if let Self::Native { access, .. } = self {
            access.finish();
        }
    }
    pub fn open_file(&self, jump: bool, path: &Path) -> io::Result<File> {
        match self {
            Self::Native { access, .. } => access.open_file(jump, path),
            Self::Local(_) => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }
    pub async fn recheck(&self) -> Result<()> {
        match self {
            Self::Native { host, jump, access } => access.recheck(host, jump.as_deref()).await,
            Self::Local(_) => Err("unsupported"),
        }
    }
}

impl Host {
    pub fn local_ssh(&self) -> bool {
        matches!(self.config.as_deref(), Some(ConfigLogin::Local(_)))
    }
}
