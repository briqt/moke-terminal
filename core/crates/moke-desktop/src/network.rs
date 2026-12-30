// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! One desktop network root, its identity store and its optional helper.
//! The kernel owns login, retirement, deadlines and lease accounting.
mod commands;
pub use commands::Command;
mod identity;
mod process;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use unix::executable;
mod wire;
use identity::Identities;
pub use identity::Vault;
use moke_domain::network::{login::Flow, view::TailnetPhase};
use moke_kernel::{
    Kernel,
    control::{Admission, OperationId},
    network::{
        LoginError, LoginView, Network,
        bridge::{NetCall, NetReply},
    },
    platform::HostAnswer,
    port::Port,
    store::{Storage, StoreStatus},
};
use process::{Pipe, answered};
use serde_json::{Value, json};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::task::spawn_blocking;
use wire::Request;

type Result<T> = std::result::Result<T, &'static str>;

/// Application-owned locations. Never supplied by a connection record.
pub struct Options {
    pub executable: PathBuf,
    pub temp: PathBuf,
    pub vault: Box<dyn Vault>,
}

#[derive(Default)]
struct Lifecycle {
    starting: bool,
    closing: bool,
    pipe: Option<Arc<Pipe>>,
}

struct Host {
    root: OperationId,
    store: Arc<Identities>,
    executable: PathBuf,
    temp: PathBuf,
    lifecycle: Mutex<Lifecycle>,
    started: Condvar,
    lost: Arc<AtomicBool>,
}

impl Host {
    fn submit(
        &self,
        request: Request,
        deadline: Option<(&Port, u64)>,
    ) -> Option<tokio::sync::oneshot::Receiver<HostAnswer>> {
        self.submit_with(request, deadline, || {})
    }
    fn submit_with(
        &self,
        request: Request,
        deadline: Option<(&Port, u64)>,
        before_launch: impl FnOnce(),
    ) -> Option<tokio::sync::oneshot::Receiver<HostAnswer>> {
        let mut state = self.lifecycle.lock().unwrap();
        while state.starting && !state.closing {
            state = self.started.wait(state).unwrap();
        }
        if let Some(pipe) = state.pipe.clone() {
            drop(state);
            // Existing instances still receive the kernel's cleanup calls.
            return pipe.submit(request, deadline);
        }
        if state.closing || self.lost.load(Ordering::Acquire) {
            return None;
        }
        state.starting = true;
        drop(state);
        before_launch();
        let created = Pipe::start(
            &self.executable,
            &self.temp,
            self.store.clone(),
            self.lost.clone(),
        );
        let mut state = self.lifecycle.lock().unwrap();
        state.starting = false;
        self.started.notify_all();
        let Ok(pipe) = created else {
            self.lost.store(true, Ordering::Release);
            return None;
        };
        if state.closing {
            // Publish only a disconnected pipe for the closer to reap.
            pipe.abort();
            state.pipe = Some(pipe);
            return None;
        }
        state.pipe = Some(pipe.clone());
        drop(state);
        pipe.submit(request, deadline)
    }

    fn begin_close(&self) {
        self.lifecycle.lock().unwrap().closing = true;
        self.started.notify_all();
    }

    fn abort(&self) {
        self.begin_close();
        let pipe = self.lifecycle.lock().unwrap().pipe.clone();
        if let Some(p) = pipe {
            p.abort();
        }
    }

    fn helper_finished(&self) -> bool {
        let state = self.lifecycle.lock().unwrap();
        if state.starting {
            return false;
        }
        let pipe = state.pipe.clone();
        drop(state);
        pipe.is_none_or(|pipe| pipe.try_finish())
    }

    fn try_finish(&self) -> bool {
        let closing = self.lifecycle.lock().unwrap().closing;
        closing && self.helper_finished() && self.store.release()
    }

