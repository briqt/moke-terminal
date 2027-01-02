// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A single-use connection attempt and its authenticated route.

pub(crate) mod signing;

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use crate::channel::Submission;
use crate::exec::CommandError;
use crate::hooks::{AsyncHooks, Report};
use crate::known_hosts::{HostStatus, Records};
use crate::local::{LocalEvent, LocalSsh};
use crate::runtime::SshExecutor;
use russh::Channel;
use russh::client::{self, Handle};
use russh::keys::PublicKeyOrCertificate;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{Semaphore, watch};
use tokio::time::{Instant, timeout, timeout_at};

use crate::dial::{self, CONNECT_TIMEOUT};
use crate::{ExecChannel, Hop, HostKeyInfo, HostKeyVerdict, HostKeys, IoKind, SshError, auth};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const SUBMISSION_TIMEOUT: Duration = Duration::from_secs(5);
const TRUST_TIMEOUT: Duration = Duration::from_secs(150);
const KEEPALIVE: Duration = Duration::from_secs(30);

/// How long a terminal waits for the probe beside it. That takes about three
/// round trips and the time its script runs; opening the first channel shows
/// how long a round trip is on this route.
fn probe_limit(trip: Duration) -> Duration {
    (trip * 5).clamp(Duration::from_secs(3), Duration::from_secs(10))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
}

/// Read once per hop, after key exchange. Deliberately not printable.
pub enum Credential {
    Password(String),
    /// No password is stored. Ask only if this server accepts passwords.
    PromptPassword(crate::hooks::PasswordPrompt),
    Key {
        pem: String,
        passphrase: Option<String>,
    },
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConnectOptions {
    pub keepalive: bool,
    pub trust_wait: bool,
}

/// A one-way signal shared by the caller, session task and any open channels.
#[derive(Clone)]
pub(crate) struct Stop(watch::Sender<bool>);

impl Stop {
    pub(crate) fn new() -> Self {
        Self(watch::Sender::new(false))
    }

    pub(crate) fn cancel(&self) {
        self.cancel_once();
    }

    pub(crate) fn cancel_once(&self) -> bool {
        !self.0.send_replace(true)
    }

    pub(crate) fn stopped(&self) -> bool {
        *self.0.borrow()
    }

    pub(crate) async fn cancelled(&self) {
        let mut rx = self.0.subscribe();
        let _ = rx.wait_for(|closed| *closed).await;
    }
}

/// Evidence from one hop. EOF on a forwarded stream can also mean
/// that the jump or the local network provider has gone away.
#[derive(Default)]
struct PeerEnd {
    socket: AtomicBool,
    disconnect: AtomicBool,
}

impl PeerEnd {
    fn closed_by_peer(&self, direct: bool) -> bool {
        self.disconnect.load(Ordering::Acquire) || (direct && self.socket.load(Ordering::Acquire))
    }
}

/// Key exchange runs in a separate task. Dropping the connect future alone cannot
/// wake that task if it is already blocked reading or writing the underlying stream.
struct Transport<S> {
    inner: S,
    peer_end: Arc<PeerEnd>,
    received: Arc<AtomicU64>,
    cancelled: Pin<Box<dyn Future<Output = ()> + Send>>,
}

impl<S> Transport<S> {
    fn new(inner: S, stop: Stop, received: Arc<AtomicU64>, peer_end: Arc<PeerEnd>) -> Self {
        Self {
            inner,
            peer_end,
            received,
            cancelled: Box::pin(async move { stop.cancelled().await }),
        }
    }

    // Record the OS result before the SSH error conversion combines local
    // aborts and broken pipes with peer resets. Even shutdown can fail
    // before the SSH handler is called.
    fn note_reset<T>(&self, result: &Poll<io::Result<T>>) {
        if matches!(result, Poll::Ready(Err(e)) if e.kind() == io::ErrorKind::ConnectionReset) {
            self.peer_end.socket.store(true, Ordering::Release);
        }
    }

