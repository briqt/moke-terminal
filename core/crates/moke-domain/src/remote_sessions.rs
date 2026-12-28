// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Translate observations into opaque object keys and a list of possible sources.
//! These projections never grant authority to act on a cached observation.

use crate::{
    ListingState, RemoteCatalog, TmuxIntent, TmuxScope, TmuxSessionRef, TmuxWireServer,
    tmux_machine::TmuxPhase,
};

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
    pub previously_attached: bool,
    pub server: Option<TmuxWireServer>,
    /// None before the first observation, retained through a failed read.
    pub rows: Option<Vec<RemoteRow>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteStatus {
    Checking,
    List,
    Empty,
    Failed,
    NotInstalled,
}

#[derive(Debug)]
pub struct RemotePlace {
    pub here: bool,
    pub front: bool,
    pub elsewhere: i32,
}

impl RemoteConnection {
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

    fn occupies(&self, server: &TmuxWireServer, row: &RemoteRow) -> bool {
        let matches =
            |r: &TmuxSessionRef| &r.server == server && r.id == row.id && r.created == row.created;
        if let Some(current) = &self.attached {
            return matches(current);
        }
        matches!(&self.intent, TmuxIntent::Open { target, .. } if self.on_target() && matches(target))
    }

    fn place(&self, all: &[Self], row: &RemoteRow, front: Option<&str>) -> RemotePlace {
        let mut place = RemotePlace {
            here: false,
            front: false,
            elsewhere: row.clients.max(0),
        };
        for other in all {
            if self.reaches(other)
                && self
                    .server
                    .as_ref()
                    .is_some_and(|server| other.occupies(server, row))
            {
                place.here = true;
                place.front |= Some(other.scope.connection_id.as_str()) == front;
                if other.alive && other.attached.is_some() && place.elsewhere > 0 {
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
        match remote_list_status(c.phase, c.rows.as_ref().map(Vec::is_empty)) {
            RemoteStatus::Empty if c.verified => Known,
            RemoteStatus::List
                if c.verified && c.server.as_ref().is_some_and(crate::tmux_server_witnessed) =>
            {
                Known
            }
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
