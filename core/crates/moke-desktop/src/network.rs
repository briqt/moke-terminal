// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! One desktop network root, its identity store and its optional helper.
//! The kernel owns login, retirement, deadlines and lease accounting.
mod identity;
mod process;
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
        Arc, Mutex, OnceLock,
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

struct Host {
    root: OperationId,
    store: Arc<Identities>,
    executable: PathBuf,
    temp: PathBuf,
    pipe: OnceLock<Option<Arc<Pipe>>>,
    lost: Arc<AtomicBool>,
    closing: AtomicBool,
}

impl Host {
    fn submit(
        &self,
        request: Request,
        deadline: Option<(&Port, u64)>,
    ) -> Option<tokio::sync::oneshot::Receiver<HostAnswer>> {
        let pipe = self.pipe.get_or_init(|| {
            match Pipe::start(
                &self.executable,
                &self.temp,
                self.store.clone(),
                self.lost.clone(),
            ) {
                Ok(pipe) => Some(pipe),
                Err(_) => {
                    self.lost.store(true, Ordering::Release);
                    None
                }
            }
        });
        pipe.as_ref()?.submit(request, deadline)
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

    fn stop(&self, graceful: bool) {
        if let Some(Some(pipe)) = self.pipe.get() {
            pipe.stop(graceful);
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop(false);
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
            let store = Arc::new(Identities(Mutex::new(vault)));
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
            pipe: OnceLock::new(),
            lost: Arc::new(AtomicBool::new(false)),
            closing: AtomicBool::new(false),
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
        host.execute(call, self.port.clone(), until).await
    }

    /// Without a process no file ticket could have been issued. Loss of a
    /// process that had issued tickets is reported as an unknown result.
    pub async fn file_dials_drained(&self, root: u64) -> Option<bool> {
        let host = self.current()?;
        let pipe = host.pipe.get();
        let Some(pipe) = pipe else {
            return Some(true);
        };
        let pipe = pipe.as_ref()?.clone();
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

    pub fn seal(&self) {
        let mut binding = self.binding.lock().unwrap();
        binding.shutdown = true;
        if let Some(host) = &binding.host {
            self.network.seal(host.root);
        }
    }

    pub async fn close(&self) -> Result<()> {
        let _operation = self.lifecycle.lock().await;
        let Some(host) = self.current() else {
            return Ok(());
        };
        host.closing.store(true, Ordering::Release);
        self.network.seal(host.root);
        if !self.network.finish(host.root).await {
            return Err("busy");
        }
        spawn_blocking(move || host.stop(true))
            .await
            .map_err(|_| "closed")?;
        self.binding.lock().unwrap().host.take();
        Ok(())
    }

    pub(crate) fn terminate(&self) {
        if let Some(host) = self.current() {
            host.stop(false);
        }
    }

    pub async fn status(&self) -> Result<Value> {
        let Some(host) = self.current() else {
            return Ok(json!({"state":"closed"}));
        };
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
        if host.closing.load(Ordering::Acquire) {
            return Ok(json!({"state":"closing"}));
        }
        let view = view.map_err(|_| "read")?;
        let entries = view
            .networks
            .into_iter()
            .map(|item| {
                json!({"id":item.network,"running":item.running,"leases":item.leases,
                "phase":item.phase.map(phase),"loggedIn":item.logged_in,"expired":item.expired,
                "login": item.login.map(login)})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"state":if host.pipe.get().is_some(){"running"}else{"idle"},
            "version":view.version,"networks":entries}),
        )
    }
}

fn login(view: LoginView) -> Value {
    let mut result = json!({"attempt":view.attempt});
    result["state"] = match (view.flow, view.failure) {
        (Flow::Browser { .. }, _) => "browser",
        (Flow::Failed, Some(error)) => {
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
        _ => "busy",
    }
    .into();
    result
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

#[cfg(test)]
mod tests;