    fn check(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        if self.cancelled.as_mut().poll(cx).is_ready() {
            // The session may poll shutdown after a failed read.
            self.cancelled = Box::pin(std::future::ready(()));
            Err(io::ErrorKind::ConnectionAborted.into())
        } else {
            Ok(())
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Transport<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check(cx)?;
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = result {
            let bytes = buf.filled().len() - before;
            if bytes != 0 {
                self.received.fetch_add(bytes as u64, Ordering::Relaxed);
            } else if buf.remaining() != 0 {
                // The packet reader will turn this EOF into UnexpectedEof.
                self.peer_end.socket.store(true, Ordering::Release);
            }
        } else {
            self.note_reset(&result);
        }
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Transport<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check(cx)?;
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        self.note_reset(&result);
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.check(cx)?;
        let result = Pin::new(&mut self.inner).poll_flush(cx);
        self.note_reset(&result);
        result
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.check(cx).is_err() {
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// How many opens for files may wait for an answer on one connection. Each is
/// kept until then, as a channel that opens late has to be closed. Servers
/// answer within a round trip, so a few are enough for everything that reads
/// or sends files at a time. Any more wait without asking the server.
const FILE_OPENINGS: usize = 4;

/// Whoever waits for files. Gives the channel up when dropped, at any stage.
struct Waiting(Option<Stop>);
impl Waiting {
    fn served(mut self) {
        self.0 = None;
    }
}
impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(closed) = &self.0 {
            closed.cancel();
        }
    }
}

/// A forwarding channel that did not open, and why the server refused it.
struct Unopened {
    error: SshError,
    refusal: Option<String>,
}
impl From<SshError> for Unopened {
    fn from(error: SshError) -> Self {
        Self {
            error,
            refusal: None,
        }
    }
}

/// Why a server opened no channel, by its reason code alone.
fn refusal(error: &russh::Error) -> Option<String> {
    let russh::Error::ChannelOpenFailure(failure) = error else {
        return None;
    };
    Some(match failure.code() {
        1..=4 => failure.description().to_owned(),
        code => format!("Reason code {code}"),
    })
}

struct LocalTrust {
    records: Records,
    report: Arc<dyn Fn(LocalEvent) + Send + Sync>,
}

fn algorithms(local: Option<&LocalTrust>) -> russh::Preferred {
    let mut preferred = crate::hostkey::preferred();
    if let Some(trust) = local {
        trust.records.prefer(&mut preferred);
    }
    preferred
}

struct ClientHandler {
    peer_end: Arc<PeerEnd>,
    local: Option<LocalTrust>,
    hooks: Arc<dyn AsyncHooks>,
    hop: Hop,
    stop: Stop,
    disconnected: Stop,
    approval: Arc<AtomicBool>,
    banner_failed: Arc<AtomicBool>,
    kex: Arc<OnceLock<String>>,
    /// How the server names its software.
    server: Arc<OnceLock<Vec<u8>>>,
    /// The key the host trusted.
    host_key: Arc<OnceLock<String>>,
    /// A server of this connection was sent a secret.
    disclosed: Arc<AtomicBool>,
}

impl Drop for ClientHandler {
    fn drop(&mut self) {
        // Both hops share this notification. A remote disconnect must not
        // turn a channel's transport error into a local cancellation.
        self.disconnected.cancel();
    }
}

impl client::Handler for ClientHandler {
    type Error = SshError;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, SshError> {
        let info = HostKeyInfo::from_server_key(key);
        let hooks = self.hooks.clone();
        let hop = self.hop;
        let fingerprint = info.fingerprint();
        if let Some(local) = &self.local {
            hooks.check_pin(hop, &fingerprint)?;
            let signer = match key {
                PublicKeyOrCertificate::PublicKey { .. } => None,
                PublicKeyOrCertificate::Certificate(cert) => cert
                    .signature_key()
                    .fingerprint(ssh_key::HashAlg::Sha256)
                    .sha256(),
            };
            let lookup = local.records.lookup(&info, signer);
            (local.report)(LocalEvent::Host(lookup));
            let configured = hooks.configured_auth(hop).is_some();
            if configured && lookup.unsupported_ca {
                return Err(SshError::HostKeyRejected);
            }
            match lookup.status {
                HostStatus::Revoked => return Err(SshError::HostKeyRejected),
                HostStatus::Changed => return Err(SshError::HostKeyChanged),
                HostStatus::Matches if !configured => {
                    self.host_key.get_or_init(|| fingerprint);
                    return Ok(true);
                }
                // A local match cannot overrule an application pin.
                HostStatus::Matches | HostStatus::Unknown => (),
            }
        }
        let verdict = tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Err(SshError::Cancelled),
            result = hooks.verify_host_key(hop,info) => result?,
        };
        match verdict {
            HostKeyVerdict::Trust => {
                self.host_key.get_or_init(|| fingerprint);
                Ok(true)
            }
            HostKeyVerdict::Reject => Err(SshError::HostKeyRejected),
            HostKeyVerdict::Changed => Err(SshError::HostKeyChanged),
        }
    }

    async fn disconnected(
        &mut self,
        reason: client::DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        match reason {
            client::DisconnectReason::ReceivedDisconnect(info) => {
                self.peer_end.disconnect.store(true, Ordering::Release);
                let text: String = info
                    .message
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(512)
                    .collect();
                let quotable = !self.disclosed.load(Ordering::Acquire);
                self.hooks
                    .report(self.hop, Report::Closed(quotable.then_some(&text)));
                if let Some(local) = &self.local {
                    (local.report)(LocalEvent::Disconnected(text));
                }
                Ok(())
            }
            client::DisconnectReason::Error(error) => Err(error),
        }
    }

    async fn kex_done(
        &mut self,
        _: Option<&[u8]>,
        names: &russh::Names,
        session: &mut client::Session,
    ) -> Result<(), SshError> {
        self.kex.get_or_init(|| names.kex.as_ref().to_owned());
        self.server.get_or_init(|| session.remote_sshid().to_vec());
        Ok(())
    }

    async fn auth_banner(&mut self, banner: &str, _: &mut client::Session) -> Result<(), SshError> {
        if !self.approval.load(Ordering::Acquire) {
            return Ok(());
        }
        let hooks = self.hooks.clone();
        let hop = self.hop;
        let text = banner.to_owned();
        tokio::select! {
            biased;
            _ = self.stop.cancelled() => Err(SshError::Cancelled),
            result = hooks.auth_banner(hop,text) => {
                if result.is_err() {
                    // The authentication handle receives a generic rejection when the handler exits.
                    self.banner_failed.store(true, Ordering::Release);
                    return Err(SshError::Callback);
                }
                Ok(())
            },
        }
    }
}

/// Scoped guard for both the pending handshake and the live session. The target
/// must be retired before the transport carrying its direct channel.
struct Route {
    target: Stop,
    jump: Stop,
}

impl Drop for Route {
    fn drop(&mut self) {
        self.target.cancel();
        self.jump.cancel();
    }
}

pub struct SshConnect {
    target: Target,
    dial_host: Option<String>,
    jump: Option<Target>,
    options: ConnectOptions,
    hooks: Arc<dyn AsyncHooks>,
    stop: Stop,
    jump_stop: Stop,
    disconnected: Stop,
    started: AtomicBool,
    cancelled: AtomicBool,
    #[cfg(test)]
    heartbeat_test: Option<Duration>,
}

impl SshConnect {
    pub fn with_provider(
        target: Target,
        jump: Option<Target>,
        options: ConnectOptions,
        hooks: Arc<dyn AsyncHooks>,
    ) -> Self {
        Self {
            target,
            dial_host: None,
            jump,
            options,
            hooks,
            stop: Stop::new(),
            jump_stop: Stop::new(),
            disconnected: Stop::new(),
            started: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            #[cfg(test)]
            heartbeat_test: None,
        }
    }

