// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::catalog::{Catalog, Result};
use std::sync::Arc;

pub struct Initial {
    pub pane: Pane,
    pub card: Option<Value>,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Start,
    OnSelect,
    Manual,
}

impl Window {
    /// Build the entire list without connecting to any of its destinations.
    pub async fn startup(self, catalog: &Catalog) -> Vec<Initial> {
        let listing = if self.tabs.iter().any(|p| matches!(p.open, Open::Host(_))) {
            let config = self
                .tabs
                .iter()
                .any(|p| matches!(&p.open, Open::Host(h) if h.source == "config"));
            // Names are optional. A slow source must not block local sessions.
            tokio::time::timeout(
                std::time::Duration::from_secs(4),
                catalog.list_sources(config),
            )
            .await
            .ok()
            .and_then(Result::ok)
        } else {
            None
        };
        self.tabs
            .into_iter()
            .enumerate()
            .map(|(index, pane)| {
                let (card, action) = match &pane.open {
                    Open::Shell(id) => (
                        None,
                        if id.starts_with("manual:") {
                            Action::Manual
                        } else {
                            Action::Start
                        },
                    ),
                    Open::Host(h) => (
                        listing
                            .as_ref()
                            .and_then(|l| h.find(l).ok())
                            .map(display_card),
                        if index == self.active {
                            Action::Start
                        } else {
                            Action::OnSelect
                        },
                    ),
                };
                Initial { pane, card, action }
            })
            .collect()
    }

    pub fn ordered(active: u64, rows: impl IntoIterator<Item = (u64, Pane)>) -> Self {
        let mut window = Self::default();
        for (id, pane) in rows {
            if active == id {
                window.active = window.tabs.len();
            }
            window.tabs.push(pane);
        }
        window
    }
}

impl Pane {
    pub fn snapshot(
        previous: Option<&Self>,
        link: Option<&Link>,
        shell: Option<&str>,
        title: &str,
        dir: &str,
    ) -> Option<Self> {
        let open = match (link, previous) {
            (Some(link), _) => Open::Host(Remote::capture(link)),
            (None, Some(old)) => old.open.clone(),
            _ => Open::Shell(shell.filter(|s| !s.is_empty())?.to_owned()),
        };
        let dir = if matches!(open, Open::Shell(_)) && !dir.chars().any(char::is_control) {
            dir.into()
        } else {
            String::new()
        };
        Some(Self {
            open,
            title: title.into(),
            dir,
        })
    }
}

fn display_card(card: &Value) -> Value {
    let mut card = card.clone();
    if let Some(fields) = card.as_object_mut() {
        fields.remove("startupCommand");
    }
    card
}

impl Remote {
    fn find<'a>(&self, listing: &'a Value) -> Result<&'a Value> {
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
    pub async fn resolve(&self, catalog: &Catalog) -> Result<Host> {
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

impl crate::remote::sessions::Sessions {
    pub async fn restore(&self, host: Host, remote: &Remote) -> Result<Arc<Link>> {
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
