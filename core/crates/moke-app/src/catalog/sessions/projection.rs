// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    Destination, ListingState, RemoteConnection, RemoteRow, SessionTmuxPresence, TmuxSelection,
    TmuxSessionRef, TmuxWireSession, tmux_listing_key, tmux_same_object,
};
use sha2::{Digest, Sha256};

pub fn state_name(s: ListingState, unsupported: bool) -> &'static str {
    match s {
        ListingState::Known => "known",
        ListingState::Idle => "idle",
        ListingState::Checking => "checking",
        ListingState::Connecting => "connecting",
        ListingState::Offline => "offline",
        ListingState::NotInstalled => "notInstalled",
        ListingState::Unreadable if unsupported => "unsupported",
        ListingState::Unreadable => "unreadable",
    }
}

pub fn key(t: &TmuxSessionRef) -> String {
    tmux_listing_key(&t.server, &t.id, t.created)
}
pub fn token(key: &str) -> String {
    format!("{:x}", Sha256::digest(key.as_bytes()))
}

fn session(v: &TmuxView, row: &TmuxWireSession) -> Option<TmuxSessionRef> {
    Some(TmuxSessionRef {
        server: v.verified()?.observation.server.clone()?,
        id: row.id.clone(),
        created: row.created,
        name: row.name.clone(),
    })
}
fn generation(v: &TmuxView) -> i64 {
    v.snapshot.as_ref().map_or(0, |s| s.generation)
}

fn allows_shell(v: &TmuxView) -> bool {
    !v.busy
        && !v.refreshing
        && !v.target_changed
        && v.current().is_none()
        && v.last_binding.is_none()
        && matches!(
            v.phase,
            TmuxPhase::Ready | TmuxPhase::NotInstalled | TmuxPhase::Error
        )
}

#[derive(PartialEq, Eq)]
pub struct Projection {
    pub connection: RemoteConnection,
    pub destination: Destination,
    pub generation: i64,
    pub name: String,
    pub pane: Option<moke_domain::TmuxWirePane>,
    pub busy: bool,
    pub shell: bool,
    pub unsupported: bool,
    pub ended: bool,
    pub rows: Vec<TmuxWireSession>,
    pub can_create: bool,
    pub can_manage: bool,
    pub own_token: Option<String>,
    pub remembered: Option<String>,
}

impl Projection {
    pub fn default_name(&self, label: &str) -> String {
        moke_domain::default_session_name(label, self.rows.iter().map(|row| row.name.as_str()))
    }
}

