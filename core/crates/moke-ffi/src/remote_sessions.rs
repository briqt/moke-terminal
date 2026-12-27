// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_domain::{
    self as domain,
    tmux_machine::{TmuxPhase, TmuxUnknownReason},
    *,
};

#[uniffi::remote(Record)]
pub struct RemoteRow {
    pub id: String,
    pub name: String,
    pub created: i64,
    pub clients: i32,
}

#[uniffi::remote(Record)]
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

#[uniffi::remote(Enum)]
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

#[uniffi::remote(Record)]
pub struct RemoteSection {
    pub anchor: String,
    pub source: Option<String>,
    pub status: RemoteStatus,
    /// Indices in the source snapshot, in server order. None means the count is unknown.
    pub unopened: Option<Vec<u32>>,
    pub can_create: bool,
    pub can_retry: bool,
}

#[uniffi::remote(Record)]
pub struct RemotePlace {
    pub here: bool,
    pub front: bool,
    pub elsewhere: i32,
}

#[uniffi::export]
pub fn remote_sections(all: Vec<RemoteConnection>, front: Option<String>) -> Vec<RemoteSection> {
    domain::remote_sections(&all, front.as_deref())
}

#[uniffi::export]
pub fn remote_places(
    all: Vec<RemoteConnection>,
    source: String,
    front: Option<String>,
) -> Vec<RemotePlace> {
    domain::remote_places(&all, &source, front.as_deref())
}

#[uniffi::export]
pub fn remote_list_status(phase: TmuxPhase, empty: Option<bool>) -> RemoteStatus {
    domain::remote_list_status(phase, empty)
}

#[uniffi::export]
pub fn remote_peers_to_refresh(all: Vec<RemoteConnection>, source: String) -> Vec<String> {
    domain::remote_peers_to_refresh(&all, &source)
}

#[uniffi::export]
pub fn tmux_catalog(connection: RemoteConnection) -> RemoteCatalog {
    domain::tmux_catalog(&connection)
}

#[uniffi::export]
pub fn tmux_listing_key(server: TmuxWireServer, id: String, created: i64) -> String {
    domain::tmux_listing_key(&server, &id, created)
}
