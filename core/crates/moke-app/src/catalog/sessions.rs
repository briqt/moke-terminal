// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One connection instance per SSH attempt, including ordinary shells. The
//! kernel owns observation and the proof that a selectable object is current.
mod actions;
mod manage;
pub use manage::Operation;
mod closing;
pub use closing::CloseProof;
pub mod projection;
pub mod desktop;
use super::{Catalog, Directory, Host, Result};
pub use actions::{Answer, Request};
use moke_domain::{
    TmuxIntent, TmuxScope, mouse::MousePane, tmux_machine::*, tmux_plan, tmux_target_stamp,
};
use moke_kernel::{
    control::OperationId,
    port::Port,
    session::{Session, SshOptions},
    tmux::{TmuxAnswer, TmuxDelivery, TmuxResource, TmuxTask},
};
use moke_ssh::HostKeys;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;

/// A read comes every five seconds and may take ten. What was told before
/// that says nothing about now.
const CURRENT: Duration = Duration::from_secs(15);

/// What was told of the pane in front, and when.
struct Front {
    generation: i64,
    sample: u64,
    at: Instant,
    pane: Option<MousePane>,
}

pub struct Link {
    pub scope: TmuxScope,
    pub host: Host,
    pub intent: TmuxIntent,
    pub enabled: bool,
    plain: AtomicBool,
    provisional_shell: AtomicBool,
    missing: AtomicBool,
    confirmed: AtomicBool,
    server: OnceLock<HostKeys>,
    observed: Mutex<Option<Arc<TmuxView>>>,
    pane: Mutex<u64>,
    front: Mutex<Option<Front>>,
    /// Set up with the mouse of tmux on, once attached. Turning the setting
    /// off later takes nothing back.
    scrolls: AtomicBool,
    visible: Mutex<Option<(bool, bool, bool)>>,
    read_at: AtomicU64,
    refresh_after_write: AtomicBool,
}

impl Link {
    fn refresh_invalidated(&self) -> bool {
        // A confirmed rename updates the verified snapshot in place.
        if self.state().is_some_and(|v| v.verified().is_some()) {
            return false;
        }
        !self.refresh_after_write.swap(true, Ordering::AcqRel)
    }
    pub fn take_refresh(&self) -> bool {
        self.refresh_after_write.swap(false, Ordering::AcqRel)
    }
    pub(crate) fn verified_keys(&self) -> Option<&HostKeys> {
        self.server.get()
    }
    pub(crate) fn plain_shell(&self) -> bool {
        self.plain.load(Ordering::Acquire)
    }
    // The retry itself needs shell options before it connects. Only a
    // usable terminal can change the destination for restart and restore.
    pub fn observe_output(&self, received: bool) -> bool {
        received
            && self.provisional_shell.load(Ordering::Acquire)
            && self.provisional_shell.swap(false, Ordering::AcqRel)
    }
    pub(crate) fn keep_shell(&self) -> bool {
        self.plain_shell() && !self.provisional_shell.load(Ordering::Acquire)
    }
    pub fn pending(&self) -> bool {
        self.enabled
            && !self.confirmed.load(Ordering::Acquire)
            && !self.plain.load(Ordering::Acquire)
            && (self.intent == TmuxIntent::None
                || self.missing.load(Ordering::Acquire)
                || self.state().is_some_and(|v| {
                    v.problem == Some(TmuxProblem::PlatformUnsupported)
                        && v.last_binding.is_none()
                        && !v.target_changed
                }))
    }
    /// Monotonic on a change of pane or binding, even on a return to the same pane.
    pub fn pane_sample(&self) -> u64 {
        *self.pane.lock().unwrap()
    }
    /// Whether it shows a remote session that was opened from here, and was
    /// verified to be in it.
    pub fn attached(&self) -> bool {
        self.enabled
            && self.confirmed.load(Ordering::Acquire)
            && !self.plain.load(Ordering::Acquire)
    }
    /// What the pane that the terminal showed as `sample` does with the mouse.
    /// None as long as that is not known, or no longer: a guess would send a
    /// movement to the wrong side.
    pub fn mouse_pane(&self, sample: u64, now: Instant) -> Option<MousePane> {
        if !self.scrolls.load(Ordering::Acquire) {
            return None;
        }
        let front = self.front.lock().unwrap();
        let current = |front: &&Front| {
            front.sample == sample && now.saturating_duration_since(front.at) < CURRENT
        };
        front.as_ref().filter(current)?.pane
    }
    fn tell(&self, state: &TmuxView, sample: u64) {
        let mut front = self.front.lock().unwrap();
        let Some(told) = &state.pane else {
            *front = None;
            return;
        };
        // The same report is published again with every other change.
        if let Some(old) = front.as_mut()
            && old.generation == told.generation
        {
            old.sample = sample;
            return;
        }
        *front = Some(Front {
            generation: told.generation,
            sample,
            at: Instant::now(),
            pane: told.pane.wants_mouse.map(|wants_mouse| MousePane {
                wants_mouse,
                panes: told.pane.window_panes,
            }),
        });
    }
    pub fn state(&self) -> Option<Arc<TmuxView>> {
        self.observed.lock().unwrap().clone()
    }
    pub fn options(&self) -> Result<SshOptions> {
        let startup = match &self.intent {
            TmuxIntent::None => None,
            TmuxIntent::Open {
                target,
                take_over: false,
            } if self.server.get().is_some() => {
                Some(tmux_plan::open(target, false, None, false).ok_or("unsupported")?)
            }
            _ => return Err("unsupported"),
        };
        Ok(SshOptions {
            startup,
            observer: if self.enabled && (!self.plain_shell() || self.host.uses_mosh()) {
                Some(crate::new_id().map_err(|_| "start")?)
            } else {
                None
            },
            observe_default: self.enabled,
            suppress_login: self.enabled && !self.plain.load(Ordering::Acquire),
            server: self.server.get().cloned(),
        })
    }
    pub async fn remember_server(&self, session: &Session) {
        if self.enabled
            && self.server.get().is_none()
            && let Some(server) = session.server_once_ready().await
        {
            let _ = self.server.set(server);
        }
    }
    pub async fn visibility(&self, port: &Port, visible: bool, panel: bool) {
        let plain_shell = self.plain_shell();
        let interest = (visible, panel, plain_shell);
        if !self.enabled || self.visible.lock().unwrap().replace(interest) == Some(interest) {
            return;
        }
        let _ = port
            .tmux_fact(TmuxInput::Visibility {
                scope: self.scope.clone(),
                visible,
                panel,
                close_unknown: false,
                plain_shell,
            })
            .await;
    }
}