    async fn execute(self: Arc<Self>, call: NetCall, port: Port, until: u64) -> HostAnswer {
        let Some(request) = Request::new(&call, port.instance()) else {
            return spawn_blocking(move || self.store.local(&call))
                .await
                .ok()
                .and_then(|r| r.ok())
                .map(answered)
                .unwrap_or(HostAnswer::Failed);
        };
        // Only a fully reaped helper proves that its in-memory resources
        // are gone. This settles new cleanup requests, never an outstanding
        // write, logout or authentication attempt.
        if self.lost.load(Ordering::Acquire) {
            if self.helper_finished() {
                match call {
                    NetCall::CloseRelay { .. }
                    | NetCall::CancelDial { .. }
                    | NetCall::SweepTickets => return answered(NetReply::Done),
                    NetCall::Leases { .. } => return answered(NetReply::Count(0)),
                    _ => {}
                }
            }
            return answered(NetReply::NotExecuted);
        }
        let relay = matches!(
            call,
            NetCall::StartLocalRelay { .. } | NetCall::RefreshLocalRelay { .. }
        );
        drop(call);
        if relay && !port.before_deadline(until) {
            return answered(NetReply::NotExecuted);
        }
        match spawn_blocking(move || self.submit(request, relay.then_some((&port, until)))).await {
            Ok(Some(rx)) => rx.await.unwrap_or(HostAnswer::Failed),
            Ok(None) => answered(NetReply::NotExecuted),
            Err(_) => HostAnswer::Failed,
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.abort();
    }
}

#[derive(Default)]
struct Binding {
    last: u64,
    host: Option<Arc<Host>>,
    shutdown: bool,
}

pub struct Networks {
    port: Port,
    cuts: tokio::sync::watch::Sender<std::collections::HashMap<String, u64>>,
    network: Network,
    storage: Storage,
    binding: Mutex<Binding>,
    // Never held by a callback or the control reader.
    lifecycle: tokio::sync::Mutex<()>,
}

impl Networks {
    pub(crate) fn new(kernel: &Kernel) -> Arc<Self> {
        Arc::new(Self {
            port: kernel.port.clone(),
            cuts: tokio::sync::watch::channel(Default::default()).0,
            network: kernel.network.clone(),
            storage: kernel.store.clone(),
            binding: Mutex::new(Binding {
                last: 1 << 61,
                ..Default::default()
            }),
            lifecycle: tokio::sync::Mutex::new(()),
        })
    }

    fn current(&self) -> Option<Arc<Host>> {
        self.binding.lock().unwrap().host.clone()
    }

    pub async fn open(
        &self,
        setup: impl FnOnce() -> io::Result<Options> + Send + 'static,
    ) -> Result<()> {
        let _operation = self.lifecycle.lock().await;
        self.bind(setup).await
    }

    /// Bind before dispatching a new request. Polling, cancellation and
    /// replies to earlier requests never restart a failed helper.
    async fn ensure(
        &self,
        setup: impl FnOnce() -> io::Result<Options> + Send + 'static,
    ) -> Result<()> {
        let observed = self.current();
        let operation = self.lifecycle.lock().await;
        if self.binding.lock().unwrap().shutdown {
            return Err("closed");
        }
        if let Some(host) = self.current()
            && host.lost.load(Ordering::Acquire)
            && observed.as_ref().is_some_and(|old| Arc::ptr_eq(old, &host))
            && !matches!(
                tokio::time::timeout(Duration::from_secs(4), self.drain_locked()).await,
                Ok(Ok(()))
            )
        {
            return Err("bridgeLost");
        }
        // A preceding retry can drain the failed root but fail to open the
        // store. Shutdown is checked under the binding lock again in bind.
        if self.current().is_none() {
            self.bind(setup).await.map_err(|code| match code {
                "read" => "networkRead",
                "busy" => "BUSY",
                _ => code,
            })?;
        }
        let root = self.current().ok_or("bridgeLost")?.root;
        drop(operation);
        // Even a successful open returns before startup has installed the
        // retirement barriers. A device lookup at that point would be refused.
        let ready = tokio::time::timeout(Duration::from_secs(2), self.network.listed()).await;
        if !self.current().is_some_and(|host| host.root == root) {
            return Err("bridgeLost");
        }
        self.active()?;
        match ready {
            Ok(true) => Ok(()),
            Ok(false) => Err("bridgeLost"),
            Err(_) => Err("networkRead"),
        }
    }

