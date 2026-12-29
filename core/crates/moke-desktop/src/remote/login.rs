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
    Agent, Hop, IoKind, SshError,
    hooks::Fault,
    known_hosts::{HostStatus, Lookup},
    local::{ConfiguredAuth, Identities, LocalEvent, LocalSsh},
};
use std::sync::Mutex as Lock;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

pub enum Prompt {
    Trust(bool),
    Password(Zeroizing<String>),
    /// A password to save with the host once the server has accepted it.
    SavePassword(Zeroizing<String>),
}

impl Prompt {
    /// What the user entered for an `answer` command. `save` keeps a password
    /// with the host once the login has succeeded.
    pub fn entered(text: Zeroizing<String>, args: &Value) -> Self {
        if args["save"] == true {
            Self::SavePassword(text)
        } else {
            Self::Password(text)
        }
    }
}

/// What to write to the record of a hop once the whole login has succeeded.
/// It goes with the attempt otherwise, or once the server refuses the password.
pub(super) struct Keep {
    pub id: String,
    jump: bool,
    /// The password to save. Without it the saved one is noted as belonging
    /// to this route.
    pub password: Option<Zeroizing<String>>,
}

#[cfg(test)]
impl Keep {
    pub fn test(id: &str, password: &str) -> Self {
        Self {
            id: id.into(),
            jump: false,
            password: Some(password.to_owned().into()),
        }
    }
}

struct Question {
    id: RequestId,
    trust: bool,
    tx: oneshot::Sender<Prompt>,
}

struct ControlLogin {
    command: u64,
    cancelled: Arc<AtomicBool>,
    abort: Option<oneshot::Sender<()>>,
    deadline: Option<u64>,
}

/// What was said about the hop that failed. Kept for this attempt only.
struct Said {
    system: Option<std::io::ErrorKind>,
    beyond_jump: bool,
    text: String,
}

struct ChangedKey {
    key: String,
    saved: String,
    presented: String,
    jump: bool,
}

#[derive(Default)]
struct State {
    pending: Option<Question>,
    latest_interrupt: u64,
    write: Option<(RequestId, u64)>,
    system: Option<Lookup>,
    authenticated: bool,
    saved_password: Option<(String, u64)>,
    /// The hop with a password that the server has not decided on yet. True
    /// for the jump host.
    offered: Option<bool>,
    keep: Vec<Keep>,
    /// The server refused a password of this hop on this connection.
    refused: bool,
    confirmed: Vec<(String, u64)>,
    needs_credential: bool,
    form_answered: bool,
    control_needed: bool,
    control: Option<ControlLogin>,
    jump: bool,
    agent_problem: Option<&'static str>,
    failure: Option<&'static str>,
    said: Option<Said>,
    detail: Option<String>,
    /// A question was withdrawn before anybody answered it.
    unanswered: bool,
    change: Option<ChangedKey>,
}