    /// A relay may require a fixed address for the target. Keep the original
    /// name for host key lookup, even when the relay supplies a numeric address.
    pub fn with_dial_host(mut self, host: Option<String>) -> Self {
        self.dial_host = host;
        self
    }

    fn target_address(&self) -> &str {
        self.dial_host.as_deref().unwrap_or(&self.target.host)
    }

    pub fn cancel(&self) {
        // A failed attempt also sets the stop when its route ends. Only this
        // flag tells a cancellation apart, so it is set first.
        self.cancelled.store(true, Ordering::Release);
        self.stop.cancel();
        self.jump_stop.cancel();
    }

    pub async fn connect(&self, executor: SshExecutor) -> Result<SshSession, SshError> {
        if self.started.swap(true, Ordering::AcqRel) {
            return Err(SshError::protocol("connection attempt already used"));
        }
        let result = tokio::select! {
            biased;
            _ = self.stop.cancelled() => Err(SshError::Cancelled),
            result = self.establish(executor) => result,
        };
        // Cancelling closes the transport, so a failure it causes, such as a
        // reset, can arrive before the cancellation is observed above.
        result.map_err(|error| {
            if self.cancelled.load(Ordering::Acquire) {
                SshError::Cancelled
            } else {
                error
            }
        })
    }

    async fn establish(&self, executor: SshExecutor) -> Result<SshSession, SshError> {
        let route = Route {
            target: self.stop.clone(),
            jump: self.jump_stop.clone(),
        };
        let (host, port, hop) = match &self.jump {
            Some(jump) => (jump.host.as_str(), jump.port, Hop::Jump),
            None => (self.target_address(), self.target.port, Hop::Target),
        };
        let (stream, peer) =
            dial::first_hop_peer(self.hooks.as_ref(), hop, host, port, false).await?;
        let mut auth = auth::Authentication::new(
            executor.clone(),
            self.stop.clone(),
            self.disconnected.clone(),
        );
        let (target, jump) = if hop == Hop::Jump {
            let jump = self.login(stream, hop, &route.jump, &mut auth).await?;
            self.hooks.before_dial(Hop::Target).await?;
            let channel = timeout(
                CONNECT_TIMEOUT,
                jump.handle.channel_open_direct_tcpip(
                    self.target_address(),
                    u32::from(self.target.port),
                    "127.0.0.1",
                    0,
                ),
            )
            .await?
            .inspect_err(|error| {
                if let Some(reason) = refusal(error) {
                    self.hooks.report(Hop::Target, Report::BeyondJump(&reason));
                }
            })?;
            let target = self
                .login(
                    crate::channel::jump_stream(executor.clone(), channel, route.jump.clone()),
                    Hop::Target,
                    &route.target,
                    &mut auth,
                )
                .await?;
            (target, Some(jump))
        } else {
            (
                self.login(stream, hop, &route.target, &mut auth).await?,
                None,
            )
        };
        // Only the final peer interprets exec requests, even through a jump.
        let short_exec = target
            .server
            .get()
            .is_some_and(|id| id.starts_with(b"SSH-2.0-dropbear"));
        Ok(SshSession {
            short_exec,
            executor,
            disconnected: self.disconnected.clone(),
            route,
            target,
            // Through a jump host the first socket reaches the jump host.
            peer: if jump.is_none() { peer } else { None },
            jump,
            file_openings: Arc::new(Semaphore::new(FILE_OPENINGS)),
        })
    }

    pub(crate) async fn login<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        &self,
        stream: S,
        hop: Hop,
        stop: &Stop,
        auth: &mut auth::Authentication,
    ) -> Result<Link, SshError> {
        let result = self.sign_in(stream, hop, stop, auth).await;
        if let Err(SshError::NoCommonAlgorithm { reason } | SshError::Protocol { reason }) = &result
            && !auth.disclosed.load(Ordering::Acquire)
        {
            self.hooks.report(hop, Report::Protocol(reason));
        }
        result
    }

