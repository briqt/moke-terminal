// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{HostKeyDecision, host_key_decision};
use moke_kernel::{
    control::RequestId,
    platform::{HostAnswer, HostRequest},
    port::{ConfiguredSsh, Port, configured_fingerprint_key},
};
use moke_ssh::{
    Hop, SshError,
    known_hosts::{HostStatus, Lookup},
    local::{ConfiguredAuth, LocalEvent, LocalSsh},
};
use std::sync::Mutex as Lock;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

pub enum Prompt {
    Trust(bool),
    Password(Zeroizing<String>),
}

struct Question {
    id: RequestId,
    trust: bool,
    tx: oneshot::Sender<Prompt>,
}

#[derive(Default)]
struct State {
    pending: Option<Question>,
    latest_interrupt: u64,
    write: Option<(RequestId, u64)>,
    system: Option<Lookup>,
    authenticated: bool,
    failure: Option<&'static str>,
    change: Option<(String, String)>,
}

pub struct Login {
    pub host: Host,
    pub attempt: u64,
    base: Port,
    catalog: Arc<Catalog>,
    cancel: Arc<AtomicBool>,
    stopped: AtomicBool,
    state: Lock<State>,
    notify: Box<dyn Fn(&'static str, Value) + Send + Sync>,
}

impl Login {
    pub fn new(
        base: Port,
        host: Host,
        attempt: u64,
        catalog: Arc<Catalog>,
        cancel: Arc<AtomicBool>,
        notify: impl Fn(&'static str, Value) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            base,
            host,
            attempt,
            catalog,
            cancel,
            stopped: AtomicBool::new(false),
            state: Default::default(),
            notify: Box::new(notify),
        })
    }
    pub fn port(self: &Arc<Self>) -> Result<Port> {
        let Some(config) = &self.host.config else {
            return Ok(self.base.clone());
        };
        if !config.valid() {
            return Err("conflict");
        }
        let target = self.host.target.clone();
        if target.jump.is_some() || target.network.is_some() || self.host.card["mode"] != "native" {
            return Err("unsupported");
        }
        let root = OperationId {
            instance: self.base.instance(),
            serial: self.attempt,
        };
        let current = Arc::downgrade(self);
        let config_for_open = config.clone();
        let source = ConfiguredSsh {
            root,
            target: target.clone(),
            alias: config.known_hosts.alias.clone(),
            remember: config.remember,
            auth: ConfiguredAuth {
                public_key: config.public_key,
                keyboard_interactive: config.keyboard_interactive,
                password: config.password,
            },
            current: Arc::new(move || current.upgrade().is_some_and(|login| login.live())),
            open_file: Arc::new(move |path| config_for_open.open_file(path)),
        };
        let owner = Arc::downgrade(self);
        let resolver = Arc::new(
            move |op: OperationId, expected: &EffectiveTarget, hop: Hop| {
                let login = owner.upgrade().ok_or(SshError::Cancelled)?;
                if op != root || expected != &target || hop != Hop::Target || !login.live() {
                    return Err(SshError::Cancelled);
                }
                let settings = login.host.config.as_ref().ok_or(SshError::Callback)?;
                let waiter = owner.clone();
                Ok(Some(LocalSsh {
                    known_hosts: settings.known_hosts.clone(),
                    identities: Some(settings.identities.clone()),
                    report: Arc::new(move |event| {
                        if let LocalEvent::Host(found) = event
                            && let Some(login) = waiter.upgrade()
                        {
                            login.state.lock().unwrap().system = Some(found);
                        }
                    }),
                }))
            },
        );
        Ok(self
            .base
            .clone()
            .with_local_ssh(resolver)
            .with_configured_ssh(source))
    }
    fn cancelled(&self) -> bool {
        self.stopped.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire)
    }
    fn live(&self) -> bool {
        !self.cancelled() && self.host.config.as_ref().is_none_or(|c| c.valid())
    }
    pub fn invalidated(&self) -> bool {
        self.host.config.as_ref().is_some_and(|c| !c.valid())
            && !self.state.lock().unwrap().authenticated
    }
    async fn recheck(&self) -> Result<()> {
        if let Some(config) = &self.host.config {
            config.recheck().await?;
        } else if self.host.card["tmux"] == true {
            self.catalog.reconnect(&self.host).await?;
        }
        if self.live() { Ok(()) } else { Err("conflict") }
    }
    pub fn failure(&self, error: Option<&moke_ssh::SshError>) -> &'static str {
        use moke_ssh::SshError::*;
        let state = self.state.lock().unwrap();
        if let Some(found) = state.system {
            if found.status == HostStatus::Revoked {
                return "revoked";
            }
            if found.unsupported_ca {
                return "unverified";
            }
        }
        if self.host.config.as_ref().is_some_and(|c| !c.valid()) && !state.authenticated {
            return "conflict";
        }
        state.failure.unwrap_or(match error {
            Some(AuthFailed | AuthInput) => "auth",
            Some(HostKeyChanged | OtherHostKey) => "changed",
            Some(HostKeyRejected) => "refused",
            _ => "connect",
        })
    }
    pub fn change(&self) -> Option<(String, String)> {
        self.state.lock().unwrap().change.clone()
    }
    fn dismiss(&self, id: RequestId) {
        (self.notify)(
            "dismiss",
            json!({"attempt":self.attempt,"ask":id.generation}),
        );
    }
    pub fn answer(&self, attempt: u64, ask: u64, prompt: Prompt) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if attempt != self.attempt || self.cancelled() {
            return Err("stale");
        }
        let q = s
            .pending
            .take_if(|q| q.id.generation == ask && q.trust == matches!(prompt, Prompt::Trust(_)))
            .ok_or("stale")?;
        self.dismiss(q.id);
        if !self.live() {
            s.failure = Some("conflict");
            return Err("stale");
        }
        q.tx.send(prompt).map_err(|_| "stale")
    }
    pub fn stop(&self) {
        // Finishing this authentication root must not cancel the operation
        // that owns it. A successful create can still need a terminal login.
        self.stopped.store(true, Ordering::Release);
        let mut s = self.state.lock().unwrap();
        s.write = None;
        if let Some(q) = s.pending.take() {
            self.dismiss(q.id)
        }
    }
    pub fn interrupt(&self, id: RequestId) {
        let mut s = self.state.lock().unwrap();
        s.latest_interrupt = s.latest_interrupt.max(id.generation);
        if s.pending.take_if(|q| q.id == id).is_some() {
            self.dismiss(id)
        }
        s.write.take_if(|(r, _)| *r == id);
    }
    pub fn claim(&self, waiter: u64) -> bool {
        let mut s = self.state.lock().unwrap();
        s.write
            .take_if(|(id, _)| id.owner.serial == waiter)
            .is_some_and(|(_, deadline)| self.base.before_deadline(deadline) && self.live())
    }
    fn check(&self, id: RequestId, state: &State) -> Result<()> {
        if self.host.config.as_ref().is_some_and(|c| !c.valid()) && !state.authenticated {
            return Err("conflict");
        }
        if self.cancelled() || id.generation <= state.latest_interrupt {
            return Err("cancelled");
        }
        Ok(())
    }
    async fn question(&self, id: RequestId, key: Option<(&str, &str)>) -> Result<Prompt> {
        let (tx, rx) = oneshot::channel();
        {
            let mut s = self.state.lock().unwrap();
            self.check(id, &s)?;
            if s.pending.is_some() {
                return Err("busy");
            }
            let e = &self.host.target.host.endpoint;
            let mut fields = json!({"attempt":self.attempt,"ask":id.generation,
                "kind":if key.is_some(){"trust"}else{"password"},
                "address":e.address,"port":e.port,"user":e.username});
            if let Some((algorithm, fp)) = key {
                fields["algorithm"] = algorithm.into();
                fields["fingerprint"] = fp.into();
            }
            s.pending = Some(Question {
                id,
                trust: key.is_some(),
                tx,
            });
            (self.notify)("ask", fields);
        }
        rx.await.map_err(|_| "cancelled")
    }

    async fn verify(
        &self,
        id: RequestId,
        algorithm: &str,
        fingerprint: &str,
        legacy: Option<&str>,
        deadline: u64,
    ) -> Result<HostAnswer> {
        self.recheck().await?;
        let config = self.host.config.as_ref();
        let alias = config.and_then(|c| c.known_hosts.alias.as_deref());
        let key = configured_fingerprint_key(&self.host.target, alias);
        let (raw, _) = self.catalog.read(Block::Trust).await?;
        let trust = parse(raw.as_ref()).map_err(|_| "read")?;
        let stored = trust[&key].as_str();
        let system = if config.is_some() {
            Some(
                self.state
                    .lock()
                    .unwrap()
                    .system
                    .take()
                    .ok_or("unverified")?,
            )
        } else {
            None
        };
        let decision = host_key_decision(stored, fingerprint, legacy);
        if let HostKeyDecision::Changed { saved } = &decision {
            self.state.lock().unwrap().change = Some((saved.clone(), fingerprint.to_owned()));
        }
        let (ask, write) = verification(
            &decision,
            system,
            config.map_or("ask", |c| c.strict),
            config.is_none_or(|c| c.remember),
        )?;
        if ask
            && !matches!(
                self.question(id, Some((algorithm, fingerprint))).await?,
                Prompt::Trust(true)
            )
        {
            return Err("refused");
        }
        // The user may leave a question open while the source changes.
        // File I/O and waiting for a person always happen outside the lock.
        self.recheck().await?;
        if write {
            let mut next = self.catalog.writes.lock().await;
            if config.is_none() {
                self.catalog.reconnect_locked(&next, &self.host).await?;
            }
            {
                let mut s = self.state.lock().unwrap();
                self.check(id, &s)?;
                if !self.base.before_deadline(deadline) {
                    return Err("timeout");
                }
                s.write = Some((id, deadline));
            }
            let result = self
                .catalog
                .submit(
                    &mut next,
                    StoreEdit::TrustSet {
                        key,
                        expected: stored.map(str::to_owned),
                        waiter: Some(id.owner.serial),
                    },
                    &self.cancel,
                )
                .await;
            self.state.lock().unwrap().write = None;
            result?;
        }
        self.check(id, &self.state.lock().unwrap())?;
        Ok(HostAnswer::Verified {
            trusted: true,
            changed: false,
            notice: None,
        })
    }
    async fn respond(
        &self,
        id: RequestId,
        request: HostRequest,
        deadline: u64,
    ) -> Result<HostAnswer> {
        self.check(id, &self.state.lock().unwrap())?;
        match request {
            HostRequest::Prepare => Ok(HostAnswer::Commands {
                startup: None,
                login: String::new(),
                trust_wait: true,
            }),
            HostRequest::Route { jump: false, .. } => {
                let host = if self.host.config.is_some() {
                    self.recheck().await?;
                    self.host.clone()
                } else {
                    self.catalog.reconnect(&self.host).await?
                };
                Ok(HostAnswer::Route {
                    target: host.target,
                    epoch: 0,
                    lineage: host.lineage,
                })
            }
            HostRequest::Verify {
                jump: false,
                algorithm,
                fingerprint,
                legacy,
            } => {
                self.verify(id, &algorithm, &fingerprint, legacy.as_deref(), deadline)
                    .await
            }
            HostRequest::Authenticate { jump: false } if self.host.config.is_none() => {
                self.catalog.reconnect(&self.host).await?;
                let Prompt::Password(mut password) = self.question(id, None).await? else {
                    return Err("invalid");
                };
                self.catalog.reconnect(&self.host).await?;
                self.check(id, &self.state.lock().unwrap())?;
                Ok(HostAnswer::Password {
                    value: std::mem::take(&mut *password),
                })
            }
            HostRequest::Authenticated { .. } => {
                self.recheck().await?;
                let mut state = self.state.lock().unwrap();
                self.check(id, &state)?;
                state.authenticated = true;
                Ok(HostAnswer::Done)
            }
            HostRequest::Banner { jump: false, .. } => Ok(HostAnswer::Done),
            _ => Err("unsupported"),
        }
    }
    pub async fn reply(&self, id: RequestId, request: HostRequest, deadline: u64) -> HostAnswer {
        match self.respond(id, request, deadline).await {
            Ok(answer) => answer,
            Err(code) => {
                self.state.lock().unwrap().failure.get_or_insert(code);
                if matches!(code, "refused" | "changed") {
                    HostAnswer::Verified {
                        trusted: false,
                        changed: code == "changed",
                        notice: None,
                    }
                } else {
                    HostAnswer::Failed
                }
            }
        }
    }
}

