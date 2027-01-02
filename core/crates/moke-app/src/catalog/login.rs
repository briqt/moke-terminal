// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{HostKeyDecision, host_key_decision};
use moke_kernel::{
    control::RequestId,
    platform::{HostAnswer, HostRequest},
    port::{ConfiguredHop, ConfiguredSsh, Port, route_fingerprint_key},
};
use moke_ssh::{
    Hop, IoKind, SshError,
    hooks::Report,
    known_hosts::{HostStatus, Lookup},
    local::{ConfiguredAuth, Identities, LocalEvent, LocalSsh},
};
use std::sync::Mutex as Lock;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

failure_codes! { Failure, LOGIN_FAILURES;
    Revoked => "revoked",
    Unverified => "unverified",
    Conflict => "conflict",
    KeyRejected => "keyRejected",
    AgentLogin => "agentLogin",
    AgentEmpty => "agentEmpty",
    AgentRefused => "agentRefused",
    AgentUnavailable => "agentUnavailable",
    Auth => "auth",
    AuthInput => "authInput",
    Changed => "changed",
    Refused => "refused",
    MoshResolve => "moshResolve",
    Opening => "opening",
    Timeout => "timeout",
    ConnectTimeout => "connectTimeout",
    UnknownHost => "unknownHost",
    NetworkUnreachable => "networkUnreachable",
    JumpRefused => "jumpRefused",
    HostRefused => "hostRefused",
    JumpUnreachable => "jumpUnreachable",
    HostUnreachable => "hostUnreachable",
    Disconnected => "disconnected",
    Reset => "reset",
    Incompatible => "incompatible",
    BeyondJump => "beyondJump",
    Protocol => "protocol",
    Connect => "connect",
    RemoteUnsupported => "remoteUnsupported",
    MoshNoReply => "moshNoReply",
    MoshMissing => "moshMissing",
    MoshTimeout => "moshTimeout",
    MoshFailed => "moshFailed",
}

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

/// A password to save for a hop, once the server has accepted it and the whole
/// login has succeeded. It goes with the round of the login otherwise.
pub(super) struct Keep {
    pub jump: bool,
    pub password: Zeroizing<String>,
    /// The saved password when the login asked for this one.
    pub replaces: Version,
    /// The server took this very password, not just the login.
    pub accepted: bool,
}