    async fn sign_in<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        &self,
        stream: S,
        hop: Hop,
        stop: &Stop,
        auth: &mut auth::Authentication,
    ) -> Result<Link, SshError> {
        let endpoint = match hop {
            Hop::Target => &self.target,
            Hop::Jump => self.jump.as_ref().ok_or(SshError::Callback)?,
        };
        let settings = self.hooks.local_ssh(hop)?;
        let open_file = if let Some(methods) = self.hooks.configured_auth(hop) {
            if methods == Default::default()
                || settings.as_ref().is_none_or(|s| s.identities.is_none())
            {
                return Err(SshError::AuthFailed);
            }
            Some(self.hooks.configured_files(hop).ok_or(SshError::Callback)?)
        } else {
            None
        };
        let local = if let Some(LocalSsh {
            known_hosts,
            report,
            ..
        }) = &settings
        {
            let files = known_hosts.clone();
            let open = open_file.clone();
            let target = endpoint.clone();
            // Dropping the read future (including on timeout) closes the
            // receiver even when the blocking worker is still scanning.
            let (reader, _lifetime) = tokio::sync::oneshot::channel::<()>();
            let cancelled = stop.clone();
            let records = auth
                .executor
                .local_file(move || {
                    files.read_with(&target, open.as_deref(), || {
                        reader.is_closed() || cancelled.stopped()
                    })
                })
                .await?;
            Some(LocalTrust {
                records,
                report: report.clone(),
            })
        } else {
            None
        };
        let config = Arc::new(client::Config {
            preferred: algorithms(local.as_ref()),
            keepalive_interval: self.options.keepalive.then_some(KEEPALIVE),
            // Keep idle routes alive without declaring them dead after a
            // missed reply. A suspended client may resume much later.
            keepalive_max: 0,
            nodelay: true,
            ..Default::default()
        });
        #[cfg(test)]
        let config = {
            let mut config = config;
            if let Some(interval) = self.heartbeat_test {
                let settings = Arc::get_mut(&mut config).unwrap();
                settings.keepalive_interval = Some(interval);
                settings.keepalive_max = 1;
            }
            config
        };
        let kex = Arc::new(OnceLock::new());
        let server = Arc::new(OnceLock::new());
        let host_key = Arc::new(OnceLock::new());
        let approval = Arc::new(AtomicBool::new(false));
        let banner_failed = Arc::new(AtomicBool::new(false));
        let peer_end = Arc::new(PeerEnd::default());
        let handler = ClientHandler {
            peer_end: peer_end.clone(),
            local,
            hooks: self.hooks.clone(),
            hop,
            stop: stop.clone(),
            disconnected: self.disconnected.clone(),
            approval: approval.clone(),
            banner_failed: banner_failed.clone(),
            kex: kex.clone(),
            server: server.clone(),
            host_key: host_key.clone(),
            disclosed: auth.disclosed.clone(),
        };
        let limit = if self.options.trust_wait {
            TRUST_TIMEOUT
        } else {
            HANDSHAKE_TIMEOUT
        };
        let received = Arc::new(AtomicU64::new(0));
        let transport = Transport::new(stream, stop.clone(), received.clone(), peer_end.clone());
        let began = Instant::now();
        let (mut handle, probe) = if settings.as_ref().is_some_and(|s| s.identities.is_some()) {
            let (stream, probe) = signing::watch(transport);
            let handle = timeout(limit, client::connect_stream(config, stream, handler)).await??;
            (handle, Some(probe))
        } else {
            let handle =
                timeout(limit, client::connect_stream(config, transport, handler)).await??;
            (handle, None)
        };
        let handshake = began.elapsed();
        let peer = auth::Peer {
            probe,
            user: &endpoint.user,
            hop,
            hooks: self.hooks.as_ref(),
            server: server.get().map_or(&[], Vec::as_slice),
            disclosed: &auth.disclosed.clone(),
        };
        let result = if let Some(LocalSsh {
            identities: Some(ids),
            report,
            ..
        }) = settings
        {
            tokio::select! {
                biased;
                _ = self.disconnected.cancelled() => Err(SshError::Io { kind: IoKind::Reset }),
                result = async {
                    self.hooks.before_local_auth(hop).await?;
                    auth.local(&mut handle, &peer, ids, report, open_file, HANDSHAKE_TIMEOUT).await
                } => result,
            }
        } else {
            let cancelled = self.stop.clone();
            let credential = self
                .hooks
                .credentials(hop, Box::new(move || cancelled.stopped()))
                .await?;
            approval.store(matches!(credential, Credential::None), Ordering::Release);
            auth.authenticate(&mut handle, &peer, credential, HANDSHAKE_TIMEOUT)
                .await
        };
        if banner_failed.load(Ordering::Acquire) {
            return Err(SshError::Callback);
        }
        result?;
        Ok(Link {
            peer_end,
            handshake,
            received,
            handle: Arc::new(handle),
            kex,
            server,
            host_key,
        })
    }
}

pub(crate) struct Link {
    peer_end: Arc<PeerEnd>,
    handshake: Duration,
    received: Arc<AtomicU64>,
    handle: Arc<Handle<ClientHandler>>,
    kex: Arc<OnceLock<String>>,
    server: Arc<OnceLock<Vec<u8>>>,
    /// The key the host trusted.
    host_key: Arc<OnceLock<String>>,
}

/// An inconclusive probe can be retried. A lost route alone says
/// nothing about whether the server supports commands.
#[derive(Debug, PartialEq, Eq)]
pub enum Probe {
    Output(String),
    Refused,
    /// The target disconnected or its direct TCP connection ended.
    PeerClosed,
    /// Local teardown, a lost intermediary, or an unknown cause.
    ConnectionLost,
    TimedOut,
    Failed,
}

impl Probe {
    pub fn disconnected(&self) -> bool {
        matches!(self, Self::PeerClosed | Self::ConnectionLost)
    }
}

pub struct SshSession {
    short_exec: bool,
    executor: SshExecutor,
    disconnected: Stop,
    route: Route,
    target: Link,
    peer: Option<SocketAddr>,
    jump: Option<Link>,
    file_openings: Arc<Semaphore>,
}

fn independent_terminals(id: &[u8]) -> bool {
    let Some(version) = id
        .strip_prefix(b"SSH-2.0-dropbear_")
        .and_then(|s| s.split(u8::is_ascii_whitespace).next())
    else {
        return false;
    };
    matches!(
        version,
        [
            b'2',
            b'0',
            b'0'..=b'9',
            b'0'..=b'9',
            b'.',
            b'0'..=b'9',
            b'0'..=b'9'
        ]
    ) && version >= b"2024.84".as_slice()
}

impl SshSession {
    pub fn executor(&self) -> &SshExecutor {
        &self.executor
    }
    pub fn alive(&self) -> bool {
        !self.route.target.stopped()
            && !self.disconnected.stopped()
            && !self.target.handle.is_closed()
            && self.jump.as_ref().is_none_or(|j| !j.handle.is_closed())
    }

    /// Wait for either hop to end or for an explicit close, even on an idle
    /// connection without a channel reader. Late waiters return immediately.
    pub async fn wait_disconnected(&self) {
        if self.alive() {
            tokio::select! {
                _ = self.route.target.cancelled() => {},
                _ = self.disconnected.cancelled() => {},
            }
        }
    }