/// Whether to ask and whether to persist. An existing pin is decisive
/// even if local files match or this configuration permits new hosts.
fn verification(
    decision: &HostKeyDecision,
    system: Option<Lookup>,
    strict: &str,
    remember: bool,
) -> Result<(bool, bool)> {
    if let Some(found) = system {
        if found.unsupported_ca {
            return Err("unverified");
        }
        match found.status {
            HostStatus::Changed => return Err("changed"),
            HostStatus::Revoked => return Err("revoked"),
            _ => (),
        }
    }
    match decision {
        HostKeyDecision::Changed { .. } => Err("changed"),
        HostKeyDecision::Trust => Ok((false, false)),
        HostKeyDecision::MigrateLegacy => Ok((false, remember)),
        HostKeyDecision::FirstUse if system.is_some_and(|r| r.status == HostStatus::Matches) => {
            Ok((false, false))
        }
        HostKeyDecision::FirstUse => match strict {
            "ask" => Ok((true, remember)),
            "yes" => Err("unverified"),
            "accept-new" | "no" => Ok((false, remember)),
            _ => Err("unsupported"),
        },
    }
}

#[test]
fn configured_trust_never_overrides_a_conflict() {
    use HostKeyDecision::*;
    let system = |status| {
        Some(Lookup {
            status,
            unsupported_ca: false,
        })
    };
    let matched = system(HostStatus::Matches);
    let changed = Changed {
        saved: String::new(),
    };
    for mode in ["ask", "yes", "accept-new", "no"] {
        assert_eq!(verification(&changed, matched, mode, true), Err("changed"));
        assert_eq!(
            verification(&Trust, system(HostStatus::Revoked), mode, true),
            Err("revoked")
        );
        assert_eq!(
            verification(&Trust, system(HostStatus::Changed), mode, true),
            Err("changed")
        );
        assert_eq!(
            verification(&FirstUse, matched, mode, true),
            Ok((false, false))
        );
    }
    let missing = system(HostStatus::Unknown);
    assert_eq!(
        verification(&FirstUse, missing, "ask", false),
        Ok((true, false))
    );
    assert_eq!(
        verification(&FirstUse, missing, "yes", true),
        Err("unverified")
    );
    assert_eq!(
        verification(&FirstUse, missing, "accept-new", true),
        Ok((false, true))
    );
    assert_eq!(verification(&FirstUse, None, "ask", true), Ok((true, true)));
}

#[test]
fn finishing_an_independent_login_does_not_cancel_its_command() {
    let kernel = Kernel::new();
    let catalog = Catalog::open(&kernel);
    let saved = draft(
        &json!({"address":"node","user":"user","tmux":true}),
        "host".into(),
    )
    .unwrap();
    let command = Arc::new(AtomicBool::new(false));
    let auth = Login::new(
        kernel.port.clone(),
        Catalog::saved(saved.record, 0).unwrap(),
        1,
        catalog,
        command.clone(),
        |_, _| {},
    );
    assert!(auth.live());
    auth.stop();
    assert!(!auth.live());
    assert!(!command.load(Ordering::Acquire));
}