/// What comes of a password once the server is about to get it.
struct Offer {
    keep: Option<Keep>,
    /// The saved password that is sent without a question.
    silent: Option<(String, u64)>,
    /// A saved password that was refused before and was entered again.
    confirmed: Option<(String, u64)>,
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

/// What was reported about a hop. Kept for this attempt only.
struct Said {
    jump: bool,
    kind: SaidKind,
    text: Option<String>,
}
#[derive(PartialEq)]
enum SaidKind {
    System(std::io::ErrorKind),
    BeyondJump,
    Protocol,
    Closed,
}

struct ChangedKey {
    revision: u64,
    key: String,
    saved: String,
    presented: String,
    jump: bool,
}

impl ChangedKey {
    fn current(&self, directory: &Directory) -> bool {
        directory.pin_revision(&self.key) == self.revision
    }
}

#[derive(Default)]
enum Comparison {
    #[default]
    None,
    Changed(ChangedKey),
    Cleared,
}

impl Comparison {
    fn pair(&self) -> Option<&ChangedKey> {
        match self {
            Self::Changed(c) => Some(c),
            Self::None | Self::Cleared => None,
        }
    }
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
    /// Counts the connections of this login, and what a control login starts
    /// and ends. An answer that comes late belongs to an earlier one.
    round: u64,
    keep: Vec<Keep>,
    /// For the request that reported the success of the login.
    saving: Option<(RequestId, Vec<Keep>)>,
    confirmed: Vec<(String, u64)>,
    needs_credential: bool,
    form_answered: bool,
    control_needed: bool,
    control_challenge: bool,
    // A coding override belongs to this connection, never to the saved host.
    telnet: Option<moke_kernel::session::TelnetCoding>,
    control: Option<ControlLogin>,
    jump: bool,
    /// The hop that has shown its key, so that it was reached.
    secured: Option<bool>,
    agent_problem: Option<Failure>,
    failure: Option<&'static str>,
    said: Option<Said>,
    detail: Option<String>,
    /// A question was withdrawn before anybody answered it.
    unanswered: bool,
    comparison: Comparison,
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
        catalog: Arc<impl CatalogOwner>,
        cancel: Arc<AtomicBool>,
        notify: impl Fn(&'static str, Value) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            base,
            host,
            attempt,
            catalog: catalog.catalog(),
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
        if self.host.local_ssh() {
            return Err("unsupported");
        }
        let owner = Arc::downgrade(self);
        let base = self.base.clone().with_reports(Arc::new(
            move |op: OperationId, hop: Hop, report: Report<'_>| {
                // A management operation uses another request ID on the
                // terminal's own port. Its failed pin belongs to this route.
                if let Some(login) = owner.upgrade()
                    && (login.attempt == op.serial
                        || matches!(report, Report::DifferentServer { .. }))
                {
                    login.heard(hop == Hop::Jump, report);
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
            let agent = self.catalog.agent;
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
                        agent: agent(),
                        files: Some(vec![]),
                        ..Default::default()
                    }),
                    report: Arc::new(move |event| {
                        let Some(login) = owner.upgrade().filter(|l| l.attempt == op.serial) else {
                            return;
                        };
                        let code = match event {
                            LocalEvent::AgentRefused => Failure::AgentRefused,
                            LocalEvent::AgentUnavailable => Failure::AgentUnavailable,
                            LocalEvent::AgentEmpty => Failure::AgentEmpty,
                            LocalEvent::Rejected { .. } => Failure::KeyRejected,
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
        if target.jump.is_some() != config.hop(true).is_some()
            || target.network.is_some()
            || self.host.card["mode"] != "native"
        {
            return Err("unsupported");
        }
        let root = OperationId {
            instance: self.base.instance(),
            serial: self.attempt,
        };
        let current = Arc::downgrade(self);
        let settings = |jump| {
            let hop = config.hop(jump)?;
            let config = config.clone();
            Some(ConfiguredHop {
                alias: hop.known_hosts.alias.clone(),
                remember: hop.remember,
                // Other orders and filters are left to the local client.
                auth: ConfiguredAuth {
                    text: config.login_text(self.catalog.chinese.load(Ordering::Relaxed))?,
                    public_key: true,
                    keyboard_interactive: true,
                    password: true,
                },
                open_file: Arc::new(move |path| config.open_file(jump, path)),
            })
        };
        let source = ConfiguredSsh {
            root,
            target: target.clone(),
            host: settings(false).ok_or("unsupported")?,
            jump: settings(true),
            current: Arc::new(move || current.upgrade().is_some_and(|login| login.live())),
        };
        let owner = Arc::downgrade(self);
        let resolver = Arc::new(
            move |op: OperationId, expected: &EffectiveTarget, hop: Hop| {
                let login = owner.upgrade().ok_or(SshError::Cancelled)?;
                if op != root || expected != &target || !login.live() {
                    return Err(SshError::Cancelled);
                }
                let jump = hop == Hop::Jump;
                let config = login.host.config.as_ref().ok_or(SshError::Callback)?;
                let settings = config.hop(jump).ok_or(SshError::Callback)?;
                let mut identities = settings.identities.clone();
                identities.login_notice =
                    config.missing_key_notice(jump, login.catalog.chinese.load(Ordering::Relaxed));
                let waiter = owner.clone();
                Ok(Some(LocalSsh {
                    known_hosts: settings.known_hosts.clone(),
                    identities: Some(identities),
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
                return Failure::Revoked.code();
            }
            if found.unsupported_ca {
                return Failure::Unverified.code();
            }
        }
        if self.host.config.as_ref().is_some_and(|c| !c.valid()) && !state.authenticated {
            return Failure::Conflict.code();
        }
        if let Some(code) = state.failure {
            return code;
        }
        let failure = match error {
            Some(Dial { code }) => {
                return moke_domain::network::codes::NetCode::parse(code).as_str();
            }
            Some(AuthFailed) if self.host.config.is_none() => {
                let hop = if state.jump {
                    &self.host.card["jump"]
                } else {
                    &self.host.card
                };
                match hop["auth"].as_str() {
                    Some("key") => Failure::KeyRejected,
                    Some("agent") => state.agent_problem.unwrap_or(Failure::AgentLogin),
                    _ => Failure::Auth,
                }
            }
            Some(AuthFailed) => Failure::Auth,
            Some(AuthInput) => Failure::AuthInput,
            Some(HostKeyChanged | OtherHostKey) => Failure::Changed,
            Some(HostKeyRejected) => Failure::Refused,
            Some(Io {
                kind: IoKind::UnknownHost,
            }) if state.authenticated
                && self.host.uses_mosh()
                && self.host.target.jump.is_some() =>
            {
                Failure::MoshResolve
            }
            _ if state.authenticated => Failure::Opening,
            Some(Cancelled) if state.unanswered => Failure::Timeout,
            Some(Io {
                kind: IoKind::Timeout,
            }) if state.secured == Some(state.jump) => Failure::Timeout,
            Some(Io { kind }) => self.unreached(*kind, &state),
            Some(NoCommonAlgorithm { .. }) => Failure::Incompatible,
            Some(Protocol { .. }) if matches!(&state.said, Some(s) if s.kind == SaidKind::BeyondJump) => {
                Failure::BeyondJump
            }
            Some(Protocol { .. }) => Failure::Protocol,
            _ => Failure::Connect,
        };
        failure.code()
    }

    pub(super) fn heard(&self, jump: bool, report: Report<'_>) {
        let mut state = self.state.lock().unwrap();
        let (kind, text) = match report {
            Report::DifferentServer {
                expected,
                presented,
            } => {
                if self.cleanup
                    || self.cancelled()
                    || state
                        .comparison
                        .pair()
                        .is_some_and(|c| c.current(&self.catalog.directory.borrow()))
                {
                    return;
                }
                let alias = self
                    .host
                    .config
                    .as_ref()
                    .and_then(|config| config.hop(jump))
                    .and_then(|hop| hop.known_hosts.alias.as_deref());
                let Some(key) = route_fingerprint_key(&self.host.target, jump, alias) else {
                    return;
                };
                state.comparison = Comparison::Changed(ChangedKey {
                    revision: self.catalog.directory.borrow().pin_revision(&key),
                    key,
                    saved: expected.into(),
                    presented: presented.into(),
                    jump,
                });
                if !state.authenticated {
                    state.jump = jump;
                    state.failure = Some("changed");
                }
                drop(state);
                self.catalog.comparisons.send_replace(());
                return;
            }
            Report::PasswordAccepted => {
                // A refused one is gone by the time the next one is given.
                for keep in state.keep.iter_mut().filter(|k| k.jump == jump) {
                    keep.accepted = true;
                }
                return;
            }
            // The first server to leave is why the others did.
            Report::Closed(_) if state.said.is_some() => return,
            Report::Closed(reason) => (SaidKind::Closed, reason.map(legible)),
            Report::System(e) => (SaidKind::System(e.kind()), Some(legible(&e.to_string()))),
            Report::BeyondJump(reason) => (SaidKind::BeyondJump, Some(legible(reason))),
            Report::Protocol(reason) => (SaidKind::Protocol, Some(legible(reason))),
        };
        let text = text.filter(|text| !text.trim().is_empty());
        state.said = Some(Said { jump, kind, text });
    }

    #[cfg(test)]
    pub(super) fn dialing(&self, jump: bool, secured: bool) {
        let mut state = self.state.lock().unwrap();
        (state.jump, state.secured) = (jump, secured.then_some(jump));
    }
    /// How many passwords it holds.
    #[cfg(test)]
    pub(super) fn holds(&self) -> usize {
        let state = self.state.lock().unwrap();
        state.keep.len() + state.saving.as_ref().map_or(0, |(_, keep)| keep.len())
    }

    fn unreached(&self, kind: IoKind, state: &State) -> Failure {
        use std::io::ErrorKind::{NetworkDown, NetworkUnreachable};
        let system = state.said.as_ref().and_then(|said| match said.kind {
            SaidKind::System(kind) => Some(kind),
            _ => None,
        });
        match kind {
            IoKind::Timeout => Failure::ConnectTimeout,
            IoKind::UnknownHost => Failure::UnknownHost,
            _ if matches!(system, Some(NetworkDown | NetworkUnreachable)) => {
                Failure::NetworkUnreachable
            }
            IoKind::Refused if state.jump => Failure::JumpRefused,
            IoKind::Refused => Failure::HostRefused,
            IoKind::Unreachable if state.jump => Failure::JumpUnreachable,
            IoKind::Unreachable => Failure::HostUnreachable,
            // The target of a Telnet host speaks no SSH that could end.
            IoKind::Reset if self.host.target.host.telnet && !state.jump => Failure::Disconnected,
            IoKind::Reset => Failure::Reset,
            IoKind::Other => Failure::Connect,
        }
    }

    /// The session is over, and with it what was still to be saved. Keep what
    /// was said about the hop that failed.
    pub fn closed(&self, error: Option<&SshError>) {
        let mut state = self.state.lock().unwrap();
        state.keep.clear();
        state.saving = None;
        state.detail = None;
        if state.authenticated {
            return;
        }
        if matches!(error, Some(SshError::HostKeyChanged))
            && let Some(at) = state.system.and_then(|lookup| lookup.conflict)
            && let Some(config) = self.host.config.as_ref().filter(|config| config.valid())
            && let Some(hop) = config.hop(state.jump)
            && let Some(path) = hop.user_host_files.get(at.file)
        {
            let line = at.line;
            let path = config::display_path(path);
            state.detail = Some(if self.catalog.chinese.load(Ordering::Relaxed) {
                format!(
                    "与 {path} 第 {line} 行的记录不符。确认服务器更换过密钥后，删除该行再重新连接。"
                )
            } else {
                format!(
                    "The host key differs from the record on line {line} of {path}. Confirm that the server changed its key before removing that line and reconnecting."
                )
            });
            return;
        }
        let Some(said) = &state.said else {
            return;
        };
        let (jump, text) = (said.jump, said.text.clone());
        if jump != state.jump {
            let lost = SshError::Io {
                kind: IoKind::Reset,
            };
            if said.kind != SaidKind::Closed || error != Some(&lost) {
                return;
            }
            // The connection to the other hop went through this one.
            state.jump = jump;
        }
        state.detail = text;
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
            state.control_challenge = challenge;
            (self.notify)(
                "controlRequired",
                json!({"attempt":self.attempt,"challenge":challenge}),
            );
        }
    }

    pub fn configure_telnet(
        &self,
        session: &moke_kernel::session::Session,
        args: &Value,
    ) -> Result<()> {
        if args["attempt"] != self.attempt {
            return Err("stale");
        }
        let coding = self.host.telnet_coding(args)?;
        session.configure(Arc::new(coding));
        self.state.lock().unwrap().telnet = Some(coding);
        Ok(())
    }

    pub fn describe_telnet(&self, body: &mut Value) {
        use moke_kernel::session::{TelnetBackspace, TelnetCharset};
        body["protocol"] = "telnet".into();
        if let Some(coding) = self.state.lock().unwrap().telnet {
            body["telnetCharset"] = match coding.charset {
                TelnetCharset::Utf8 => "UTF_8",
                TelnetCharset::Gb18030 => "GB18030",
            }
            .into();
            body["telnetBackspace"] = match coding.backspace {
                TelnetBackspace::Del => "DEL",
                TelnetBackspace::CtrlH => "CTRL_H",
            }
            .into();
        } else {
            body["telnetCharset"] = self.host.card["telnetCharset"].clone();
            body["telnetBackspace"] = self.host.card["telnetBackspace"].clone();
        }
    }

    /// The row can have been absent when the need for a login was first reported.
    pub fn repeat_control_notice(&self) {
        let state = self.state.lock().unwrap();
        if state.control_needed || state.control_challenge {
            (self.notify)(
                "controlRequired",
                json!({"attempt":self.attempt,"challenge":state.control_challenge}),
            );
        }
    }

    pub fn controlling(&self) -> bool {
        self.state.lock().unwrap().control.is_some()
    }

    pub fn cancel_control(&self) {
        let mut state = self.state.lock().unwrap();
        if !state.control_cancelled() {
            return;
        }
        state.saving = None;
        if let Some(abort) = state.control.as_mut().and_then(|c| c.abort.take()) {
            let _ = abort.send(());
        }
    }

    pub async fn login_control(
        &self,
        session: &moke_kernel::session::Session,
        command: u64,
        cancelled: Arc<AtomicBool>,
    ) -> Result<()> {
        let rx = self.begin_control(command, cancelled)?;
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
        self.end_control(result)
    }
    pub(super) fn begin_control(
        &self,
        command: u64,
        cancelled: Arc<AtomicBool>,
    ) -> Result<oneshot::Receiver<()>> {
        let (tx, rx) = oneshot::channel();
        let mut state = self.state.lock().unwrap();
        if self.cancelled() || cancelled.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        if !state.control_needed || state.control.is_some() || state.pending.is_some() {
            return Err("stale");
        }
        state.failure = None;
        state.next_round();
        state.control = Some(ControlLogin {
            command,
            cancelled,
            abort: Some(tx),
            deadline: None,
        });
        Ok(rx)
    }
    pub(super) fn end_control(&self, result: Result<()>) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let expired = state
            .control
            .take()
            .and_then(|c| c.deadline)
            .is_some_and(|deadline| !self.base.before_deadline(deadline));
        if let Some(q) = state.pending.take() {
            self.dismiss(q.id);
        }
        state.next_round();
        if result.is_ok() {
            state.control_needed = false;
            state.control_challenge = false;
        } else {
            state.saving = None;
        }
        result.map_err(|error| match error {
            "closed" | "cancelled" => error,
            _ if expired => "timeout",
            _ => state.failure.take().unwrap_or(error),
        })
    }

    pub fn on_jump(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.comparison.pair().map_or(state.jump, |c| c.jump)
    }
    fn hop(&self, jump: bool) -> Result<&moke_domain::RouteHost> {
        if jump {
            self.host.target.jump.as_ref().ok_or("conflict")
        } else {
            Ok(&self.host.target.host)
        }
    }
    /// Only the window queues session snapshots. Read both sources at the
    /// point of publication and keep them stable through deduplication and
    /// enqueue. The callback must not wait for the UI or reenter the catalog.
    pub fn publish_connection(
        &self,
        mut row: Value,
        link: Option<&sessions::Link>,
        ended: bool,
        publish: impl FnOnce(Value),
    ) {
        if self.host.local_ssh() {
            row["localSsh"] = true.into();
        }
        let alternative = if ended {
            self.alternative(row["reason"].as_str().unwrap_or(""), link)
        } else {
            None
        };
        let state = self.state.lock().unwrap();
        let directory = self.catalog.directory.borrow();
        if directory.show_endpoint(&self.host) {
            row["endpoint"] = self.host.endpoint_label().into();
        }
        row["jump"] = state.jump.into();
        if ended && let Some(reason) = directory.problem(&self.host) {
            row["reason"] = reason.into();
            row["jump"] = false.into();
            row["failureDetail"] = Value::Null;
        } else if let Some(c) = state.comparison.pair().filter(|c| c.current(&directory)) {
            row["oldFingerprint"] = c.saved.clone().into();
            row["newFingerprint"] = c.presented.clone().into();
            row["jump"] = c.jump.into();
        } else if ended
            && row["reason"] == "changed"
            && !matches!(state.comparison, Comparison::None)
        {
            // A system policy rejection without a saved comparison stays visible.
            row["reason"] = if matches!(state.comparison, Comparison::Cleared) {
                "clearedPin"
            } else {
                "disconnected"
            }
            .into();
            row["failureDetail"] = Value::Null;
            row["jump"] = false.into();
        } else if let Some(other) = alternative {
            row["alternative"] = other.into();
        }
        publish(row);
    }

    pub fn change(&self) -> Option<(String, String)> {
        self.state
            .lock()
            .unwrap()
            .comparison
            .pair()
            .filter(|c| c.current(&self.catalog.directory.borrow()))
            .map(|c| (c.saved.clone(), c.presented.clone()))
    }

    /// What this attempt found out says nothing about a later one that never began.
    pub fn forget(&self) {
        let mut state = self.state.lock().unwrap();
        state.comparison = Comparison::None;
        state.detail = None;
        state.jump = false;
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
        if let Some(code) = self.catalog.directory.borrow().problem(&self.host) {
            return Err(code);
        }
        let (key, revision, presented) = {
            let s = self.state.lock().unwrap();
            let change = s.comparison.pair().ok_or("stale")?;
            if self.attempt != attempt
                || change.jump != jump
                || change.saved != saved
                || (!s.authenticated && s.failure != Some("changed"))
            {
                return Err("stale");
            }
            (
                change.key.clone(),
                change.revision,
                change.presented.clone(),
            )
        };
        let (bytes, _) = self.catalog.read(Block::Trust).await?;
        let pins = parse(bytes.as_ref()).map_err(|_| "read")?;
        // Comparing the bytes alone cannot distinguish a key trusted again
        // since the comparison was shown. Keep an absent record idempotent.
        let current = &pins[&key];
        if !current.is_null() && self.catalog.directory.borrow().pin_revision(&key) != revision {
            return Err("stale");
        }
        // A secondary connection compares with the original session's key.
        // Another tab may already have trusted this peer before the report.
        let already_trusted = current.as_str() == Some(&presented);
        if !already_trusted {
            if !current.is_null() && current.as_str() != Some(saved) {
                return Err("stale");
            }
            self.catalog
                .submit(
                    &mut guard,
                    StoreEdit::TrustSet {
                        key: key.clone(),
                        expected: Some(saved.to_owned()),
                        waiter: None,
                    },
                    cancel,
                )
                .await?;
        }
        let mut state = self.state.lock().unwrap();
        // Publishing the write can already have allowed a new comparison.
        if state
            .comparison
            .pair()
            .is_some_and(|c| c.key == key && c.revision == revision)
        {
            state.comparison = if already_trusted {
                Comparison::None
            } else {
                Comparison::Cleared
            };
            drop(state);
            // The directory wakeup can precede this attempt's own result.
            self.catalog.comparisons.send_replace(());
        }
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
        self.end(false)
    }
    /// Like `stop` for an operation that is done, whose login may still have
    /// passwords to save.
    pub fn finish(&self) {
        self.end(true)
    }
    fn end(&self, saves: bool) {
        // Finishing this authentication root must not cancel the operation
        // that owns it. A successful create can still need a terminal login.
        self.stopped.store(true, Ordering::Release);
        let mut s = self.state.lock().unwrap();
        s.write = None;
        if !saves {
            s.saving = None;
        }
        s.next_round();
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
        s.saving.take_if(|(r, _)| *r == id);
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
            if s.control_cancelled() {
                return Err("cancelled");
            }
            if s.pending.is_some() {
                return Err("busy");
            }
            let e = &self.hop(jump)?.endpoint;
            let mut fields = json!({"attempt":self.attempt,"ask":id.generation,
                "kind":kind,"jump":jump,
                "address":e.address,"port":e.port,"user":e.username});
            if (jump || self.host.target.jump.is_none())
                && let Some(name) = self.host.card["networkName"].as_str()
            {
                fields["networkName"] = name.into();
            }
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
        let config = match &self.host.config {
            Some(config) => Some(config.hop(jump).ok_or("conflict")?),
            None => None,
        };
        let alias = config.and_then(|c| c.known_hosts.alias.as_deref());
        let key = route_fingerprint_key(&self.host.target, jump, alias).ok_or("conflict")?;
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
            let revision = self.catalog.directory.borrow().pin_revision(&key);
            let (raw, _) = self.catalog.read(Block::Trust).await?;
            // A durable edit may already be readable before its notification.
            // Let the writer finish publishing, then retry only this key.
            {
                let _guard = self.catalog.writes.lock().await;
                self.check_verify(id, &self.state.lock().unwrap(), deadline)?;
                if revision != self.catalog.directory.borrow().pin_revision(&key) {
                    continue;
                }
            }
            let trust = parse(raw.as_ref()).map_err(|_| "read")?;
            let stored = trust[&key].as_str();
            let decision = host_key_decision(stored, fingerprint, legacy);
            {
                let mut state = self.state.lock().unwrap();
                self.check_verify(id, &state, deadline)?;
                if let HostKeyDecision::Changed { saved } = &decision {
                    state.comparison = Comparison::Changed(ChangedKey {
                        revision,
                        key: key.clone(),
                        saved: saved.clone(),
                        presented: fingerprint.to_owned(),
                        jump,
                    });
                    self.catalog.comparisons.send_replace(());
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
        let (round, again) = {
            let mut state = self.state.lock().unwrap();
            let again = state.offered.take() == Some(jump);
            if again {
                state.keep.retain(|k| k.jump != jump);
                state.confirmed.retain(|(id, _)| *id != hop.id);
                self.reject_saved(&mut state);
            }
            (state.round, again)
        };
        let mut offer = None;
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
                let (mut pass, replaces) = {
                    let guard = self.catalog.writes.lock().await;
                    let (rows, _) = self.catalog.hosts(&guard).await?;
                    self.catalog
                        .saved_password(rows, &self.catalog.routes().await, hop)?
                };
                let (tag, rejected) = {
                    use std::hash::BuildHasher;
                    let saved = self.catalog.rejected_passwords.lock().unwrap();
                    let tag = saved.hasher().hash_one(&*pass);
                    (tag, saved.get(&hop.id) == Some(&tag))
                };
                let mut next = Offer {
                    keep: None,
                    silent: None,
                    confirmed: None,
                };
                if pass.is_empty() || rejected {
                    let input = match self.question(id, jump, "password", None, again).await? {
                        Prompt::Password(input) => input,
                        Prompt::SavePassword(input) => {
                            next.keep = (!input.is_empty()).then(|| Keep {
                                jump,
                                password: input.clone(),
                                replaces,
                                accepted: false,
                            });
                            input
                        }
                        Prompt::Trust(_) => return Err("invalid"),
                    };
                    next.confirmed = (rejected && input == pass).then(|| (hop.id.clone(), tag));
                    pass = input;
                } else {
                    next.silent = Some((hop.id.clone(), tag));
                }
                offer = Some(next);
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
        {
            let mut state = self.state.lock().unwrap();
            self.check(id, &state)?;
            if state.round != round {
                return Err("cancelled");
            }
            if let Some(offer) = offer {
                state.offered = Some(jump);
                state.saved_password = offer.silent;
                state.keep.extend(offer.keep);
                state.confirmed.extend(offer.confirmed);
            }
        }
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
                    state.said = None;
                    state.jump = jump;
                    // A connection starts with its first hop.
                    if jump || self.host.target.jump.is_none() {
                        state.next_round();
                    }
                    state.keep.retain(|k| k.jump != jump);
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
            // Why the network in front of the first hop did not get there. The
            // kernel ends the dial with the code that comes back.
            HostRequest::Diagnostic { code, .. } => Ok(HostAnswer::Failure {
                message: String::new(),
                code: Some(code),
            }),
            HostRequest::Verify {
                jump,
                algorithm,
                fingerprint,
                legacy,
            } => {
                self.state.lock().unwrap().secured = Some(jump);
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
                state.saving = (!keep.is_empty()).then_some((id, keep));
                let entered = state.form_answered && self.host.uses_mosh();
                drop(state);
                if let Some(config) = &self.host.config {
                    config.finish();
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
    /// Whether the kernel has accepted the answer to `id`. If that told it that
    /// the login succeeded, save the passwords, or else let go of them. The
    /// terminal does not wait for the disk.
    pub fn settled(self: &Arc<Self>, id: RequestId, accepted: bool) {
        let hops: Vec<_> = {
            let mut state = self.state.lock().unwrap();
            if !accepted {
                state.saving.take_if(|(request, _)| *request == id);
            }
            match &state.saving {
                Some((request, keep)) if *request == id => {
                    keep.iter().map(|k| (k.jump, k.replaces)).collect()
                }
                _ => return,
            }
        };
        let login = self.clone();
        tokio::spawn(async move {
            let commit = || login.commit(id);
            let unsaved = login.catalog.save_passwords(&login.host, &hops, commit);
            for jump in unsaved.await {
                let event = json!({"attempt":login.attempt,"jump":jump});
                (login.notify)("passwordNotSaved", event);
            }
        });
    }
    /// The one point at which the passwords of a login are given up for saving.
    /// Whatever ends the login takes them away under the same lock before.
    fn commit(&self, id: RequestId) -> Option<Vec<Keep>> {
        let mut state = self.state.lock().unwrap();
        if self.cancel.load(Ordering::Acquire) || state.control_cancelled() {
            state.saving = None;
        }
        let (_, keep) = state.saving.take_if(|(request, _)| *request == id)?;
        Some(keep)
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

impl State {
    fn control_cancelled(&self) -> bool {
        let control = self.control.as_ref();
        control.is_some_and(|c| c.cancelled.load(Ordering::Acquire))
    }
    fn next_round(&mut self) {
        self.round += 1;
        self.keep.clear();
    }
}

/// Text that a server may have chosen, on one line and without characters
/// that move or reorder what is around it.
fn legible(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|&c| !moke_ssh::local::unsafe_for_prompt(c))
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
            conflict: None,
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
