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
    native: bool,
    pub represented_by: Option<String>,
}

impl EntryRoute {
    pub fn from_card(card: &Value, represented_by: Option<String>) -> Result<Self> {
        Ok(Self {
            revision: card["revision"].as_str().ok_or("conflict")?.to_owned(),
            native: card["mode"] == "native",
            represented_by,
        })
    }
    pub fn check(&self, reference: &Value) -> Result<()> {
        if reference["revision"] != self.revision {
            return Err("conflict");
        }
        if !self.native {
            return Err("unsupported");
        }
        Ok(())
    }
}

pub struct Listing<'a>(pub(super) &'a Catalog);
impl Listing<'_> {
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
    pub strict: &'static str,
    pub remember: bool,
}

pub trait Authorization: Send + Sync {
    fn login_text(&self, chinese: bool) -> moke_ssh::local::LoginText;
    fn valid(&self) -> bool;
    fn finish(&self);
    fn open_file(&self, jump: bool, path: &Path) -> io::Result<File>;
    fn recheck<'a>(&'a self, host: &'a ConfigHop, jump: Option<&'a ConfigHop>) -> Pending<'a, ()>;
}

/// A fresh instance for each open or restart. Never send options to the UI.
pub struct ConfigLogin {
    host: ConfigHop,
    jump: Option<ConfigHop>,
    access: Box<dyn Authorization>,
}
impl ConfigLogin {
    pub fn new(
        host: ConfigHop,
        jump: Option<ConfigHop>,
        access: impl Authorization + 'static,
    ) -> Self {
        Self {
            host,
            jump,
            access: Box::new(access),
        }
    }
    pub fn hop(&self, jump: bool) -> Option<&ConfigHop> {
        if jump {
            self.jump.as_ref()
        } else {
            Some(&self.host)
        }
    }

    pub(super) fn login_text(&self, chinese: bool) -> moke_ssh::local::LoginText {
        self.access.login_text(chinese)
    }
    pub fn valid(&self) -> bool {
        self.access.valid()
    }
    pub(super) fn finish(&self) {
        self.access.finish()
    }
    pub fn open_file(&self, jump: bool, path: &Path) -> io::Result<File> {
        self.access.open_file(jump, path)
    }
    pub async fn recheck(&self) -> Result<()> {
        self.access.recheck(&self.host, self.jump.as_ref()).await
    }
}
