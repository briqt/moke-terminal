// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A remote destination identifies a route and an optional attachment. Recheck both before use.
use crate::catalog::{Catalog, Host, Result as HostResult, sessions::Link};
use moke_domain::{
    TmuxIntent, TmuxSessionRef, TmuxWireServer, session_row_field, tmux_target_stamp,
    tmux_valid_ref,
};
use moke_ssh::HostKeys;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[derive(Clone, PartialEq)]
pub struct Remote {
    pub source: String,
    pub id: String,
    route: String,
    pub destination: Destination,
}

#[derive(Clone, PartialEq)]
pub enum Destination {
    Shell,
    Pending,
    Attached(Box<Attachment>),
}

#[derive(Clone, PartialEq)]
pub struct Attachment {
    pub session: TmuxSessionRef,
    pub keys: HostKeys,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    Corrupt,
    Unsupported,
}

type Read<T> = Result<T, Invalid>;
pub fn text(value: &Value) -> Read<&str> {
    value
        .as_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(Invalid::Corrupt)
}
pub fn required(value: &Value) -> Read<String> {
    let value = text(value)?;
    if value.is_empty() {
        return Err(Invalid::Corrupt);
    }
    Ok(value.into())
}
pub fn number(value: &Value) -> Read<i64> {
    value.as_i64().ok_or(Invalid::Corrupt)
}

fn route(host: &Host) -> String {
    let h = &host.card;
    let target = &host.target;
    let stamp = tmux_target_stamp(&target.host, target.jump.as_ref(), target.network.as_ref());
    let proof = json!([
        stamp,
        h["auth"],
        h["keyId"],
        h["tmux"],
        h["jump"]["auth"],
        h["jump"]["keyId"],
        h["route"]
    ]);
    format!("{:x}", Sha256::digest(proof.to_string()))
}

impl Remote {
    pub fn decode(host: &Value, remote: &Value) -> Read<Self> {
        let source = required(&host["source"])?;
        if !matches!(source.as_str(), "saved" | "config") {
            return Err(Invalid::Unsupported);
        }
        let destination = match text(&remote["mode"])? {
            "shell" => Destination::Shell,
            "pending" => Destination::Pending,
            "attached" => Destination::Attached(Box::new(Attachment::decode(remote)?)),
            _ => return Err(Invalid::Unsupported),
        };
        let route = required(&remote["route"])?;
        if route.len() != 64 || !route.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Invalid::Corrupt);
        }
        Ok(Self {
            source,
            id: required(&host["id"])?,
            route,
            destination,
        })
    }

    pub fn capture(link: &Link) -> Self {
        let host = &link.host;
        let destination = if !link.enabled || link.keep_shell() {
            Destination::Shell
        } else if link.pending() {
            Destination::Pending
        } else {
            let view = link.state();
            let bound = view
                .as_ref()
                .and_then(|v| v.current().or(v.last_binding.as_ref()))
                .map(|b| &b.session);
            let intended = match &link.intent {
                TmuxIntent::Open { target, .. } => Some(target),
                _ => None,
            };
            match (bound.or(intended), link.verified_keys()) {
                (Some(session), Some(keys)) if tmux_valid_ref(session) => {
                    Destination::Attached(Box::new(Attachment {
                        session: session.clone(),
                        keys: keys.clone(),
                    }))
                }
                _ => Destination::Pending,
            }
        };
        Self {
            source: host.card["source"].as_str().unwrap_or_default().into(),
            id: host.target.host.id.clone(),
            route: route(host),
            destination,
        }
    }

    pub fn matches(&self, host: &Host) -> bool {
        host.card["source"] == self.source
            && host.target.host.id == self.id
            && self.route == route(host)
            && (host.card["tmux"] == true || self.destination == Destination::Shell)
    }
    pub fn value(&self) -> Value {
        let mut remote = match &self.destination {
            Destination::Shell => json!({"mode":"shell"}),
            Destination::Pending => json!({"mode":"pending"}),
            Destination::Attached(a) => a.value(),
        };
        remote["route"] = self.route.clone().into();
        remote
    }
}

/// The name of a remote session, empty if only its number is known. A record from before names were
/// kept has none.
pub fn session_name(session: &TmuxSessionRef) -> &str {
    if session.name == session.id {
        ""
    } else {
        &session.name
    }
}

