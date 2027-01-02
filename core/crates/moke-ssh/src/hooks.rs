// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The platform owns routes, trust decisions and credentials. The transport only asks for
//! authentication material after verifying the server key for the corresponding hop.

use crate::local::{ConfiguredAuth, LocalSsh, OpenFile};
use crate::{Credential, HostKeyInfo, HostKeyVerdict, HostKeys, SshError};
use std::{pin::Pin, sync::Arc};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hop {
    Jump,
    Target,
}

/// One lease for a local network gateway. Never format or log its credentials.
pub struct DialTicket {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
}

pub type Hook<T> = Pin<Box<dyn Future<Output = Result<T, SshError>> + Send>>;

/// The cleanup action must schedule the transfer or return immediately, even
/// when the future carrying its receipt is dropped.
type Finish = Box<dyn FnOnce(Arc<DialTicket>, bool) -> Hook<()> + Send + Sync>;
pub struct GatewayLease {
    ticket: Arc<DialTicket>,
    finish: Option<Finish>,
}
impl GatewayLease {
    pub fn new(ticket: DialTicket, finish: Finish) -> Self {
        Self {
            ticket: Arc::new(ticket),
            finish: Some(finish),
        }
    }
    pub(crate) fn ticket(&self) -> Arc<DialTicket> {
        self.ticket.clone()
    }
    pub(crate) fn complete(mut self, consumed: bool) -> Hook<()> {
        self.finish.take().unwrap()(self.ticket(), consumed)
    }
}
impl Drop for GatewayLease {
    fn drop(&mut self) {
        if let Some(finish) = self.finish.take() {
            drop(finish(self.ticket(), false));
        }
    }
}

/// Reads one password from the terminal for a verified hop. The argument
/// says whether the server rejected the preceding answer.
pub type PasswordPrompt = Box<dyn Fn(bool) -> Hook<Zeroizing<String>> + Send + Sync>;

/// What a server wants to know to let the user in, as it words it. The text
/// is not fit to be shown before control characters are taken out.
pub struct Question {
    /// What it says before its first question of a round.
    pub lead: String,
    pub prompt: String,
    /// The answer may be shown while it is typed.
    pub echo: bool,
}

