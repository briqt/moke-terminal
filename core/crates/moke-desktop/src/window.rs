// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! A saved window is a list of destinations. Nothing read here is a
//! command, a trust decision or a live connection handle.
mod record;
mod start;
use crate::remote::{Host, sessions::Link};
use moke_domain::{
    SessionRowInput, TmuxIntent, TmuxSessionRef, TmuxWireServer, session_row, session_row_field,
    tmux_target_stamp, tmux_valid_ref,
};
use moke_ssh::HostKeys;
pub use record::{Fence, Recorder};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
pub use start::{Action, Initial};

/// Only platforms that can place a window supply an origin.
pub(crate) fn valid_bounds(v: &Value) -> bool {
    let coordinate = |key: &str| v[key].as_i64().is_some_and(|n| i32::try_from(n).is_ok());
    let placed = coordinate("x") && coordinate("y");
    v.is_null()
        || ((placed || (cfg!(target_os = "linux") && v.get("x").is_none() && v.get("y").is_none()))
            && v["maximized"].is_boolean()
            && ["width", "height"]
                .iter()
                .all(|k| coordinate(k) && v[*k].as_i64() > Some(0)))
}

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_TABS: usize = 256;

#[derive(Clone, Default, PartialEq)]
pub struct Window {
    pub active: usize,
    pub tabs: Vec<Pane>,
}

#[derive(Clone, PartialEq)]
pub struct Pane {
    pub open: Open,
    pub title: String,
    pub dir: String,
}

#[derive(Clone, PartialEq)]
pub enum Open {
    Shell(String),
    Host(Remote),
}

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
fn text(value: &Value) -> Read<&str> {
    value
        .as_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(Invalid::Corrupt)
}
fn required(value: &Value) -> Read<String> {
    let value = text(value)?;
    if value.is_empty() {
        return Err(Invalid::Corrupt);
    }
    Ok(value.into())
}
fn number(value: &Value) -> Read<i64> {
    value.as_i64().ok_or(Invalid::Corrupt)
}

impl Window {
    pub fn decode(bytes: &[u8]) -> Read<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(Invalid::Unsupported);
        }
        let doc: Value = serde_json::from_slice(bytes).map_err(|_| Invalid::Corrupt)?;
        if number(&doc["v"])? != 1 {
            return Err(Invalid::Unsupported);
        }
        let rows = doc["tabs"].as_array().ok_or(Invalid::Corrupt)?;
        if rows.len() > MAX_TABS {
            return Err(Invalid::Unsupported);
        }
        let mut tabs = Vec::with_capacity(rows.len());
        for row in rows {
            if row["root"].get("pane").is_none()
                || row["pinned"] == true
                || !row["zoom"].is_null()
                || row["focus"] != 0
            {
                return Err(Invalid::Unsupported);
            }
            let pane = &row["root"]["pane"];
            let open = &pane["open"];
            let title = moke_kernel::session::display_label(text(&pane["title"])?);
            let (open, dir) = match (open.get("shell"), open.get("host")) {
                (Some(id), None) => (Open::Shell(required(id)?), text(&pane["dir"])?.to_owned()),
                (None, Some(host)) => {
                    let source = required(&host["source"])?;
                    if !matches!(source.as_str(), "saved" | "config") {
                        return Err(Invalid::Unsupported);
                    }
                    let remote = &open["remote"];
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
                    (
                        Open::Host(Remote {
                            source,
                            id: required(&host["id"])?,
                            route,
                            destination,
                        }),
                        String::new(),
                    )
                }
                _ => return Err(Invalid::Corrupt),
            };
            tabs.push(Pane { open, title, dir });
        }
        let active = doc["active"]
            .as_u64()
            .filter(|i| *i < tabs.len().max(1) as u64)
            .ok_or(Invalid::Corrupt)? as usize;
        Ok(Self { active, tabs })
    }
    pub fn encode(&self) -> Read<Vec<u8>> {
        if self.tabs.len() > MAX_TABS {
            return Err(Invalid::Unsupported);
        }
        let tabs = self.tabs.iter().map(|p| {
            let open = match &p.open {
                Open::Shell(id) => json!({"shell":id}),
                Open::Host(h) => json!({"host":{"source":h.source,"id":h.id},"remote":h.value()}),
            };
            json!({"pinned":false,"zoom":null,"focus":0,"root":{"pane":{"open":open,"title":p.title,"dir":p.dir}}})
        }).collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&json!({"v":1,"active":self.active,"tabs":tabs}))
            .map_err(|_| Invalid::Corrupt)?;
        if bytes.len() > MAX_BYTES {
            return Err(Invalid::Unsupported);
        }
        Ok(bytes)
    }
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

impl Pane {
    /// The name of the remote session it was in, empty if there was none or it isn't known.
    pub fn session_name(&self) -> &str {
        match &self.open {
            Open::Host(Remote {
                destination: Destination::Attached(attached),
                ..
            }) => session_name(&attached.session),
            _ => "",
        }
    }

    /// What a row is titled before its host is connected again. Empty if nothing names it.
    pub fn label(&self, card: Option<&Value>) -> String {
        let field = |key: &str| card.and_then(|c| c[key].as_str()).unwrap_or_default();
        let named = SessionRowInput {
            custom: &self.title,
            remote_session: self.session_name(),
            label: field("name"),
            address: field("address"),
            ..Default::default()
        };
        session_row(named).title
    }
}

impl Remote {
    pub fn capture(link: &Link) -> Self {
        let host = &link.host;
        let destination = if !link.enabled || link.plain_shell() {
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
    fn value(&self) -> Value {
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

#[cfg(test)]
mod tests;