impl Attachment {
    fn value(&self) -> Value {
        let t = &self.session;
        let s = &t.server;
        // The name is for the user alone. It may change while the window is closed, so the session
        // is found again by its number and its age.
        json!({"mode":"attached","targetKey":self.keys.target,"jumpKey":self.keys.jump,
        "id":t.id,"name":session_name(t),"created":t.created,"server":{"pid":s.pid,"started":s.started,
        "path":s.socket_path,"boot":s.boot_id,"ticks":s.started_ticks,"device":s.socket_device,"inode":s.socket_inode}})
    }
    fn decode(remote: &Value) -> Read<Self> {
        let s = &remote["server"];
        let id = required(&remote["id"])?;
        let mut session = TmuxSessionRef {
            server: TmuxWireServer {
                pid: number(&s["pid"])?,
                started: number(&s["started"])?,
                socket_path: required(&s["path"])?,
                boot_id: required(&s["boot"])?,
                started_ticks: number(&s["ticks"])?,
                socket_device: number(&s["device"])?,
                socket_inode: number(&s["inode"])?,
            },
            // It is shown as it is, so it has to be fit for a row.
            name: session_row_field(remote["name"].as_str().unwrap_or_default()).to_owned(),
            id,
            created: number(&remote["created"])?,
        };
        if !tmux_valid_ref(&session) {
            session.name.clone_from(&session.id);
        }
        if !tmux_valid_ref(&session) {
            return Err(Invalid::Corrupt);
        }
        let jump = match &remote["jumpKey"] {
            Value::Null => None,
            value => Some(required(value)?),
        };
        Ok(Self {
            session,
            keys: HostKeys {
                target: required(&remote["targetKey"])?,
                jump,
            },
        })
    }
}

pub async fn listing(catalog: &Catalog, config: bool) -> Option<Value> {
    // Names are optional. A slow source must not block local sessions.
    tokio::time::timeout(
        std::time::Duration::from_secs(4),
        catalog.list_sources(config),
    )
    .await
    .ok()
    .and_then(HostResult::ok)
}

fn display_card(card: &Value) -> Value {
    let mut card = card.clone();
    if let Some(fields) = card.as_object_mut() {
        fields.remove("startupCommand");
    }
    card
}

impl Remote {
    pub fn display_card(&self, listing: &Value) -> Option<Value> {
        self.find(listing).ok().map(display_card)
    }

    fn find<'a>(&self, listing: &'a Value) -> HostResult<&'a Value> {
        let configured = self.source == "config";
        if configured && listing["configError"].is_string() {
            return Err("read");
        }
        let list = |name| listing[name].as_array();
        let entries = list(if configured { "config" } else { "hosts" }).ok_or("read")?;
        // A saved host can be listed instead of an entry.
        let behind = list("representedEntries").filter(|_| configured);
        let mut matched = entries
            .iter()
            .chain(behind.into_iter().flatten())
            .filter(|row| row["id"] == self.id && row["source"] == self.source);
        let card = matched.next().ok_or("missing")?;
        if matched.next().is_some() {
            return Err("conflict");
        }
        Ok(card)
    }

    /// A saved identity authorizes neither a new route nor the original
    /// startup command. Resolve and verify again even on first selection.
    pub async fn resolve(&self, catalog: &Catalog) -> HostResult<Host> {
        let listing = catalog.list_sources(self.source == "config").await?;
        let mut host = catalog.resolve(self.find(&listing)?).await?;
        if !self.matches(&host) {
            return Err("conflict");
        }
        if let Destination::Attached(target) = &self.destination
            && target.keys.jump.is_some() != host.target.jump.is_some()
        {
            return Err("conflict");
        }
        host.restoring = true;
        Ok(host)
    }
}

impl crate::catalog::sessions::Sessions {
    pub async fn restore(&self, host: Host, remote: &Remote) -> HostResult<Arc<Link>> {
        if !host.restoring || !remote.matches(&host) {
            return Err("conflict");
        }
        match &remote.destination {
            Destination::Pending => self.first(host).await,
            Destination::Shell => {
                self.register(host, TmuxIntent::None, None, None, true)
                    .await
            }
            Destination::Attached(a) => {
                if let Some(fresh) = self.fresh_if_changed(&host, &a.keys).await? {
                    return Ok(fresh);
                }
                self.register(
                    host,
                    TmuxIntent::Open {
                        target: a.session.clone(),
                        take_over: false,
                    },
                    Some(a.keys.clone()),
                    None,
                    false,
                )
                .await
            }
        }
    }
}