/// What a connection does besides its result. A server that was sent a secret
/// could repeat it, so nothing that any server of the connection chose to say
/// is passed on from then on.
pub enum Report<'a> {
    /// A pinned connection stopped before authentication. This evidence
    /// never authorizes the connection that presented the new key.
    DifferentServer {
        expected: &'a str,
        presented: &'a str,
    },
    /// The system's error for the address or the name.
    System(&'a std::io::Error),
    /// The jump host opened no connection to the target. By its reason code.
    BeyondJump(&'a str),
    /// The two sides do not understand each other, as the library puts it. Not
    /// reported once a secret was sent, because it may quote the server.
    Protocol(&'a str),
    /// The server closed the connection. With its reason, before a secret was
    /// sent.
    Closed(Option<&'a str>),
    /// The server accepted the last password from `credentials`, as all it
    /// wants or as a first step. Not reported if anything else can have let the
    /// user in, such as another answer in the same conversation.
    PasswordAccepted,
}

pub trait AsyncHooks: Send + Sync + 'static {
    /// Called where it happens, before the result is returned.
    fn report(&self, _: Hop, _: Report<'_>) {}
    /// A configured hop checks both sources of trust before using its allowed methods.
    fn configured_auth(&self, _: Hop) -> Option<ConfiguredAuth> {
        None
    }
    /// Required for a configured hop. Called on the bounded file worker only.
    fn configured_files(&self, _: Hop) -> Option<Arc<OpenFile>> {
        None
    }
    /// Resolve a snapshot of this hop's settings without reading secrets.
    fn local_ssh(&self, _: Hop) -> Result<Option<LocalSsh>, SshError> {
        Ok(None)
    }
    /// Existing route pins take precedence over every local source of trust.
    fn check_pin(&self, _: Hop, _: &str) -> Result<(), SshError> {
        Ok(())
    }
    /// Revalidate the route after trust and before using local identities.
    fn before_local_auth(&self, _: Hop) -> Hook<()> {
        Box::pin(async { Ok(()) })
    }
    fn before_dial(&self, hop: Hop) -> Hook<()>;
    fn open_dial(&self, hop: Hop) -> Hook<Option<GatewayLease>>;
    fn dial_error(&self, ticket: Arc<DialTicket>) -> Hook<Option<String>>;
    fn verify_host_key(&self, hop: Hop, key: HostKeyInfo) -> Hook<HostKeyVerdict>;
    fn credentials(&self, hop: Hop, cancelled: Box<dyn Fn() -> bool + Send>) -> Hook<Credential>;
    /// Whether a refused password is asked for again on the same connection,
    /// while the server still takes one: through `credentials`, or in the
    /// terminal where it was asked for there. By default the login ends.
    fn retries(&self) -> bool {
        false
    }
    fn auth_banner(&self, hop: Hop, text: String) -> Hook<()>;
    /// Whether there is a terminal to ask the user in. By default there is
    /// none, so a wrapper has to pass this and `ask_user` on like the others.
    fn asks(&self) -> bool {
        false
    }
    /// The user's answer.
    fn ask_user(&self, _: Hop, _: Question) -> Hook<Zeroizing<String>> {
        Box::pin(async { Err(SshError::AuthInput) })
    }
}

/// Keeps a route to the servers it is for. A hop that shows another key ends
/// it before the host is asked to trust that key or for anything to
/// authenticate with.
pub struct Expecting {
    pub server: HostKeys,
    pub hooks: Arc<dyn AsyncHooks>,
}
impl Expecting {
    fn matches(&self, hop: Hop, presented: &str) -> bool {
        if self.server.shown_by(hop, presented) {
            return true;
        }
        let expected = match hop {
            Hop::Jump => self.server.jump.as_deref(),
            Hop::Target => Some(self.server.target.as_str()),
        };
        if let Some(expected) = expected.filter(|key| !key.is_empty() && !presented.is_empty()) {
            self.hooks.report(
                hop,
                Report::DifferentServer {
                    expected,
                    presented,
                },
            );
        }
        false
    }

    /// `hooks` for a route to `server`, or as they are for one to any server
    /// the host trusts.
    pub fn over(server: Option<HostKeys>, hooks: Arc<dyn AsyncHooks>) -> Arc<dyn AsyncHooks> {
        match server {
            Some(server) => Arc::new(Self { server, hooks }),
            None => hooks,
        }
    }
}
impl AsyncHooks for Expecting {
    fn configured_auth(&self, hop: Hop) -> Option<ConfiguredAuth> {
        self.hooks.configured_auth(hop)
    }
    fn configured_files(&self, hop: Hop) -> Option<Arc<OpenFile>> {
        self.hooks.configured_files(hop)
    }
    fn local_ssh(&self, hop: Hop) -> Result<Option<LocalSsh>, SshError> {
        self.hooks.local_ssh(hop)
    }
    fn check_pin(&self, hop: Hop, fingerprint: &str) -> Result<(), SshError> {
        if !self.matches(hop, fingerprint) {
            return Err(SshError::OtherHostKey);
        }
        self.hooks.check_pin(hop, fingerprint)
    }
    fn before_local_auth(&self, hop: Hop) -> Hook<()> {
        self.hooks.before_local_auth(hop)
    }
    fn verify_host_key(&self, hop: Hop, key: HostKeyInfo) -> Hook<HostKeyVerdict> {
        if !self.matches(hop, &key.fingerprint()) {
            return Box::pin(async { Err(SshError::OtherHostKey) });
        }
        self.hooks.verify_host_key(hop, key)
    }
    fn report(&self, hop: Hop, report: Report<'_>) {
        self.hooks.report(hop, report)
    }
    fn before_dial(&self, hop: Hop) -> Hook<()> {
        self.hooks.before_dial(hop)
    }
    fn open_dial(&self, hop: Hop) -> Hook<Option<GatewayLease>> {
        self.hooks.open_dial(hop)
    }
    fn dial_error(&self, ticket: Arc<DialTicket>) -> Hook<Option<String>> {
        self.hooks.dial_error(ticket)
    }
    fn credentials(&self, hop: Hop, cancelled: Box<dyn Fn() -> bool + Send>) -> Hook<Credential> {
        self.hooks.credentials(hop, cancelled)
    }
    fn retries(&self) -> bool {
        self.hooks.retries()
    }
    fn auth_banner(&self, hop: Hop, text: String) -> Hook<()> {
        self.hooks.auth_banner(hop, text)
    }
    fn asks(&self) -> bool {
        self.hooks.asks()
    }
    fn ask_user(&self, hop: Hop, question: Question) -> Hook<Zeroizing<String>> {
        self.hooks.ask_user(hop, question)
    }
}