    async fn bind(
        &self,
        setup: impl FnOnce() -> io::Result<Options> + Send + 'static,
    ) -> Result<()> {
        if self.binding.lock().unwrap().shutdown {
            return Err("closed");
        }
        if self.current().is_some() {
            return Err("busy");
        }
        let (executable, temp, store) = spawn_blocking(move || {
            let Options {
                executable,
                temp,
                vault,
            } = setup()?;
            let store = Arc::new(Identities(Mutex::new(Some(vault))));
            store.check()?;
            Ok::<_, io::Error>((executable, temp, store))
        })
        .await
        .map_err(|_| "read")?
        .map_err(|_| "read")?;
        let catalog = self.storage.network_catalog(&self.port).ok_or("closed")?;
        let mut binding = self.binding.lock().unwrap();
        if binding.shutdown {
            return Err("closed");
        }
        binding.last += 1;
        let root = OperationId {
            instance: self.port.instance(),
            serial: binding.last,
        };
        let host = Arc::new(Host {
            root,
            store,
            executable,
            temp,
            lifecycle: Mutex::default(),
            started: Condvar::new(),
            lost: Arc::new(AtomicBool::new(false)),
        });
        // Publish under the same lock used to route the first identity listing.
        if self
            .network
            .open_on(&self.port, root, std::env::consts::OS.into(), catalog)
            != Admission::Accepted
        {
            return Err("busy");
        }
        binding.host = Some(host);
        Ok(())
    }

    pub(crate) async fn answer(&self, source: u64, call: NetCall, until: u64) -> HostAnswer {
        let Some(host) = self.current().filter(|h| h.root.serial == source) else {
            return answered(NetReply::NotExecuted);
        };
        if let NetCall::Evicted { network, epoch } = call {
            self.cuts.send_modify(|cuts| {
                let current = cuts.entry(network).or_default();
                *current = (*current).max(epoch);
            });
            return answered(NetReply::Done);
        }
        host.execute(call, self.port.clone(), until).await
    }

    /// Without a process no file ticket could have been issued. Loss of a
    /// process that had issued tickets is reported as an unknown result.
    pub async fn file_dials_drained(&self, root: u64) -> Option<bool> {
        let host = self.current()?;
        let pipe = {
            let state = host.lifecycle.lock().unwrap();
            if state.starting || state.closing || host.lost.load(Ordering::Acquire) {
                return None;
            }
            let Some(pipe) = state.pipe.clone() else {
                return Some(true);
            };
            pipe
        };
        let request = Request::drained(self.port.instance(), root);
        let rx = spawn_blocking(move || pipe.submit(request, None))
            .await
            .ok()??;
        match rx.await.ok()? {
            HostAnswer::Net {
                reply: NetReply::Exists(b),
            } => Some(b),
            _ => None,
        }
    }

    pub fn cuts(&self) -> tokio::sync::watch::Receiver<std::collections::HashMap<String, u64>> {
        self.cuts.subscribe()
    }

    pub fn active(&self) -> Result<Network> {
        let host = self.current().ok_or("NOT_INITIALIZED")?;
        if host.lost.load(Ordering::Acquire) || host.lifecycle.lock().unwrap().closing {
            return Err("bridgeLost");
        }
        Ok(self.network.clone())
    }

    pub async fn prepare_host(
        &self,
        target: &moke_domain::EffectiveTarget,
        setup: impl FnOnce() -> io::Result<Options> + Send + 'static,
    ) -> Result<()> {
        if target.network.is_some() {
            self.ensure(setup).await?;
        }
        self.check_host(target).await
    }

