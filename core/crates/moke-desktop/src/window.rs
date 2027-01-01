// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A saved window is a list of destinations. Nothing read here is a
//! command, a trust decision or a live connection handle.
mod plan;
mod record;
mod start;
use crate::remote::sessions::Link;
use moke_domain::{SessionRowInput, session_row};
pub use plan::{Plan, Source};
pub use record::{Fence, Recorder};
use serde_json::{Value, json};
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
    // Always canonical, referring to row indices rather than live sessions.
    splits: Option<Value>,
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

pub use crate::restore::{Attachment, Destination, Invalid, Remote, session_name};
use crate::restore::{number, required, text};
type Read<T> = Result<T, Invalid>;

impl Window {
    pub fn decode(bytes: &[u8]) -> Read<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(Invalid::Unsupported);
        }
        let doc: Value = serde_json::from_slice(bytes).map_err(|_| Invalid::Corrupt)?;
        let mut window = Self::read_rows(&doc)?;
        if let Some(groups) = doc.get("splits").filter(|v| !v.is_null()) {
            window.read_splits(groups)?;
        }
        Ok(window)
    }

    fn read_rows(doc: &Value) -> Read<Self> {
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
                (None, Some(host)) => (
                    Open::Host(Remote::decode(host, &open["remote"])?),
                    String::new(),
                ),
                _ => return Err(Invalid::Corrupt),
            };
            tabs.push(Pane { open, title, dir });
        }
        let active = doc["active"]
            .as_u64()
            .filter(|i| *i < tabs.len().max(1) as u64)
            .ok_or(Invalid::Corrupt)? as usize;
        Ok(Self {
            active,
            tabs,
            splits: None,
        })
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
        let mut document = json!({"v":1,"active":self.active,"tabs":tabs});
        if let Some(groups) = &self.splits {
            document["splits"] = groups.clone();
        }
        let bytes = serde_json::to_vec(&document).map_err(|_| Invalid::Corrupt)?;
        if bytes.len() > MAX_BYTES {
            return Err(Invalid::Unsupported);
        }
        Ok(bytes)
    }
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod grouped;