    /// All traffic from the target counts, including partial packets and
    /// forwarded data. An outer jump keepalive alone cannot prove target progress.
    pub fn received_bytes(&self) -> u64 {
        self.target.received.load(Ordering::Relaxed)
    }

    /// Probe a suspect control route. Do not impose a missed-heartbeat policy
    /// on idle sessions or wait for a blocked transport after cancellation.
    pub async fn ping(&self) -> bool {
        tokio::select! {
            biased;
            _ = self.wait_disconnected() => false,
            reply = timeout(Duration::from_secs(10), self.target.handle.send_ping()) => {
                // A dropped reply sender can also end the wait during teardown.
                matches!(reply, Ok(Ok(()))) && self.alive()
            }
        }
    }

    /// The address this route reached its target at, when it dialed the
    /// target itself: not through a jump host and not through a gateway.
    pub fn direct_peer(&self) -> Option<SocketAddr> {
        self.peer
    }

    /// Name of the initial key exchange negotiated with the final endpoint.
    pub fn kex_algorithm(&self) -> Option<&str> {
        self.target.kex.get().map(String::as_str)
    }

    /// Whether long internal scripts require a separate stdin receiver.
    pub fn requires_short_exec(&self) -> bool {
        self.short_exec
    }

    /// Whether the final endpoint is the server that comes with Windows. It
    /// runs every terminal inside a console host of its own.
    pub fn console_host(&self) -> bool {
        let server = self.target.server.get();
        server.is_some_and(|id| id.starts_with(b"SSH-2.0-OpenSSH_for_Windows_"))
    }

    /// The keys this very connection was verified with, whatever the host
    /// trusts by now.
    pub fn host_keys(&self) -> HostKeys {
        let key = |link: &Link| link.host_key.get().cloned().unwrap_or_default();
        HostKeys {
            target: key(&self.target),
            jump: self.jump.as_ref().map(key),
        }
    }

    pub async fn open_exec(&self) -> Result<ExecChannel, SshError> {
        self.command_channel().await.map_err(Into::into)
    }

    async fn command_channel(&self) -> Result<ExecChannel, CommandError> {
        // The receiver can time out while the peer is still opening the
        // channel. Keep receiving the reply and close any unclaimed channel.
        let stop = self.route.target.clone();
        let handle = self.target.handle.clone();
        let executor = self.executor.clone();
        let short_exec = self.short_exec;
        let task = self.executor.spawn(async move {
            tokio::select! {
                biased;
                _ = stop.cancelled() => Err(SshError::Cancelled.into()),
                channel = handle.channel_open_session() => Ok(ExecChannel::new(executor, channel?, stop, short_exec)),
            }
        });
        timeout(HANDSHAKE_TIMEOUT, task)
            .await
            .map_err(SshError::from)?
            .map_err(|_| SshError::protocol("command channel task failed"))?
    }