pub struct Login {
    pub host: Host,
    pub attempt: u64,
    base: Port,
    pub(super) catalog: Arc<Catalog>,
    cancel: Arc<AtomicBool>,
    stopped: AtomicBool,
    pub(crate) cleanup: bool,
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
            cleanup: false,
            state: Default::default(),
            notify: Box::new(notify),
        })
    }
    /// The cleanup root can outlive the pane. It may reuse a saved
    /// credential on the verified route but must never open a new prompt.
    pub(super) fn guard(&self) -> Arc<Self> {
        Arc::new(Self {
            base: self.base.clone(),
            host: self.host.clone(),
            attempt: self.attempt + 1,
            catalog: self.catalog.clone(),
            cancel: Default::default(),
            stopped: AtomicBool::new(false),
            cleanup: true,
            state: Default::default(),
            notify: Box::new(|_, _| {}),
        })
    }

    pub fn port(self: &Arc<Self>) -> Result<Port> {
        let owner = Arc::downgrade(self);
        let base = self.base.clone().with_fault_report(Arc::new(
            move |op: OperationId, _: Hop, fault: Fault<'_>| {
                if let Some(login) = owner.upgrade().filter(|l| l.attempt == op.serial) {
                    login.heard(fault);
                }
            },
        ));
        let Some(config) = &self.host.config else {
            let target = self.host.target.clone();
            let use_agent = self.host.card["auth"] == "agent";
            let jump_agent = self.host.card["jump"]["auth"] == "agent";
            if !use_agent && !jump_agent {
                return Ok(base);
            }
            let owner = Arc::downgrade(self);
            let isolated = self
                .catalog
                .config
                .as_ref()
                .is_some_and(config::Source::isolated);
            // The terminal's port also serves its independent management logins.
            // Each one checks the captured route again before signing.
            return Ok(base.with_local_ssh(Arc::new(move |op, expected, hop| {
                if expected != &target {
                    return Err(SshError::Cancelled);
                }
                let jump = hop == Hop::Jump;
                if !(if jump { jump_agent } else { use_agent }) {
                    return Ok(None);
                }
                let owner = owner.clone();
                Ok(Some(LocalSsh {
                    known_hosts: Default::default(),
                    identities: Some(Identities {
                        agent: if isolated {
                            crate::config::isolated_agent()
                        } else {
                            Agent::System
                        },
                        files: Some(vec![]),
                        ..Default::default()
                    }),
                    report: Arc::new(move |event| {
                        let Some(login) = owner.upgrade().filter(|l| l.attempt == op.serial) else {
                            return;
                        };
                        let code = match event {
                            LocalEvent::AgentRefused => "agentRefused",
                            LocalEvent::AgentUnavailable => "agentUnavailable",
                            LocalEvent::AgentEmpty => "agentEmpty",
                            LocalEvent::Rejected { .. } => "keyRejected",
                            _ => return,
                        };
                        let mut state = login.state.lock().unwrap();
                        if state.jump == jump {
                            state.agent_problem = Some(code);
                        }
                    }),
                }))
            })));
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
        Ok(base.with_local_ssh(resolver).with_configured_ssh(source))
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
        } else {
            self.catalog.revalidate(&self.host).await?;
        }
        if self.live() { Ok(()) } else { Err("conflict") }
    }
    pub fn failure(&self, error: Option<&moke_ssh::SshError>) -> &'static str {
        use moke_ssh::SshError::*;
        let mut state = self.state.lock().unwrap();
        if matches!(error, Some(AuthFailed)) {
            self.reject_saved(&mut state);
        }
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
            Some(Dial { code }) => moke_domain::network::codes::NetCode::parse(code).as_str(),
            Some(AuthFailed) if self.host.config.is_none() => {
                let hop = if state.jump {
                    &self.host.card["jump"]
                } else {
                    &self.host.card
                };
                match hop["auth"].as_str() {
                    Some("key") => "keyRejected",
                    Some("agent") => state.agent_problem.unwrap_or("agentLogin"),
                    _ => "auth",
                }
            }
            Some(AuthFailed) => "auth",
            Some(AuthInput) => "authInput",
            Some(HostKeyChanged | OtherHostKey) => "changed",
            Some(HostKeyRejected) => "refused",
            Some(Io {
                kind: IoKind::UnknownHost,
            }) if state.authenticated
                && self.host.uses_mosh()
                && self.host.target.jump.is_some() =>
            {
                "moshResolve"
            }
            _ if state.authenticated => "opening",
            Some(Cancelled) if state.unanswered => "timeout",
            // A server may close the connection over one wrong password too
            // many, instead of refusing it.
            Some(Io {
                kind: IoKind::Reset,
            }) if state.refused && state.offered.is_some() => "auth",
            Some(Io { kind }) => self.unreached(*kind, &state),
            Some(Protocol { .. }) if state.said.as_ref().is_some_and(|s| s.beyond_jump) => {
                "beyondJump"
            }
            Some(Protocol { .. }) => "protocol",
            _ => "connect",
        })
    }

    pub(super) fn heard(&self, fault: Fault<'_>) {
        let said = Said::new(fault);
        if !said.text.trim().is_empty() {
            self.state.lock().unwrap().said = Some(said);
        }
    }

    #[cfg(test)]
    pub(super) fn dialing(&self, jump: bool) {
        self.state.lock().unwrap().jump = jump;
    }

    fn unreached(&self, kind: IoKind, state: &State) -> &'static str {
        use std::io::ErrorKind::{NetworkDown, NetworkUnreachable};
        let system = state.said.as_ref().and_then(|s| s.system);
        match kind {
            IoKind::Timeout => "connectTimeout",
            IoKind::UnknownHost => "unknownHost",
            _ if matches!(system, Some(NetworkDown | NetworkUnreachable)) => "networkUnreachable",
            IoKind::Refused if state.jump => "jumpRefused",
            IoKind::Refused => "hostRefused",
            IoKind::Unreachable if state.jump => "jumpUnreachable",
            IoKind::Unreachable => "hostUnreachable",
            // The target of a Telnet host speaks no SSH that could end.
            IoKind::Reset if self.host.target.host.telnet && !state.jump => "disconnected",
            IoKind::Reset => "reset",
            IoKind::Other => "connect",
        }
    }

    /// The session is over. Keep what explains `error` beyond its code.
    pub fn closed(&self, error: Option<&SshError>) {
        let mut state = self.state.lock().unwrap();
        state.detail = match (&state.said, error) {
            (Some(said), _) => Some(said.text.clone()),
            (_, Some(SshError::Protocol { reason })) => Some(legible(reason)),
            (
                _,
                Some(
                    error @ (SshError::Io {
                        kind: IoKind::Other,
                    }
                    | SshError::Dial { .. }
                    | SshError::Sftp { .. }),
                ),
            ) => Some(error.to_string()),
            // The message for a session that was logged in names no cause.
            (_, Some(error @ SshError::Io { .. })) if state.authenticated => {
                Some(error.to_string())
            }
            _ => None,
        };
    }

    /// The original words of the system, the library or the server, once the
    /// session is over. `None` when they add nothing to the message.
    pub fn detail(&self) -> Option<String> {
        self.state.lock().unwrap().detail.clone()
    }
    fn reject_saved(&self, state: &mut State) {
        if let Some((id, tag)) = state.saved_password.take() {
            self.catalog
                .rejected_passwords
                .lock()
                .unwrap()
                .insert(id, tag);
        }
    }

    pub(super) fn control_login_needed(&self, error: &SshError) {
        let mut state = self.state.lock().unwrap();
        if self.cancelled() {
            return;
        }
        if matches!(error, SshError::AuthFailed) {
            self.reject_saved(&mut state);
        }
        // A password/passphrase request can be handled by the host form.
        // A server conversation needs a fresh terminal login instead.
        let challenge = matches!(error, SshError::AuthInput) && !state.needs_credential;
        if challenge {
            state.failure = Some("controlChallenge");
        }
        if challenge || !state.control_needed {
            state.control_needed = !challenge;
            (self.notify)(
                "controlRequired",
                json!({"attempt":self.attempt,"challenge":challenge}),
            );
        }
    }

    pub fn controlling(&self) -> bool {
        self.state.lock().unwrap().control.is_some()
    }

    pub fn cancel_control(&self) {
        let mut state = self.state.lock().unwrap();
        if let Some(c) = &mut state.control
            && c.cancelled.load(Ordering::Acquire)
            && let Some(abort) = c.abort.take()
        {
            let _ = abort.send(());
        }
    }

    pub async fn login_control(
        &self,
        session: &moke_kernel::session::Session,
        command: u64,
        cancelled: Arc<AtomicBool>,
    ) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        {
            let mut state = self.state.lock().unwrap();
            if self.cancelled() || cancelled.load(Ordering::Acquire) {
                return Err("cancelled");
            }
            if !state.control_needed || state.control.is_some() || state.pending.is_some() {
                return Err("stale");
            }
            state.failure = None;
            state.control = Some(ControlLogin {
                command,
                cancelled,
                abort: Some(tx),
                deadline: None,
            });
        }
        let result = tokio::select! {
            biased;
            _ = session.stopping() => Err("closed"),
            _ = rx => Err("cancelled"),
            outcome = session.login_mosh_control() => outcome.map_err(|failure| match failure {
                moke_kernel::session::Unreached::Asks => "auth",
                moke_kernel::session::Unreached::OtherServer => "changed",
                _ => "connect",
            }),
        };
        let mut state = self.state.lock().unwrap();
        let expired = state
            .control
            .take()
            .and_then(|c| c.deadline)
            .is_some_and(|deadline| !self.base.before_deadline(deadline));
        if let Some(q) = state.pending.take() {
            self.dismiss(q.id);
        }
        if result.is_ok() {
            state.control_needed = false;
        }
        result.map_err(|error| match error {
            "closed" | "cancelled" => error,
            _ if expired => "timeout",
            _ => state.failure.take().unwrap_or(error),
        })
    }

    pub fn on_jump(&self) -> bool {
        self.state.lock().unwrap().jump
    }
    fn hop(&self, jump: bool) -> Result<&moke_domain::RouteHost> {
        if jump {
            self.host.target.jump.as_ref().ok_or("conflict")
        } else {
            Ok(&self.host.target.host)
        }
    }
    pub fn change(&self) -> Option<(String, String)> {
        self.state
            .lock()
            .unwrap()
            .change
            .as_ref()
            .map(|c| (c.saved.clone(), c.presented.clone()))
    }

    /// Only the rejected handshake identifies the record. The UI echoes
    /// the displayed value, never a storage key or a replacement fingerprint.
    pub async fn clear_fingerprint(
        &self,
        attempt: u64,
        jump: bool,
        saved: &str,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let mut guard = self.catalog.writes.lock().await;
        let key = {
            let s = self.state.lock().unwrap();
            let change = s.change.as_ref().ok_or("stale")?;
            if self.attempt != attempt
                || change.jump != jump
                || change.saved != saved
                || s.failure != Some("changed")
            {
                return Err("stale");
            }
            change.key.clone()
        };
        self.catalog.read(Block::Trust).await?;
        self.catalog
            .submit(
                &mut guard,
                StoreEdit::TrustSet {
                    key,
                    expected: Some(saved.to_owned()),
                    waiter: None,
                },
                cancel,
            )
            .await?;
        self.state.lock().unwrap().change = None;
        Ok(())
    }
    fn dismiss(&self, id: RequestId) {
        (self.notify)(
            "dismiss",
            json!({"attempt":self.attempt,"ask":id.generation}),
        );
    }
    pub fn answer(&self, attempt: u64, ask: u64, prompt: Prompt) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if attempt != self.attempt
            || self.cancelled()
            || s.control
                .as_ref()
                .is_some_and(|c| c.cancelled.load(Ordering::Acquire))
        {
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
        if matches!(prompt, Prompt::Password(_) | Prompt::SavePassword(_)) {
            if let Some(control) = &mut s.control {
                control.deadline = None;
            }
            s.form_answered = true;
        }
        q.tx.send(prompt).map_err(|_| "stale")
    }
    pub fn stop(&self) {
        // Finishing this authentication root must not cancel the operation
        // that owns it. A successful create can still need a terminal login.
        self.stopped.store(true, Ordering::Release);
        let mut s = self.state.lock().unwrap();
        s.write = None;
        s.keep.clear();
        if let Some(q) = s.pending.take() {
            self.dismiss(q.id)
        }
    }
    pub fn interrupt(&self, id: RequestId) {
        let mut s = self.state.lock().unwrap();
        s.latest_interrupt = s.latest_interrupt.max(id.generation);
        if s.pending.take_if(|q| q.id == id).is_some() {
            s.unanswered = true;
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
    async fn question(
        &self,
        id: RequestId,
        jump: bool,
        kind: &str,
        key: Option<(&str, &str)>,
        again: bool,
    ) -> Result<Prompt> {
        if self.cleanup {
            return Err("cancelled");
        }
        let (tx, rx) = oneshot::channel();
        {
            let mut s = self.state.lock().unwrap();
            self.check(id, &s)?;
            if s.authenticated && self.host.uses_mosh() && s.control.is_none() {
                if key.is_some() {
                    return Err("cancelled");
                }
                s.needs_credential = true;
                return Err("authInput");
            }
            if s.control
                .as_ref()
                .is_some_and(|c| c.cancelled.load(Ordering::Acquire))
            {
                return Err("cancelled");
            }
            if s.pending.is_some() {
                return Err("busy");
            }
            let e = &self.hop(jump)?.endpoint;
            let mut fields = json!({"attempt":self.attempt,"ask":id.generation,
                "kind":kind,"jump":jump,
                "address":e.address,"port":e.port,"user":e.username});
            if let Some(c) = &s.control {
                fields["command"] = c.command.into();
            }
            if again {
                fields["again"] = true.into();
            }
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
        jump: bool,
        algorithm: &str,
        fingerprint: &str,
        legacy: Option<&str>,
        deadline: u64,
    ) -> Result<HostAnswer> {
        self.recheck().await?;
        let config = self.host.config.as_ref();
        let alias = config.and_then(|c| c.known_hosts.alias.as_deref());
        let key = if jump {
            let e = &self.hop(true)?.endpoint;
            moke_domain::fingerprint_key(&e.address, e.port, None)
        } else {
            configured_fingerprint_key(&self.host.target, alias)
        };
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
        let mut writes_left = 2;
        let mut asked = false;
        // A record mismatch leaves the proof open for one new decision.
        // A physical version conflict consumes it. In either case a final
        // read may confirm the key, but never authorize another replacement.
        let unsaved = loop {
            let (raw, _) = self.catalog.read(Block::Trust).await?;
            let trust = parse(raw.as_ref()).map_err(|_| "read")?;
            let stored = trust[&key].as_str();
            let decision = host_key_decision(stored, fingerprint, legacy);
            {
                let mut state = self.state.lock().unwrap();
                self.check_verify(id, &state, deadline)?;
                if let HostKeyDecision::Changed { saved } = &decision {
                    state.change = Some(ChangedKey {
                        key: key.clone(),
                        saved: saved.clone(),
                        presented: fingerprint.to_owned(),
                        jump,
                    });
                }
            }
            let (ask, write) = verification(
                &decision,
                system,
                config.map_or("ask", |c| c.strict),
                config.is_none_or(|c| c.remember),
            )?;
            if write && writes_left == 0 {
                return Err("conflict");
            }
            if ask {
                // An earlier approval cannot be replayed after the pin changed.
                if asked {
                    return Err("conflict");
                }
                if !matches!(
                    self.question(id, jump, "trust", Some((algorithm, fingerprint)), false)
                        .await?,
                    Prompt::Trust(true)
                ) {
                    return Err("refused");
                }
                asked = true;
            }
            // The user may leave a question open while the source changes.
            self.recheck().await?;
            if !write {
                break false;
            }
            writes_left -= 1;
            let mut next = self.catalog.writes.lock().await;
            if config.is_none() {
                self.catalog.revalidate_locked(&next, &self.host).await?;
            }
            {
                let mut s = self.state.lock().unwrap();
                self.check_verify(id, &s, deadline)?;
                s.write = Some((id, deadline));
            }
            let result = self
                .catalog
                .submit_status(
                    &mut next,
                    StoreEdit::TrustSet {
                        key: key.clone(),
                        expected: stored.map(str::to_owned),
                        waiter: Some(id.owner.serial),
                    },
                    &self.cancel,
                )
                .await;
            self.state.lock().unwrap().write = None;
            drop(next);
            use StoreStatus::*;
            match result {
                Ok(Saved | AlreadyDone) => break false,
                Ok(NotSaved) => break decision == HostKeyDecision::FirstUse,
                Ok(Conflict) => (),
                Err("conflict") => writes_left = 0,
                Err(code) => return Err(code),
                Ok(Cancelled) => return Err("cancelled"),
                Ok(Unreadable) => return Err("read"),
                Ok(Busy) => return Err("busy"),
                Ok(
                    Invalid | Unchanged | Missing | Encryption | Io | Unknown | DuplicateName
                    | TailnetLimit | Unavailable,
                ) => return Err("write"),
            }
            self.recheck().await?;
        };
        let state = self.state.lock().unwrap();
        self.check_verify(id, &state, deadline)?;
        if unsaved {
            (self.notify)(
                "trustNotSaved",
                json!({"attempt": self.attempt, "jump": jump}),
            );
        }
        Ok(HostAnswer::Verified {
            trusted: true,
            changed: false,
            notice: None,
        })
    }
    fn check_verify(&self, id: RequestId, state: &State, deadline: u64) -> Result<()> {
        self.check(id, state)?;
        if !self.base.before_deadline(deadline) {
            return Err("timeout");
        }
        Ok(())
    }
    async fn authenticate(&self, id: RequestId, jump: bool) -> Result<HostAnswer> {
        self.recheck().await?;
        let hop = self.hop(jump)?;
        // Asked twice for one hop, the server refused what it got first.
        let again = {
            let mut state = self.state.lock().unwrap();
            let again = state.offered.take() == Some(jump);
            if again {
                state.refused = true;
                state.keep.retain(|k| k.jump != jump);
                state.confirmed.retain(|(id, _)| *id != hop.id);
                self.reject_saved(&mut state);
            }
            again
        };
        let mut answer = match &hop.auth {
            moke_domain::RouteAuth::Password => {
                let card = if jump {
                    &self.host.card["jump"]
                } else {
                    &self.host.card
                };
                if card["auth"] != "password" {
                    return Err("agentLogin");
                }
                let (mut pass, noted) = {
                    let guard = self.catalog.writes.lock().await;
                    let (rows, _) = self.catalog.hosts(&guard).await?;
                    saved_password(rows, &self.catalog.routes().await, hop)?
                };
                let (tag, rejected) = {
                    use std::hash::BuildHasher;
                    let saved = self.catalog.rejected_passwords.lock().unwrap();
                    let tag = saved.hasher().hash_one(&*pass);
                    (tag, saved.get(&hop.id) == Some(&tag))
                };
                let mut keep = None;
                if pass.is_empty() || rejected {
                    let input = match self.question(id, jump, "password", None, again).await? {
                        Prompt::Password(input) => input,
                        Prompt::SavePassword(input) => {
                            keep = (!input.is_empty()).then(|| Some(input.clone()));
                            input
                        }
                        Prompt::Trust(_) => return Err("invalid"),
                    };
                    if rejected && input == pass {
                        self.state
                            .lock()
                            .unwrap()
                            .confirmed
                            .push((hop.id.clone(), tag));
                    }
                    pass = input;
                } else {
                    self.state.lock().unwrap().saved_password = Some((hop.id.clone(), tag));
                    keep = (!noted).then_some(None);
                }
                let mut state = self.state.lock().unwrap();
                state.offered = Some(jump);
                if let Some(password) = keep.filter(|_| !self.cleanup) {
                    state.keep.push(Keep {
                        id: hop.id.clone(),
                        jump,
                        password,
                    });
                }
                (None, pass)
            }
            moke_domain::RouteAuth::Key { id: key_id, .. } => {
                let mut key = {
                    let guard = self.catalog.writes.lock().await;
                    self.catalog
                        .stored_keys(&guard)
                        .await?
                        .into_iter()
                        .find(|k| &k.record.id == key_id)
                        .ok_or("keyMissing")?
                        .record
                };
                let pem = Zeroizing::new(std::mem::take(&mut key.private_key_pem));
                let mut pass = Zeroizing::new(std::mem::take(&mut key.passphrase));
                if moke_ssh::keys::is_encrypted(&pem) {
                    if pass.is_empty() {
                        let Prompt::Password(input) =
                            self.question(id, jump, "passphrase", None, false).await?
                        else {
                            return Err("invalid");
                        };
                        pass = input;
                    }
                    // Keep local decryption errors distinct from server rejection.
                    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
                    let permit = SLOTS.acquire().await.map_err(|_| "cancelled")?;
                    self.check(id, &self.state.lock().unwrap())?;
                    tokio::task::spawn_blocking(move || {
                        let _permit = permit;
                        moke_ssh::keys::load_private_key(&pem, Some(&pass))
                            .map_err(keys::problem)?;
                        Ok::<_, &'static str>((Some(pem), pass))
                    })
                    .await
                    .map_err(|_| "invalidKey")??
                } else {
                    (Some(pem), pass)
                }
            }
            _ => return Err("unsupported"),
        };
        self.recheck().await?;
        self.check(id, &self.state.lock().unwrap())?;
        let pass = std::mem::take(&mut *answer.1);
        Ok(match answer.0 {
            Some(mut pem) => HostAnswer::Key {
                pem: std::mem::take(&mut *pem),
                passphrase: Some(pass),
            },
            None => HostAnswer::Password { value: pass },
        })
    }
    async fn respond(
        self: &Arc<Self>,
        id: RequestId,
        request: HostRequest,
        deadline: u64,
    ) -> Result<HostAnswer> {
        self.check(id, &self.state.lock().unwrap())?;
        if self.host.target.host.telnet
            && matches!(
                request,
                HostRequest::Verify { jump: false, .. } | HostRequest::Authenticate { jump: false }
            )
        {
            return Err("unsupported");
        }
        match request {
            HostRequest::Prepare => {
                let mut state = self.state.lock().unwrap();
                state.needs_credential = false;
                state.form_answered = false;
                state.confirmed.clear();
                Ok(HostAnswer::Commands {
                    startup: self.host.card["startupCommand"]
                        .as_str()
                        .filter(|s| {
                            !self.host.restoring && !s.is_empty() && self.host.card["tmux"] != true
                        })
                        .map(str::to_owned),
                    login: self.host.card["loginCommand"]
                        .as_str()
                        .filter(|_| !self.host.restoring)
                        .unwrap_or_default()
                        .to_owned(),
                    trust_wait: !self.host.target.host.telnet || self.host.target.jump.is_some(),
                })
            }
            HostRequest::Route { jump, .. } => {
                self.hop(jump)?;
                {
                    let mut state = self.state.lock().unwrap();
                    self.check(id, &state)?;
                    if state.jump != jump {
                        state.agent_problem = None;
                    }
                    state.saved_password = None;
                    state.offered = None;
                    state.refused = false;
                    state.keep.retain(|k| k.jump != jump);
                    state.said = None;
                    state.jump = jump;
                }
                let host = if self.host.config.is_some() {
                    self.recheck().await?;
                    self.host.clone()
                } else {
                    self.catalog.revalidate(&self.host).await?
                };
                self.check(id, &self.state.lock().unwrap())?;
                Ok(HostAnswer::Route {
                    target: host.target,
                    epoch: host.epoch,
                    lineage: host.lineage,
                })
            }
            HostRequest::Verify {
                jump,
                algorithm,
                fingerprint,
                legacy,
            } => {
                self.verify(
                    id,
                    jump,
                    &algorithm,
                    &fingerprint,
                    legacy.as_deref(),
                    deadline,
                )
                .await
            }
            HostRequest::Authenticate { jump } if self.host.config.is_none() => {
                if let Some(c) = &mut self.state.lock().unwrap().control {
                    c.deadline = Some(deadline);
                }
                self.authenticate(id, jump).await
            }
            HostRequest::Authenticated { .. } => {
                self.recheck().await?;
                let mut state = self.state.lock().unwrap();
                self.check(id, &state)?;
                state.saved_password = None;
                if !state.confirmed.is_empty() {
                    let mut rejected = self.catalog.rejected_passwords.lock().unwrap();
                    for (id, tag) in state.confirmed.drain(..) {
                        if rejected.get(&id) == Some(&tag) {
                            rejected.remove(&id);
                        }
                    }
                }
                state.authenticated = true;
                state.offered = None;
                state.said = None;
                let keep = std::mem::take(&mut state.keep);
                let entered = state.form_answered && self.host.uses_mosh();
                drop(state);
                if let Some(config) = &self.host.config {
                    config.finish();
                }
                if !keep.is_empty() {
                    // The terminal does not wait for the disk.
                    let login = self.clone();
                    tokio::spawn(async move {
                        let asked = keep.iter().any(|k| k.password.is_some());
                        let saved = login.catalog.keep_passwords(&login.host, keep).await;
                        if saved.is_err() && asked {
                            let event = json!({"attempt":login.attempt});
                            (login.notify)("passwordNotSaved", event);
                        }
                    });
                }
                Ok(if entered {
                    HostAnswer::FormAnswered
                } else {
                    HostAnswer::Done
                })
            }
            HostRequest::Banner { .. } => Ok(HostAnswer::Done),
            _ => Err("unsupported"),
        }
    }
    pub async fn reply(
        self: &Arc<Self>,
        id: RequestId,
        request: HostRequest,
        deadline: u64,
    ) -> HostAnswer {
        match self.respond(id, request, deadline).await {
            Ok(answer) => answer,
            Err("authInput") => HostAnswer::AuthInput,
            Err(code) => {
                let mut state = self.state.lock().unwrap();
                // Once the kernel has given up on a request, its own error
                // says why the connection ended.
                if id.generation > state.latest_interrupt || self.cancelled() {
                    state.failure.get_or_insert(code);
                }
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

impl Said {
    fn new(fault: Fault<'_>) -> Self {
        let (system, beyond_jump, text) = match fault {
            Fault::System(error) => (Some(error.kind()), false, error.to_string()),
            Fault::BeyondJump(reason) => (None, true, reason.to_owned()),
            Fault::Server(reason) => (None, false, reason.to_owned()),
        };
        Self {
            system,
            beyond_jump,
            text: legible(&text),
        }
    }
}

/// Text that a server may have chosen, on one line and without characters
/// that move or reorder what is around it.
fn legible(text: &str) -> String {
    let reorders = |c| {
        matches!(c, '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}')
    };
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|&c| !c.is_control() && !reorders(c))
        .take(600)
        .collect()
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
        None,
    )
    .unwrap();
    let command = Arc::new(AtomicBool::new(false));
    let auth = Login::new(
        kernel.port.clone(),
        Host {
            restoring: false,
            card: card(&saved, &[]),
            config: None,
            remembered: None,
            epoch: 0,
            lineage: 0,
            target: EffectiveTarget {
                host: route_host(&saved.record),
                jump: None,
                network: None,
            },
        },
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