    async fn check_host(&self, target: &moke_domain::EffectiveTarget) -> Result<()> {
        use moke_domain::network::view::Preflight;
        let Some(route) = &target.network else {
            return Ok(());
        };
        let net = self.active()?;
        let (check, decision) = net.preflight(&target.host.id).await;
        if !matches!(decision,moke_domain::RouteDecision::Ready{target:current} if current==*target)
        {
            return Err("ROUTE_CHANGED");
        }
        let changes = tokio::time::timeout(Duration::from_secs(2), net.changes(0))
            .await
            .map_err(|_| "networkRead")?;
        let view = changes
            .networks
            .into_iter()
            .find(|item| item.network == route.id)
            .ok_or("networkMissing")?;
        if let Some(failure) = view.login.and_then(|l| l.failure) {
            return Err(login_error(failure));
        }
        if view.phase == Some(TailnetPhase::WaitingApproval) {
            return Err("NEEDS_MACHINE_AUTH");
        }
        match check {
            Preflight::Ok => Ok(()),
            Preflight::Checking | Preflight::ReadMarker => Err("checking"),
            Preflight::NeedsLogin { expired: true } => Err("LOGIN_EXPIRED"),
            Preflight::NeedsLogin { expired: false } => Err("NEEDS_LOGIN"),
            Preflight::Refused(_) => Err("ROUTE_CHANGED"),
        }
    }

    pub fn seal(&self) {
        let mut binding = self.binding.lock().unwrap();
        binding.shutdown = true;
        if let Some(host) = &binding.host {
            host.begin_close();
            self.network.seal(host.root);
        }
    }

    pub async fn close(&self, deadline: tokio::time::Instant) -> Result<()> {
        match tokio::time::timeout_at(deadline, self.drain()).await {
            Ok(result) => result,
            Err(_) => {
                self.terminate();
                Err("busy")
            }
        }
    }

    async fn drain(&self) -> Result<()> {
        let _operation = self.lifecycle.lock().await;
        self.drain_locked().await
    }

    async fn drain_locked(&self) -> Result<()> {
        let Some(host) = self.current() else {
            return Ok(());
        };
        host.begin_close();
        self.network.seal(host.root);
        // Let the reader finish even a state write already in progress
        // before asking the kernel to dispose of this root's instances.
        let finished = if host.lost.load(Ordering::Acquire) {
            while !host.helper_finished() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            self.network.finish_after_host_exit(host.root).await
        } else {
            self.network.finish(host.root).await
        };
        if !finished {
            return Err("busy");
        }
        while !host.try_finish() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.binding.lock().unwrap().host.take();
        Ok(())
    }

    pub fn terminate(&self) {
        if let Some(host) = self.current() {
            host.abort();
        }
    }

    pub async fn status(&self) -> Result<Value> {
        let Some(host) = self.current() else {
            return Ok(json!({"state":"closed"}));
        };
        if host.lost.load(Ordering::Acquire) {
            return Ok(json!({"state":"failed"}));
        }
        if host.lifecycle.lock().unwrap().closing {
            return Ok(json!({"state":"closing"}));
        }
        // Reading the kernel projection also triggers its own unread marker probes.
        let view = tokio::time::timeout(Duration::from_secs(2), self.network.changes(0)).await;
        let binding = self.binding.lock().unwrap();
        if !binding
            .host
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(&host, current))
        {
            return Err("stale");
        }
        if host.lost.load(Ordering::Acquire) {
            return Ok(json!({"state":"failed"}));
        }
        if host.lifecycle.lock().unwrap().closing {
            return Ok(json!({"state":"closing"}));
        }
        let view = view.map_err(|_| "read")?;
        let entries = view
            .networks
            .into_iter()
            .map(|item| {
                json!({"id":item.network,"running":item.running,"leases":item.leases,
                "phase":item.phase.map(phase),
                "statusLabel":item.phase.map(|state| match state {
                    TailnetPhase::Active if item.leases == 0 => "connected",
                    other => phase(other),
                }),
                "actions":item.phase.map(actions),"loggedIn":item.logged_in,"expired":item.expired,
                "node":item.node.map(|(_,node)|json!({
                    "loginName":node.login_name,"tailnet":node.tailnet,"ips":node.ips
                })),
                "login": item.login.map(login)})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"state":if host.lifecycle.lock().unwrap().pipe.is_some(){"running"}else{"idle"},
            "version":view.version,"networks":entries}),
        )
    }
}