#[derive(Default)]
struct Ledger {
    links: HashMap<String, Arc<Link>>,
    order: Vec<String>,
    closing: bool,
    requests: HashMap<OperationId, Arc<Request>>,
    workers: HashMap<OperationId, Arc<AtomicBool>>,
    // Independent commands outlive their submission task. Only Finished
    // releases the receipt, even if its UI waiter has already gone away.
    writes: HashMap<OperationId, (Arc<Request>, watch::Receiver<()>)>,
}

pub struct Sessions {
    port: Port,
    pub(super) catalog: Arc<Catalog>,
    data: Mutex<Ledger>,
    changed: watch::Sender<u64>,
    working: watch::Sender<()>,
}

impl Sessions {
    pub fn new(port: Port, catalog: Arc<impl super::CatalogOwner>) -> Arc<Self> {
        Arc::new(Self {
            port,
            catalog: catalog.catalog(),
            data: Default::default(),
            changed: watch::channel(0).0,
            working: watch::channel(()).0,
        })
    }
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }
    fn get(&self, scope: &TmuxScope) -> Option<Arc<Link>> {
        self.data
            .lock()
            .unwrap()
            .links
            .get(&scope.connection_id)
            .filter(|l| l.scope == *scope)
            .cloned()
    }
    pub(super) async fn retry_shell(&self, host: Host, old: &Link) -> Result<Arc<Link>> {
        if old.changed() || !old.host.same_route(&host) || !old.enabled {
            return Err("conflict");
        }
        let keys = old.verified_keys().ok_or("conflict")?.clone();
        let link = self
            .register(host, TmuxIntent::None, Some(keys), None, true)
            .await?;
        link.provisional_shell.store(true, Ordering::Release);
        Ok(link)
    }
    pub async fn first(&self, host: Host) -> Result<Arc<Link>> {
        self.register(host, TmuxIntent::None, None, None, false)
            .await
    }
    pub(crate) async fn register(
        &self,
        host: Host,
        intent: TmuxIntent,
        server: Option<HostKeys>,
        ticket: Option<u64>,
        plain: bool,
    ) -> Result<Arc<Link>> {
        if self.data.lock().unwrap().closing {
            return Err("closed");
        }
        let target = &host.target;
        let stamp = tmux_target_stamp(&target.host, target.jump.as_ref(), target.network.as_ref());
        let standalone = target.host.telnet || host.local_ssh();
        let enabled = !standalone && host.config.is_none() && host.card["tmux"] == true;
        let scope = TmuxScope {
            target_stamp: stamp.clone(),
            connection_id: crate::new_id().map_err(|_| "start")?,
            network_epoch: host.epoch as i64,
        };
        let host_id = target.host.id.clone();
        let ticket = match ticket {
            _ if standalone => 0,
            Some(ticket) => ticket,
            None => self
                .port
                .tmux_fact(TmuxInput::Issue {
                    host_id: host_id.clone(),
                })
                .await
                .ok()
                .and_then(|r| r.ticket)
                .ok_or("closed")?,
        };
        let reg = TmuxRegistration {
            scope: scope.clone(),
            host_id,
            intent: intent.clone(),
            network_id: target.network.as_ref().map(|n| n.id.clone()),
            ready: None,
            ticket,
            persistent: enabled,
            uses_mosh: host.uses_mosh(),
            ssh_fallback: host.card["sshFallback"] == true,
            desktop: true,
        };
        let link = Arc::new(Link {
            scope: scope.clone(),
            host,
            intent,
            enabled,
            plain: AtomicBool::new(plain),
            provisional_shell: Default::default(),
            missing: Default::default(),
            confirmed: Default::default(),
            server: Default::default(),
            observed: Default::default(),
            pane: Default::default(),
            front: Default::default(),
            scrolls: Default::default(),
            visible: Default::default(),
            read_at: Default::default(),
            refresh_after_write: Default::default(),
        });
        if standalone {
            return Ok(link);
        }
        if let Some(server) = server {
            let _ = link.server.set(server);
        }
        {
            let mut data = self.data.lock().unwrap();
            if data.closing {
                return Err("closed");
            }
            data.links.insert(scope.connection_id.clone(), link.clone());
        }
        if !self
            .port
            .tmux_fact(TmuxInput::Register { connection: reg })
            .await
            .is_ok_and(|r| r.accepted)
        {
            self.data.lock().unwrap().links.remove(&scope.connection_id);
            return Err("rejected");
        }
        if enabled {
            let _ = self
                .port
                .tmux_fact(TmuxInput::RouteChanged {
                    scope: scope.clone(),
                    stamp: Some(stamp),
                    epoch: scope.network_epoch,
                })
                .await;
        }
        Ok(link)
    }
    pub async fn rejected(&self, link: &Link) {
        if link.host.target.host.telnet || link.host.local_ssh() {
            return;
        }
        let _ = self
            .port
            .tmux_fact(TmuxInput::Eof {
                scope: link.scope.clone(),
            })
            .await;
    }
    pub async fn close(&self, link: &Link) {
        if self
            .data
            .lock()
            .unwrap()
            .links
            .remove(&link.scope.connection_id)
            .is_some()
        {
            let _ = self
                .port
                .tmux_fact(TmuxInput::Close {
                    scope: link.scope.clone(),
                })
                .await;
        }
    }
    // A pane can be cancelled before the next layout pass. Give its link
    // an owner immediately so the same pass also retires that registration.
    pub fn adopt(&self, link: &Link) {
        if link.host.target.host.telnet || link.host.local_ssh() {
            return;
        }
        let mut data = self.data.lock().unwrap();
        if !data.order.contains(&link.scope.connection_id) {
            data.order.push(link.scope.connection_id.clone());
        }
    }
    pub async fn order(&self, ids: Vec<String>) {
        let removed = {
            let mut data = self.data.lock().unwrap();
            if data.order == ids {
                return;
            }
            let removed = data
                .order
                .iter()
                .filter(|id| !ids.contains(id))
                .filter_map(|id| data.links.get(id).cloned())
                .collect::<Vec<_>>();
            data.order = ids.clone();
            removed
        };
        for old in removed {
            self.close(&old).await;
        }
        let _ = self.port.tmux_fact(TmuxInput::SessionOrder { ids }).await;
    }
    pub async fn directory_changed(&self, directory: &Directory) {
        let changed = self
            .data
            .lock()
            .unwrap()
            .links
            .values()
            .filter(|l| {
                let host = &l.host.target.host;
                // A running mosh session keeps its original multiplexing choice.
                l.enabled
                    && (directory.changed(&l.host)
                        || !l.host.uses_mosh()
                            && directory
                                .saved
                                .get(&host.id)
                                .is_none_or(|s| s.launch["tmux"] != true))
            })
            .cloned()
            .collect::<Vec<_>>();
        for link in changed {
            let _ = self
                .port
                .tmux_fact(TmuxInput::RouteChanged {
                    scope: link.scope.clone(),
                    stamp: None,
                    epoch: link.scope.network_epoch,
                })
                .await;
        }
    }
    pub async fn finish(&self) -> bool {
        let requests = {
            let mut data = self.data.lock().unwrap();
            data.closing = true;
            for flag in data.workers.values() {
                flag.store(true, Ordering::Release);
            }
            data.requests.values().cloned().collect::<Vec<_>>()
        };
        let drain = async {
            for request in requests {
                self.cancel(&request).await;
            }
            // The control reader keeps running until every claimed task has
            // returned its receipt. New workers cannot register connections.
            self.working.closed().await;
            let links = self
                .data
                .lock()
                .unwrap()
                .links
                .values()
                .cloned()
                .collect::<Vec<_>>();
            for link in links {
                self.close(&link).await;
            }
            self.working.closed().await;
            self.port.tmux_finish().await == Ok(true)
        };
        tokio::time::timeout(std::time::Duration::from_secs(4), drain)
            .await
            .unwrap_or(false)
    }

    // A first observation can precede attachment. Only an active open uses
    // these additional reads; idle polling remains entirely kernel-owned.
    pub async fn refresh_open(self: &Arc<Self>, serial: u64, link: Arc<Link>) {
        if link.state().is_some_and(|v| v.refreshing) {
            return;
        }
        if let Ok(request) = self
            .issue(serial, link, Operation::Refresh, false, Default::default())
            .await
        {
            let owner = self.clone();
            let working = self.working.subscribe();
            tokio::spawn(async move {
                let _guard = working;
                let _ = owner.answer(&request).await;
            });
        }
    }

    /// Called by the sole control reader before acknowledging the batch.
    /// No storage, network, or result waits are allowed on this path.
    pub fn deliver(self: &Arc<Self>, delivery: TmuxDelivery) {
        let mut changed = false;
        let mut data = self.data.lock().unwrap();
        for (state, sample) in delivery.views.iter().zip(delivery.samples) {
            if let Some(link) = data.links.get(&state.scope.connection_id)
                && state.scope == link.scope
            {
                link.tell(state, sample);
                *link.pane.lock().unwrap() = sample;
            }
        }
        for state in delivery.views {
            if let Some(link) = data.links.get(&state.scope.connection_id)
                && state.scope == link.scope
            {
                changed |= link.enabled;
                let mut latest = link.observed.lock().unwrap();
                if state.snapshot.as_ref() != latest.as_ref().and_then(|v| v.snapshot.as_ref()) {
                    link.read_at.store(delivery.sequence, Ordering::Release);
                }
                *latest = Some(Arc::new(state));
            }
        }
        for event in delivery.resources {
            match event {
                TmuxResource::Retired { id } => {
                    if let Some(cancel) = data.workers.get(&id) {
                        cancel.store(true, Ordering::Release)
                    }
                }
                TmuxResource::CheckRoute { scope } => {
                    if data.closing {
                        continue;
                    }
                    let owner = self.clone();
                    let working = self.working.subscribe();
                    tokio::spawn(async move {
                        let _guard = working;
                        owner.check_route(scope).await;
                    });
                }
                TmuxResource::Release { scope } => {
                    data.links.remove(&scope.connection_id);
                }
                TmuxResource::Finished { root } => {
                    if let Some((request, _)) = data.writes.remove(&root)
                        && !data.requests.contains_key(&root)
                        && !data.closing
                    {
                        changed |= request.source().refresh_invalidated();
                    }
                }
                TmuxResource::Handoff { .. } => (),
            }
        }
        for task in delivery.tasks {
            let owner = self.clone();
            let cancel = Arc::new(AtomicBool::new(data.closing));
            let working = self.working.subscribe();
            data.workers.insert(task.id, cancel.clone());
            tokio::spawn(async move {
                let _guard = working;
                let id = task.id;
                owner.execute(task, cancel).await;
                owner.data.lock().unwrap().workers.remove(&id);
            });
        }
        drop(data);
        if changed {
            self.changed.send_modify(|v| *v = v.wrapping_add(1));
        }
    }
    async fn check_route(&self, scope: TmuxScope) {
        let Some(link) = self.get(&scope) else { return };
        let stamp = match self.catalog.revalidate(&link.host).await {
            Ok(_) => Some(scope.target_stamp.clone()),
            Err(
                "missing" | "conflict" | "unsupported" | "jumpMissing" | "jumpChain" | "jumpCycle"
                | "jumpUnsupported" | "jumpKeyMissing" | "keyMissing" | "networkMissing"
                | "CONTROL_CHANGED",
            ) => None,
            Err(_) => return,
        };
        let _ = self
            .port
            .tmux_fact(TmuxInput::RouteChanged {
                epoch: scope.network_epoch,
                scope,
                stamp,
            })
            .await;
    }
}

#[cfg(test)]
pub(crate) mod tests;