    /// Opens a command channel. `hold` stays with the pending open, also after
    /// the caller stopped waiting, until the open completes or the route
    /// ends; the caller keeps it while using the channel.
    pub async fn open_exec_holding<T: Send + 'static>(
        &self,
        hold: T,
    ) -> Result<(ExecChannel, T), SshError> {
        let stop = self.route.target.clone();
        let handle = self.target.handle.clone();
        let executor = self.executor.clone();
        let short_exec = self.short_exec;
        let task = self.executor.spawn(async move {
            let channel = tokio::select! {
                biased;
                _ = stop.cancelled() => Err(SshError::Cancelled),
                channel = handle.channel_open_session() => channel.map_err(SshError::from),
            };
            Ok((ExecChannel::new(executor, channel?, stop, short_exec), hold))
        });
        timeout(HANDSHAKE_TIMEOUT, task)
            .await?
            .map_err(|_| SshError::protocol("command channel task failed"))?
    }

    pub async fn open_shell(
        &self,
        pty: crate::Pty,
        command: Option<&str>,
    ) -> Result<crate::ShellChannel, SshError> {
        let end = Instant::now() + HANDSHAKE_TIMEOUT;
        let channel = self.terminal_channel(end).await?;
        self.start_shell(
            end,
            channel,
            pty,
            command,
            false,
            &mut Submission::new(|| std::future::ready(true)),
        )
        .await?
        .ok_or_else(|| SshError::protocol("terminal request refused"))
    }

    /// Whether a terminal channel can be retired without closing the connection.
    /// Older servers kept the master side of the terminal open until logout.
    pub fn independent_terminals(&self) -> bool {
        !self.short_exec
            || self
                .target
                .server
                .get()
                .is_some_and(|id| independent_terminals(id))
    }

    /// Start a generated terminal command on an authenticated connection.
    /// None means no command was queued, so a fresh login is safe. After
    /// submission even a missing acknowledgement must never cause a replay.
    pub async fn open_scripted_shell<F: Future<Output = bool>>(
        &self,
        pty: crate::Pty,
        command: &str,
        check: impl FnMut() -> F,
    ) -> Result<Option<crate::ShellChannel>, SshError> {
        let start = Instant::now();
        let end = start + HANDSHAKE_TIMEOUT;
        let queued = AtomicBool::new(false);
        let mut submission = Submission {
            check,
            queued: Some(&queued),
        };
        let attempt = async {
            let channel = self.terminal_channel(end).await?;
            self.start_shell(
                end,
                channel,
                pty,
                Some(command),
                self.short_exec,
                &mut submission,
            )
            .await
        };
        // A silent connection must not delay a fresh login for a full handshake.
        // Once queued, keep polling the same operation under its original deadline.
        tokio::pin!(attempt);
        let result = tokio::select! {
            biased;
            _ = tokio::time::sleep_until(start + SUBMISSION_TIMEOUT) => None,
            result = &mut attempt => Some(result),
        };
        if !queued.load(Ordering::Relaxed) {
            return Ok(None);
        }
        match result {
            Some(result) => result,
            None => attempt.await,
        }
    }

    /// Probe before deciding which generated program should start the terminal.
    /// Normally reserve the terminal first: a gateway may grant only one channel.
    /// Some servers instead close unstarted channels when a sibling exits.
    pub async fn open_probed_shell(
        &self,
        probe: &str,
        choose: impl FnOnce(Probe) -> (crate::Pty, Option<String>),
    ) -> Result<crate::ShellChannel, SshError> {
        let asked = Instant::now();
        let end = asked + HANDSHAKE_TIMEOUT;
        let reserved = if self.short_exec {
            None
        } else {
            Some(self.terminal_channel(end).await?)
        };
        let probing = Instant::now();
        // With no reserved channel there is no round trip to sample.
        // Use the SSH handshake, excluding time spent on authentication.
        let limit = if self.short_exec {
            probe_limit(self.target.handshake).max(Duration::from_secs(5))
        } else {
            probe_limit(probing - asked)
        };
        let answer = self.probe(probe, limit).await;
        let lost = answer.disconnected();
        let (pty, command) = choose(answer);
        if lost {
            return Err(SshError::Io {
                kind: IoKind::Reset,
            });
        }
        let end = end + probing.elapsed();
        let channel = match reserved {
            Some(channel) => channel,
            None => self.terminal_channel(end).await?,
        };
        if let Some(shell) = self
            .start_shell(
                end,
                channel,
                pty,
                command.as_deref(),
                self.short_exec,
                &mut Submission::new(|| std::future::ready(true)),
            )
            .await?
        {
            return Ok(shell);
        }
        // No script bytes were sent. Never replay a submitted script.
        let channel = self.terminal_channel(end).await?;
        let mut shell = self
            .start_shell(
                end,
                channel,
                pty,
                None,
                false,
                &mut Submission::new(|| std::future::ready(true)),
            )
            .await?
            .ok_or_else(|| SshError::protocol("terminal request refused"))?;
        shell.script_refused = true;
        Ok(shell)
    }

    /// The deadline covers opening the channel as well as running the probe.
    pub async fn probe(&self, command: &str, limit: Duration) -> Probe {
        use crate::ExecOutcome::{Closed, StillOpen};
        let end = Instant::now() + limit;
        // A late channel open is drained by command_channel. Once opened,
        // run_command owns the deadline and closes an unfinished command.
        let answer = match timeout_at(end, self.command_channel()).await {
            Ok(Ok(channel)) => {
                let left = end.saturating_duration_since(Instant::now());
                channel.run_command(command, left, false, true).await
            }
            Ok(Err(error)) => Err(error),
            Err(_) if !self.alive() => return self.probe_loss(end).await,
            Err(_) => return Probe::TimedOut,
        };
        match answer {
            Ok(Closed {
                exit_status: Some(0),
                stdout: Some(text),
                ..
            }) => Probe::Output(text),
            Err(CommandError::Refused)
            | Ok(Closed {
                exit_status: Some(125 | 127),
                ..
            }) => Probe::Refused,
            Ok(Closed { .. }) => Probe::Failed,
            _ if !self.alive() => self.probe_loss(end).await,
            Ok(StillOpen)
            | Err(CommandError::Other(SshError::Io {
                kind: IoKind::Timeout,
            })) => Probe::TimedOut,
            Err(CommandError::Other(_)) => Probe::Failed,
        }
    }

    async fn probe_loss(&self, end: Instant) -> Probe {
        // russh closes the request receiver before reporting the reason.
        // Handler drop publishes the end of either hop after that callback
        // (or a failed shutdown). Never wait beyond the probe's own budget.
        tokio::select! {
            biased;
            _ = self.route.target.cancelled() => return Probe::ConnectionLost,
            done = timeout_at(end, self.disconnected.cancelled()) => {
                if done.is_err() {
                    return Probe::ConnectionLost;
                }
            }
        }
        if self.route.target.stopped() || self.jump.as_ref().is_some_and(|j| j.handle.is_closed()) {
            return Probe::ConnectionLost;
        }
        if self
            .target
            .peer_end
            .closed_by_peer(self.direct_peer().is_some())
        {
            Probe::PeerClosed
        } else {
            Probe::ConnectionLost
        }
    }

    async fn terminal_channel(&self, end: Instant) -> Result<Channel<client::Msg>, SshError> {
        tokio::select! {
            biased;
            _ = self.route.target.cancelled() => Err(SshError::Cancelled),
            opened = timeout_at(end, self.target.handle.channel_open_session()) => Ok(opened??),
        }
    }

    async fn start_shell<F: Future<Output = bool>>(
        &self,
        end: Instant,
        channel: Channel<client::Msg>,
        pty: crate::Pty,
        command: Option<&str>,
        scripted: bool,
        submission: &mut Submission<'_, impl FnMut() -> F>,
    ) -> Result<Option<crate::ShellChannel>, SshError> {
        let stop = self.route.target.clone();
        let start = crate::ShellChannel::start(
            self.executor.clone(),
            channel,
            stop.clone(),
            pty,
            command,
            scripted,
            submission,
        );
        tokio::select! {
            biased;
            _ = stop.cancelled() => Err(SshError::Cancelled),
            result = timeout_at(end, start) => result?,
        }
    }

    pub async fn open_direct_tcpip(
        &self,
        host: &str,
        port: u16,
    ) -> Result<crate::ByteStream, SshError> {
        self.open_direct_tcpip_holding(host, port, ()).await
    }

    /// Like `open_direct_tcpip` for the target of this jump host. Reports a
    /// target that it does not reach.
    pub async fn open_target(
        &self,
        host: &str,
        port: u16,
        hooks: &dyn AsyncHooks,
    ) -> Result<crate::ByteStream, SshError> {
        self.open_channel(host, port, ()).await.map_err(|failure| {
            if let Some(reason) = failure.refusal {
                hooks.report(Hop::Target, Report::BeyondJump(&reason));
            }
            failure.error
        })
    }

    /// Opens a forwarding channel. `hold` stays with the pending open, also
    /// after the caller stopped waiting, until the open completes or the
    /// route ends.
    pub async fn open_direct_tcpip_holding<T: Send + 'static>(
        &self,
        host: &str,
        port: u16,
        hold: T,
    ) -> Result<crate::ByteStream, SshError> {
        let open = self.open_channel(host, port, hold);
        open.await.map_err(|failure| failure.error)
    }

    async fn open_channel<T: Send + 'static>(
        &self,
        host: &str,
        port: u16,
        hold: T,
    ) -> Result<crate::ByteStream, Unopened> {
        // Keep receiving an outstanding OPEN after the caller times out. A late
        // confirmation then drops its ByteStream and sends CLOSE on this shared route.
        let handle = self.target.handle.clone();
        let stop = self.route.target.clone();
        let host = host.to_owned();
        let executor = self.executor.clone();
        let open = self.executor.spawn(async move {
            let _hold = hold;
            tokio::select! {
                biased;
                _ = stop.cancelled() => Err(SshError::Cancelled.into()),
                result = handle.channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0) => {
                    let channel = result.map_err(|error| Unopened {
                        refusal: refusal(&error),
                        error: error.into(),
                    })?;
                    Ok(crate::ByteStream::new(executor, channel, stop))
                },
            }
        });
        timeout(CONNECT_TIMEOUT, open)
            .await
            .map_err(SshError::from)?
            .map_err(|_| SshError::protocol("direct channel task failed"))?
    }

    /// Opens a channel for files. With `server`, any other one is asked for
    /// nothing. This connection may be that of a terminal. So once the caller
    /// leaves, at any stage, the server is asked for nothing more and the
    /// channel is closed.
    pub async fn open_sftp(
        &self,
        server: Option<&HostKeys>,
    ) -> Result<crate::SftpClient, SshError> {
        if server.is_some_and(|server| !server.same_servers(&self.host_keys())) {
            return Err(SshError::OtherHostKey);
        }
        let closed = Stop::new();
        let waiting = Waiting(Some(closed.clone()));
        let open = async {
            let place = self.file_openings.clone().acquire_owned().await;
            let place = place.map_err(|_| SshError::Cancelled)?;
            let handle = self.target.handle.clone();
            let route = (self.route.target.clone(), self.route.jump.clone());
            let executor = self.executor.clone();
            let open = self.executor.spawn(async move {
                let ended = route.0.clone();
                let open = async {
                    let opened = handle.channel_open_session().await;
                    drop(place);
                    let channel = opened.map_err(|error| match error {
                        russh::Error::ChannelOpenFailure(_) => SshError::NoChannel {
                            reason: error.to_string(),
                        },
                        error => error.into(),
                    })?;
                    crate::SftpClient::start(channel, executor, route, closed).await
                };
                tokio::select! {
                    biased;
                    _ = ended.cancelled() => Err(SshError::Cancelled),
                    result = open => result,
                }
            });
            open.await
                .map_err(|_| SshError::protocol("file channel task failed"))?
        };
        match timeout(HANDSHAKE_TIMEOUT, open).await? {
            Ok(client) => {
                waiting.served();
                Ok(client)
            }
            // The server ended the channel, as when it has no program to
            // serve it. A lost connection is known before its channels end.
            Err(SshError::Io {
                kind: IoKind::Reset,
            }) if self.alive() => Err(SshError::NoSftp),
            Err(error) => Err(error),
        }
    }

    pub fn close(&self) {
        self.route.target.cancel();
        self.route.jump.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::{GatewayLease, Hook};

    #[test]
    fn only_known_releases_can_retire_one_terminal_independently() {
        for (id, allowed) in [
            ("dropbear", false),
            ("dropbear_2022.83", false),
            ("dropbear_2024.84", true),
            ("dropbear_2025.89 custom", true),
            ("dropbear_2026.95", true),
            ("dropbear_2025.x", false),
            ("dropbear_2024.84pre", false),
        ] {
            assert_eq!(
                independent_terminals(format!("SSH-2.0-{id}").as_bytes()),
                allowed
            );
        }
    }

    #[test]
    fn a_forwarded_eof_cannot_hide_a_disconnect_message() {
        let end = PeerEnd::default();
        end.socket.store(true, Ordering::Release);
        assert!(end.closed_by_peer(true));
        assert!(!end.closed_by_peer(false));
        end.disconnect.store(true, Ordering::Release);
        assert!(end.closed_by_peer(false));
        end.socket.store(true, Ordering::Release);
        assert!(end.closed_by_peer(false));
    }

    #[test]
    fn a_probe_has_time_on_a_long_route_but_never_more_than_ten_seconds() {
        // Measured at 80, 240, 600 and 1000 ms: the first channel and the probe.
        for (trip, takes) in [(209, 282), (544, 763), (1253, 1834), (2068, 3042)] {
            assert!(
                probe_limit(Duration::from_millis(trip)) > Duration::from_millis(takes) * 5 / 4
            );
        }
        assert_eq!(probe_limit(Duration::ZERO), Duration::from_secs(3));
        assert_eq!(probe_limit(Duration::from_secs(5)), Duration::from_secs(10));
    }
    use crate::{DialTicket, runtime::block_on};
    use std::sync::mpsc;

    struct Never;

    impl AsyncHooks for Never {
        fn before_dial(&self, _: Hop) -> Hook<()> {
            Box::pin(async { Ok(()) })
        }
        fn open_dial(&self, _: Hop) -> Hook<Option<GatewayLease>> {
            Box::pin(async { Ok(None) })
        }
        fn dial_error(&self, _: Arc<DialTicket>) -> Hook<Option<String>> {
            unreachable!()
        }
        fn verify_host_key(&self, _: Hop, _: HostKeyInfo) -> Hook<HostKeyVerdict> {
            unreachable!("no handshake should take place")
        }
        fn credentials(&self, _: Hop, _: Box<dyn Fn() -> bool + Send>) -> Hook<Credential> {
            unreachable!("no authentication should take place")
        }
        fn auth_banner(&self, _: Hop, _: String) -> Hook<()> {
            Box::pin(async { Ok(()) })
        }
    }

    fn attempt(host: &str, port: u16) -> SshConnect {
        let target = Target {
            host: host.into(),
            port,
            user: "nobody".into(),
        };
        SshConnect::with_provider(target, None, ConnectOptions::default(), Arc::new(Never))
    }

    fn connect_to(host: &str, port: u16) -> Result<SshSession, SshError> {
        block_on(attempt(host, port).connect(crate::runtime::executor()))
    }

    #[test]
    fn cancelled_before_dial_is_terminal() {
        let connect = attempt("127.0.0.1", 1);
        connect.cancel();
        assert_eq!(
            block_on(connect.connect(crate::runtime::executor())).err(),
            Some(SshError::Cancelled)
        );
        assert!(block_on(connect.connect(crate::runtime::executor())).is_err());
    }

    #[test]
    fn cancellation_interrupts_a_stalled_key_exchange_and_closes_the_socket() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let connect = Arc::new(attempt("127.0.0.1", listener.local_addr().unwrap().port()));
        let worker = connect.clone();
        let task =
            std::thread::spawn(move || block_on(worker.connect(crate::runtime::executor())).err());
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        socket.write_all(b"SSH-2.0-test\r\n").unwrap();
        let mut byte = [0];
        while byte[0] != b'\n' {
            socket.read_exact(&mut byte).unwrap();
        }
        // The binary packet begins only after the reader task has taken ownership.
        socket.read_exact(&mut byte).unwrap();
        // The peer sends no further packets and keeps the socket open until cancellation returns.
        let (done, cancelled) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            connect.cancel();
            let _ = done.send(connect);
        });
        let _connect = cancelled.recv_timeout(Duration::from_secs(5)).unwrap();
        socket.read_to_end(&mut Vec::new()).unwrap();
        assert_eq!(task.join().unwrap(), Some(SshError::Cancelled));
    }

    /// Runs inside a poll of the connect future, after its cancellation check:
    /// has the attempt cancelled from another thread, then fails the way a
    /// transport closed by that cancellation does.
    struct ResetAfterCancel(mpsc::Sender<mpsc::Sender<()>>);

    impl AsyncHooks for ResetAfterCancel {
        fn before_dial(&self, _: Hop) -> Hook<()> {
            let (done, cancelled) = mpsc::channel();
            self.0.send(done).unwrap();
            cancelled.recv_timeout(Duration::from_secs(5)).unwrap();
            Box::pin(async {
                Err(SshError::Io {
                    kind: IoKind::Reset,
                })
            })
        }
        fn open_dial(&self, _: Hop) -> Hook<Option<GatewayLease>> {
            unreachable!("the attempt fails before dialing")
        }
        fn dial_error(&self, _: Arc<DialTicket>) -> Hook<Option<String>> {
            unreachable!("the attempt fails before dialing")
        }
        fn verify_host_key(&self, _: Hop, _: HostKeyInfo) -> Hook<HostKeyVerdict> {
            unreachable!("no handshake should take place")
        }
        fn credentials(&self, _: Hop, _: Box<dyn Fn() -> bool + Send>) -> Hook<Credential> {
            unreachable!("no authentication should take place")
        }
        fn auth_banner(&self, _: Hop, _: String) -> Hook<()> {
            unreachable!("no authentication should take place")
        }
    }

    #[test]
    fn a_failure_after_cancellation_is_reported_as_cancelled() {
        let (ask, asked) = mpsc::channel();
        let target = Target {
            host: "127.0.0.1".into(),
            port: 1,
            user: "nobody".into(),
        };
        let connect = Arc::new(SshConnect::with_provider(
            target,
            None,
            ConnectOptions::default(),
            Arc::new(ResetAfterCancel(ask)),
        ));
        let canceller = connect.clone();
        let helper = std::thread::spawn(move || {
            let done = asked.recv_timeout(Duration::from_secs(5)).unwrap();
            canceller.cancel();
            done.send(()).unwrap();
        });
        assert_eq!(
            block_on(connect.connect(crate::runtime::executor())).err(),
            Some(SshError::Cancelled)
        );
        helper.join().unwrap();
    }

    #[test]
    fn closed_port_is_refused() {
        // Bind then drop to obtain a local port with no listener.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert_eq!(
            connect_to("127.0.0.1", port).err(),
            Some(SshError::Io {
                kind: IoKind::Refused
            })
        );
    }

    #[test]
    fn unresolvable_name_is_unknown_host() {
        assert_eq!(
            connect_to("name.invalid", 22).err(),
            Some(SshError::Io {
                kind: IoKind::UnknownHost
            })
        );
    }

    #[test]
    fn non_ssh_peer_is_a_protocol_error() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let _ = socket.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        });
        let err = connect_to("127.0.0.1", port).err().unwrap();
        server.join().unwrap();
        assert!(
            matches!(err, SshError::Protocol { .. } | SshError::Io { .. }),
            "{err:?}"
        );
    }
}

#[cfg(test)]
mod local_tests;