fn login_error(error: LoginError) -> &'static str {
    use moke_domain::network::codes::NetCode;
    match error {
        LoginError::InUse => "inUse",
        LoginError::Net(NetCode::Busy) => "loginPaused",
        LoginError::Net(code) => code.as_str(),
        LoginError::Store(status) => match status {
            StoreStatus::Unreadable => "loginStoreUnreadable",
            StoreStatus::Encryption => "loginStoreEncryption",
            StoreStatus::Missing => "loginStoreMissing",
            StoreStatus::Conflict => "loginStoreConflict",
            StoreStatus::DuplicateName => "loginStoreDuplicate",
            StoreStatus::TailnetLimit => "loginStoreLimit",
            StoreStatus::Invalid => "loginStoreInvalid",
            _ => "loginStoreIo",
        },
    }
}

fn login(view: LoginView) -> Value {
    let mut result = json!({"attempt":view.attempt});
    result["state"] = match (view.flow, view.failure) {
        (Flow::Browser { .. }, _) => "browser",
        (Flow::Failed, Some(error)) => {
            result["code"] = login_error(error).into();
            result["error"] = match error {
                LoginError::InUse => json!({"kind":"inUse"}),
                LoginError::Net(code) => json!({"kind":"network","code":code.as_str()}),
                LoginError::Store(status) => json!({"kind":"store","code":match status{
                    StoreStatus::Unreadable=>"unreadable",
                    StoreStatus::Encryption=>"encryption",
                    StoreStatus::Missing=>"missing",
                    StoreStatus::Conflict=>"conflict",
                    StoreStatus::DuplicateName=>"duplicateName",
                    StoreStatus::TailnetLimit=>"tailnetLimit",
                    StoreStatus::Invalid=>"invalid",
                    StoreStatus::Io=>"io",
                    StoreStatus::Unknown=>"unknown",
                    StoreStatus::Busy=>"busy",
                    StoreStatus::Cancelled=>"cancelled",
                    StoreStatus::Unavailable=>"unavailable",
                    StoreStatus::NotSaved=>"notSaved",
                    StoreStatus::AlreadyDone=>"alreadyDone",
                    StoreStatus::Saved=>"saved",
                    StoreStatus::Unchanged=>"unchanged",
                }}),
            };
            "failed"
        }
        (Flow::Failed, None) => "failed",
        (Flow::Busy, _) => "busy",
    }
    .into();
    result
}

fn actions(phase: TailnetPhase) -> Value {
    use TailnetPhase::*;
    let pending = matches!(phase, Connecting | WaitingBrowser | WaitingApproval);
    json!({
        "edit":phase == NotLoggedIn, "login":matches!(phase, NotLoggedIn | Expired),
        "save":phase != Checking && !pending, "cancel":pending,
        "browser":phase == WaitingBrowser, "logout":matches!(phase, LoggedIn | Active)
    })
}

fn phase(value: TailnetPhase) -> &'static str {
    match value {
        TailnetPhase::Checking => "checking",
        TailnetPhase::NotLoggedIn => "notLoggedIn",
        TailnetPhase::Connecting => "connecting",
        TailnetPhase::WaitingBrowser => "waitingBrowser",
        TailnetPhase::WaitingApproval => "waitingApproval",
        TailnetPhase::Expired => "expired",
        TailnetPhase::LoggedIn => "loggedIn",
        TailnetPhase::Active => "active",
    }
}

// These integration tests bind a real kernel and share its process scope.
#[cfg(test)]
pub(crate) static TEST_BINDING: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
mod close_tests;
