// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Remote lists are independent of the grouping, order and visibility of open terminals.
//! These projections never grant authority to act on a cached observation.

use crate::{
    ListingState, RemoteCatalog, TmuxIntent, TmuxScope, TmuxSessionRef, TmuxWireServer,
    tmux_machine::{TmuxPhase, TmuxUnknownReason},
};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct RemoteRow {
    pub id: String,
    pub name: String,
    pub created: i64,
    pub clients: i32,
}

#[derive(Clone, Debug)]
pub struct RemoteConnection {
    pub scope: TmuxScope,
    pub host: String,
    pub persistent: bool,
    pub telnet: bool,
    pub alive: bool,
    pub ready: bool,
    pub read_at: i64,
    pub phase: TmuxPhase,
    pub target_changed: bool,
    pub ended: bool,
    pub attached: Option<TmuxSessionRef>,
    pub intent: TmuxIntent,
    pub verified: bool,
    pub reason: Option<TmuxUnknownReason>,
    pub previously_attached: bool,
    pub server: Option<TmuxWireServer>,
    /// None before the first observation, retained through a failed read.
    pub rows: Option<Vec<RemoteRow>>,
    pub can_create: bool,
    pub can_refresh: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteStatus {
    Checking,
    List,
    Empty,
    AllOpen,
    Failed,
    NotInstalled,
    Disconnected,
    TargetChanged,
    Unsupported,
    ReconnectRequired,
}

#[derive(Debug)]
pub struct RemoteSection {
    pub anchor: String,
    pub source: Option<String>,
    pub status: RemoteStatus,
    /// Indices in the source snapshot, in server order. None means the count is unknown.
    pub unopened: Option<Vec<u32>>,
    pub can_create: bool,
    pub can_retry: bool,
}

#[derive(Debug)]
pub struct RemotePlace {
    pub here: bool,
    pub front: bool,
    pub elsewhere: i32,
}

impl RemoteConnection {
    fn eligible(&self) -> bool {
        !self.telnet && (self.persistent || self.attached.is_some())
    }

    fn live(&self) -> bool {
        self.alive && self.ready && !self.telnet
    }

    fn on_target(&self) -> bool {
        !self.target_changed
    }

    fn same_place(&self, other: &Self) -> bool {
        self.host == other.host
            && self.scope.target_stamp == other.scope.target_stamp
            && self.scope.network_epoch == other.scope.network_epoch
    }

    fn reaches(&self, other: &Self) -> bool {
        self.scope == other.scope
            || (self.on_target() && other.on_target() && self.same_place(other))
    }

    fn status(&self) -> RemoteStatus {
        match self.reason {
            Some(TmuxUnknownReason::Unsupported) => RemoteStatus::Unsupported,
            Some(TmuxUnknownReason::ReconnectRequired) => RemoteStatus::ReconnectRequired,
            _ => remote_list_status(self.phase, self.rows.as_ref().map(Vec::is_empty)),
        }
    }

    fn priority(&self, front: Option<&str>) -> (u8, bool, i64) {
        let quality = match self.status() {
            RemoteStatus::List | RemoteStatus::Empty if self.verified => 2,
            RemoteStatus::List | RemoteStatus::Empty | RemoteStatus::Checking => 1,
            _ => 0,
        };
        (
            quality,
            Some(self.scope.connection_id.as_str()) == front,
            self.read_at,
        )
    }

    fn occupies(&self, server: &TmuxWireServer, row: &RemoteRow) -> bool {
        let matches =
            |r: &TmuxSessionRef| &r.server == server && r.id == row.id && r.created == row.created;
        if let Some(current) = &self.attached {
            return matches(current);
        }
        if self.rows.is_some() || self.ended || !self.on_target() {
            return false;
        }
        // Restore has no object identity yet. Its name only reserves a row
        // for display and never authorizes selection or management.
        match &self.intent {
            TmuxIntent::None => false,
            TmuxIntent::Open { target, .. } => matches(target),
            TmuxIntent::Restore { name, socket_path } => {
                name == &row.name
                    && socket_path
                        .as_ref()
                        .is_none_or(|path| path == &server.socket_path)
            }
        }
    }