impl Link {
    pub fn changed(&self) -> bool {
        self.state().is_some_and(|v| v.target_changed)
    }
    pub fn matches(&self, target: &TmuxSessionRef) -> bool {
        self.state().is_some_and(|v| {
            v.verified().is_some()
                && !v.target_changed
                && v.current()
                    .is_some_and(|b| tmux_same_object(&b.session, target))
        })
    }
    pub fn selection(&self, stamp: i64, identity: &str) -> Result<TmuxSelection> {
        let v = self.state().ok_or("stale")?;
        if !self.enabled
            || !v.can_open
            || v.target_changed
            || v.phase != TmuxPhase::Ready
            || generation(&v) != stamp
        {
            return Err("stale");
        }
        if v.busy {
            return Err("busy");
        }
        let session = v
            .verified()
            .ok_or("stale")?
            .observation
            .sessions
            .iter()
            .filter_map(|row| session(&v, row))
            .find(|s| token(&key(s)) == identity)
            .ok_or("stale")?;
        let expected_client = v
            .current()
            .filter(|b| tmux_same_object(&b.session, &session))
            .map(|b| b.client.clone());
        Ok(TmuxSelection {
            scope: self.scope.clone(),
            generation: stamp,
            session,
            expected_client,
        })
    }
    pub fn reuse(&self, target: &TmuxSessionRef) -> Result<()> {
        if !self.matches(target) {
            return Err("stale");
        }
        self.confirmed.store(true, Ordering::Release);
        self.plain.store(false, Ordering::Release);
        self.missing.store(false, Ordering::Release);
        Ok(())
    }
    pub async fn choose_shell(&self, port: &Port, session: &Session, stamp: i64) -> Result<()> {
        let v = port
            .tmux_snapshot(self.scope.clone())
            .await
            .ok()
            .flatten()
            .ok_or("stale")?;
        if !self.pending() || !allows_shell(&v) || generation(&v) != stamp {
            return Err("stale");
        }
        session.choose_shell().await.map_err(|_| "closed")?;
        self.plain.store(true, Ordering::Release);
        self.missing.store(false, Ordering::Release);
        Ok(())
    }
    pub fn ready_stage(&self) -> &'static str {
        if !self.enabled
            || self.plain.load(Ordering::Acquire)
            || self.confirmed.load(Ordering::Acquire)
        {
            return "ready";
        }
        if self.pending() {
            return "selecting";
        }
        "opening"
    }
    /// A shell is already running while an attach plan checks its target.
    /// Do not pass keyboard events to it before an authoritative observation.
    pub fn attachment(&self) -> Result<bool> {
        let TmuxIntent::Open { target, .. } = &self.intent else {
            return Ok(false);
        };
        let Some(v) = self.state() else {
            return Ok(false);
        };
        if v.target_changed {
            return Err("conflict");
        }
        if let Some(binding) = v.current().filter(|_| v.verified().is_some()) {
            if !tmux_same_object(&binding.session, target) {
                return Err("stale");
            }
            self.confirmed.store(true, Ordering::Release);
            return Ok(true);
        }
        if v.problem == Some(TmuxProblem::PlatformUnsupported) && allows_shell(&v) {
            return Ok(true);
        }
        if v.restore_missing && v.last_binding.is_none() && v.verified().is_some() {
            self.missing.store(true, Ordering::Release);
            return Ok(true);
        }
        if matches!(v.phase, TmuxPhase::Error | TmuxPhase::NotInstalled) {
            return Err("connect");
        }
        Ok(false)
    }
    pub fn project(&self, alive: bool, ready: bool) -> Projection {
        let view = self.state();
        let v = view.as_deref();
        let snapshot = v.and_then(|v| v.snapshot.as_ref());
        let rows = snapshot.map(|s| s.observation.sessions.clone());
        let pending = self.pending();
        let current = v.and_then(TmuxView::current).map(|b| b.session.clone());
        let shell = self.plain.load(Ordering::Acquire)
            || v.is_some_and(|v| {
                matches!(v.presence, SessionTmuxPresence::Shell)
                    && v.verified().is_some()
                    && v.last_binding.is_some()
            });
        let attached = if shell {
            None
        } else {
            current.clone().or_else(|| {
                v.and_then(|v| v.last_binding.as_ref())
                    .map(|b| b.session.clone())
            })
        };
        let intended = match &self.intent {
            TmuxIntent::Open { target, .. } if !shell => Some(target),
            _ => None,
        };
        let target = attached.as_ref().or(intended);
        let destination = if pending {
            Destination::Undecided
        } else if let Some(t) = target {
            Destination::Remote { key: key(t) }
        } else {
            Destination::Shell
        };
        let name = if pending {
            String::new()
        } else {
            // One of a restored window can be known by its number alone until it was read.
            target.map_or("", crate::restore::session_name).to_owned()
        };
        let connection = RemoteConnection {
            scope: self.scope.clone(),
            host: self.host.target.host.id.clone(),
            telnet: false,
            alive,
            ready,
            read_at: self.read_at.load(Ordering::Acquire) as i64,
            phase: v.map_or(TmuxPhase::Idle, |v| v.phase),
            target_changed: v.is_some_and(|v| v.target_changed),
            ended: v.is_some_and(TmuxView::ended),
            attached,
            intent: if shell || pending {
                TmuxIntent::None
            } else {
                self.intent.clone()
            },
            verified: snapshot.is_some_and(|s| s.verified) && v.is_some_and(|v| v.can_open),
            previously_attached: v.is_some_and(|v| v.last_binding.is_some()),
            server: snapshot.and_then(|s| s.observation.server.clone()),
            rows: rows.as_ref().map(|rows| {
                rows.iter()
                    .map(|r| RemoteRow {
                        id: r.id.clone(),
                        name: r.name.clone(),
                        created: r.created,
                        clients: r.clients,
                    })
                    .collect()
            }),
        };
        Projection {
            destination,
            name,
            pane: v
                .filter(|v| alive && !shell && !pending && !v.target_changed)
                .and_then(|v| {
                    let sample = v.pane.as_ref()?;
                    let snapshot = v.verified()?;
                    if sample.generation != snapshot.generation || &sample.binding != v.current()? {
                        return None;
                    }
                    Some(sample.pane.clone())
                }),
            generation: v.map_or(0, generation),
            can_create: ready && v.is_some_and(|v| v.can_create && v.can_open),
            can_manage: ready && v.is_some_and(|v| v.can_manage && v.can_open && !v.target_changed),
            // Occupancy includes previous bindings and opening intents. A
            // shortcut on this pane must identify its current live client.
            own_token: current
                .as_ref()
                .filter(|_| alive && ready && !pending && !shell && connection.verified)
                .map(|session| token(&key(session))),
            connection,
            rows: rows.unwrap_or_default(),
            busy: v.is_some_and(|v| v.busy),
            shell: pending && ready && v.is_some_and(allows_shell),
            unsupported: v.is_some_and(|v| v.problem == Some(TmuxProblem::PlatformUnsupported)),
            ended: self.missing.load(Ordering::Acquire),
            // A remembered name cannot identify the replacement of an object
            // the server has already confirmed is gone.
            remembered: if self.missing.load(Ordering::Acquire) {
                None
            } else {
                self.host.remembered.clone()
            },
        }
    }
}
