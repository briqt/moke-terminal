// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! What an open connection can still say about its destination.
use super::*;

impl Directory {
    pub(super) fn pin_revision(&self, key: &str) -> u64 {
        self.pin_edits.get(key).copied().unwrap_or_default()
    }

    // Resolve the effective hops just as a fresh read does. No credentials
    // are needed to compare a connection against the last successful listing.
    fn saved_route(&self, host: &Host) -> Result<Option<&Saved>> {
        use moke_domain::{
            CatalogState::{Loading, Ready},
            RouteDecision, resolve_host_route,
        };
        let id = &host.target.host.id;
        let Some(saved) = self.saved.get(id) else {
            return if self.saved_loaded {
                Err("missing")
            } else {
                Ok(None)
            };
        };
        let mut profiles = vec![saved.group.1.clone()];
        let jump = self.saved.get(&profiles[0].jump_id);
        if let Some(jump) = jump {
            profiles.push(jump.group.1.clone());
        }
        let target = match resolve_host_route(
            id,
            Ready,
            &profiles,
            if self.networks.is_some() {
                Ready
            } else {
                Loading
            },
            self.networks.as_deref().unwrap_or_default(),
            if self.keys.is_some() { Ready } else { Loading },
            self.keys.as_deref().unwrap_or_default(),
        ) {
            RouteDecision::Ready { target } => target,
            RouteDecision::Loading | RouteDecision::Unreadable { .. } => return Ok(None),
            _ => return Err("conflict"),
        };
        let epoch = target
            .network
            .as_ref()
            .and_then(|n| self.epochs.get(&n.id))
            .copied()
            .unwrap_or_default();
        if !host.matches_route(&target, epoch, Some(saved.auth), jump.map(|j| j.auth)) {
            return Err("conflict");
        }
        Ok(Some(saved))
    }

    pub fn changed(&self, host: &Host) -> bool {
        if host.config.is_some() {
            return self.group(&host.target.host).1
                || host.target.jump.as_ref().is_some_and(|j| self.group(j).1);
        }
        self.saved_route(host).is_err()
    }

    pub(super) fn problem(&self, host: &Host) -> Option<&'static str> {
        if host.config.is_some() {
            let routes = self.config_routes.as_ref()?;
            let Some(entry) = routes.get(&host.target.host.id) else {
                return Some("missing");
            };
            return entry.check(&host.card).err().map(|_| "conflict");
        }
        self.saved_route(host)
            .and_then(|saved| match saved {
                Some(s) => host.check_launch(&s.launch),
                None => Ok(()),
            })
            .err()
    }

    // A saved representative supplies the sidebar label, but cannot redirect
    // a connection made through a configuration entry.
    fn show_endpoint(&self, host: &Host) -> bool {
        let original = &host.target.host;
        let current = if host.config.is_some() {
            let Some(routes) = &self.config_routes else {
                return false;
            };
            let Some(entry) = routes.get(&original.id) else {
                return true;
            };
            entry
                .represented_by
                .as_ref()
                .and_then(|id| self.saved.get(id))
                .map(|s| &s.group)
                .or_else(|| self.configured.get(&original.id))
        } else {
            if !self.saved_loaded {
                return false;
            }
            self.saved.get(&original.id).map(|s| &s.group)
        };
        current.is_none_or(|(_, h)| h.endpoint != original.endpoint)
    }
}

impl Host {
    fn endpoint_label(&self) -> String {
        let hop = &self.target.host;
        let e = &hop.endpoint;
        let mut label = if hop.telnet {
            String::new()
        } else {
            format!("{}@", e.username)
        };
        if e.address.contains(':') && !e.address.starts_with('[') {
            label.push_str(&format!("[{}]", e.address));
        } else {
            label.push_str(&e.address);
        }
        if e.port != if hop.telnet { 23 } else { 22 } {
            label.push_str(&format!(":{}", e.port));
        }
        label
    }
}

impl Login {
    fn alternative(&self, reason: &str, link: Option<&sessions::Link>) -> Option<&'static str> {
        match reason {
            "remoteUnsupported"
                if link.is_some_and(|l| {
                    l.enabled
                        && !l.changed()
                        && l.verified_keys()
                            .is_some_and(|keys| keys.complete(self.host.target.jump.is_some()))
                }) =>
            {
                Some("shell")
            }
            "moshMissing" | "moshNoReply" if self.host.uses_mosh() => Some("ssh"),
            _ => None,
        }
    }

    pub fn describe_connection(&self, row: &mut Value, link: Option<&sessions::Link>, ended: bool) {
        {
            let directory = self.catalog.directory.borrow();
            if directory.show_endpoint(&self.host) {
                row["endpoint"] = self.host.endpoint_label().into();
            }
            if ended && let Some(reason) = directory.problem(&self.host) {
                row["reason"] = reason.into();
                row["jump"] = false.into();
                row["failureDetail"] = Value::Null;
                return;
            }
        }
        if let Some((old, new)) = self.change() {
            row["oldFingerprint"] = old.into();
            row["newFingerprint"] = new.into();
        } else if ended {
            if row["reason"] == "changed"
                && let Some(reason) = self.retired_key()
            {
                row["reason"] = reason.into();
                row["failureDetail"] = Value::Null;
                row["jump"] = false.into();
            } else if let Some(other) = self.alternative(row["reason"].as_str().unwrap_or(""), link)
            {
                row["alternative"] = other.into();
            }
        }
    }
}

/// A fallback is an explicit choice tied to the failed attempt. A normal
/// restart must never silently change the kind of connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Retry {
    #[default]
    Usual,
    Ssh,
    Shell,
}

impl Retry {
    pub fn requested(
        args: &Value,
        login: Option<&Login>,
        link: Option<&sessions::Link>,
        reason: &str,
    ) -> Result<Self> {
        let (intent, name) = match (args["useShell"] == true, args["useSsh"] == true) {
            (false, false) => return Ok(Self::Usual),
            (true, false) => (Self::Shell, "shell"),
            (false, true) => (Self::Ssh, "ssh"),
            (true, true) => return Err("invalid"),
        };
        let login = login.ok_or("stale")?;
        if args["attempt"] != login.attempt || login.alternative(reason, link) != Some(name) {
            return Err("stale");
        }
        Ok(intent)
    }

    pub fn plain_reason(self) -> Option<&'static str> {
        (self == Self::Shell).then_some("remoteUnsupported")
    }
}