    fn place(&self, all: &[Self], row: &RemoteRow, front: Option<&str>) -> RemotePlace {
        let mut place = RemotePlace {
            here: false,
            front: false,
            elsewhere: row.clients.max(0),
        };
        for other in all {
            if other.alive
                && self.reaches(other)
                && self
                    .server
                    .as_ref()
                    .is_some_and(|server| other.occupies(server, row))
            {
                place.here = true;
                place.front |= Some(other.scope.connection_id.as_str()) == front;
                if other.attached.is_some() && place.elsewhere > 0 {
                    place.elsewhere -= 1;
                }
            }
        }
        place
    }
}

/// The picker and management list show all rows, including those already open.
pub fn remote_places(
    all: &[RemoteConnection],
    source: &str,
    front: Option<&str>,
) -> Vec<RemotePlace> {
    let Some(from) = all.iter().find(|c| c.scope.connection_id == source) else {
        return vec![];
    };
    from.rows
        .iter()
        .flatten()
        .map(|row| from.place(all, row, front))
        .collect()
}

pub fn remote_list_status(phase: TmuxPhase, empty: Option<bool>) -> RemoteStatus {
    match (phase, empty) {
        (TmuxPhase::NotInstalled, _) => RemoteStatus::NotInstalled,
        (TmuxPhase::Error, _) => RemoteStatus::Failed,
        (_, None) => RemoteStatus::Checking,
        (_, Some(true)) => RemoteStatus::Empty,
        (_, Some(false)) => RemoteStatus::List,
    }
}

fn section(
    all: &[RemoteConnection],
    anchor: &RemoteConnection,
    source: Option<&RemoteConnection>,
) -> RemoteSection {
    let mut result = RemoteSection {
        anchor: anchor.scope.connection_id.clone(),
        source: None,
        status: RemoteStatus::Disconnected,
        unopened: None,
        can_create: false,
        can_retry: false,
    };
    if let Some(c) = source {
        result.source = Some(c.scope.connection_id.clone());
        result.status = c.status();
        if !matches!(
            result.status,
            RemoteStatus::NotInstalled | RemoteStatus::Checking
        ) {
            result.can_create = c.can_create
                && !matches!(
                    result.status,
                    RemoteStatus::Unsupported | RemoteStatus::ReconnectRequired
                );
            result.can_retry = result.status == RemoteStatus::Failed && c.can_refresh;
            if let Some(rows) = &c.rows {
                let unopened: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| !c.place(all, row, None).here)
                    .map(|(i, _)| i as u32)
                    .collect();
                if result.status == RemoteStatus::List && unopened.is_empty() {
                    result.status = RemoteStatus::AllOpen;
                }
                result.unopened = Some(unopened);
            }
        }
    } else if !anchor.on_target() {
        result.status = RemoteStatus::TargetChanged;
    } else if anchor.alive && !anchor.ready {
        result.status = RemoteStatus::Checking;
    }
    result
}

/// With a terminal in front, keep its section even when no connection can answer.
/// Otherwise offer one management entry per live host, in connection order.
pub fn remote_sections(all: &[RemoteConnection], front: Option<&str>) -> Vec<RemoteSection> {
    if let Some(id) = front {
        let Some(anchor) = all
            .iter()
            .find(|c| c.scope.connection_id == id && c.eligible())
        else {
            return vec![];
        };
        let source = all
            .iter()
            .filter(|c| c.live() && c.on_target() && anchor.same_place(c))
            .max_by_key(|c| c.priority(front));
        return vec![section(all, anchor, source)];
    }
    let mut seen = HashSet::new();
    let live = all.iter().filter(|c| c.eligible() && c.live());
    live.clone()
        .filter(|c| seen.insert(&c.host))
        .map(|anchor| {
            let source = all
                .iter()
                .filter(|c| {
                    c.live()
                        && c.on_target()
                        && c.host == anchor.host
                        && (c.eligible() || anchor.same_place(c))
                })
                .max_by_key(|c| c.priority(front));
            section(all, anchor, source)
        })
        .collect()
}

/// The first observation can precede attachment. Check these peers once on
/// opening a list, without changing what their last snapshot actually says.
pub fn remote_peers_to_refresh(all: &[RemoteConnection], source: &str) -> Vec<String> {
    let Some(from) = all.iter().find(|c| c.scope.connection_id == source) else {
        return vec![];
    };
    all.iter()
        .filter(|c| {
            c.scope.connection_id != source
                && c.live()
                && from.reaches(c)
                && c.intent != TmuxIntent::None
                && c.rows.is_some()
                && !c.previously_attached
                && !c.ended
        })
        .map(|c| c.scope.connection_id.clone())
        .collect()
}

/// Opaque for the lifetime of this process. Never used to authorize an operation.
pub fn tmux_listing_key(server: &TmuxWireServer, id: &str, created: i64) -> String {
    format!("tmux:{server:?}:{id:?}:{created}")
}
pub fn tmux_catalog(c: &RemoteConnection) -> RemoteCatalog {
    use ListingState::*;
    let state = if !c.alive || c.target_changed {
        Offline
    } else if !c.ready {
        Connecting
    } else {
        match c.status() {
            RemoteStatus::List | RemoteStatus::Empty if c.verified => Known,
            RemoteStatus::Checking => Checking,
            RemoteStatus::NotInstalled => NotInstalled,
            _ => Unreadable,
        }
    };
    let keys = c
        .server
        .as_ref()
        .map(|server| {
            c.rows
                .iter()
                .flatten()
                .map(|r| tmux_listing_key(server, &r.id, r.created))
                .collect()
        })
        .unwrap_or_default();
    RemoteCatalog {
        state,
        read_at: c.read_at,
        keys,
    }
}
