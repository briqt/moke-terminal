// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The secure shell link: one interactive channel on an owned connection.
mod handoff;
use super::*;
use handoff::Owned;
pub(crate) use handoff::{Incoming, Outgoing, SendRoute};
use moke_domain::{TmuxCapability, TmuxSystem, tmux_machine::TmuxReady, tmux_plan, tmux_probed};
use moke_ssh::session::Probe;
use moke_ssh::{
    ChannelRead, ConnectOptions, ExecChannel, ExecOutcome, ShellChannel, SshConnect, Target,
    hooks::Expecting, runtime::SshExecutor,
};

/// Opening a secure shell terminal.
pub struct Start {
    pub id: String,
    pub target: EffectiveTarget,
    pub epoch: u64,
    pub startup: Option<String>,
    pub observer: Option<String>,
    pub observe_default: bool,
    pub suppress_login: bool,
    pub text: Text,
    pub size: Size,
    pub cursor: u8,
    pub palette: Option<moke_vt::Palette>,
    pub forwards: Vec<u16>,
    pub server: Option<HostKeys>,
}

/// How a secure shell terminal starts, besides its seed.
pub struct SshOptions {
    pub startup: Option<String>,
    pub observer: Option<String>,
    pub observe_default: bool,
    pub suppress_login: bool,
    /// The only server to connect to, for a terminal opened on behalf of
    /// another one that is there. `None` for any that the host trusts.
    pub server: Option<HostKeys>,
}
impl SshOptions {
    /// The multiplexer role and the link of a secure shell terminal.
    pub fn link(self, executor: SshExecutor) -> (Membership, Connector) {
        let connect = executor.clone();
        (
            Membership::Data(executor),
            Box::new(move |opening| Box::pin(connect_shell(self, opening, connect))),
        )
    }
}

impl Start {
    pub(super) fn split(self) -> (Seed, SshOptions) {
        (
            Seed {
                id: self.id,
                target: self.target,
                epoch: self.epoch,
                text: self.text,
                size: self.size,
                cursor: self.cursor,
                palette: self.palette,
                history: HISTORY,
                forwards: self.forwards,
            },
            SshOptions {
                startup: self.startup,
                observer: self.observer,
                observe_default: self.observe_default,
                suppress_login: self.suppress_login,
                server: self.server,
            },
        )
    }
}

impl Port {
    pub async fn open_ssh(
        &self,
        op: OperationId,
        executor: SshExecutor,
        spec: Start,
    ) -> Result<Admission, Closed> {
        let (seed, options) = spec.split();
        let (membership, connector) = options.link(executor);
        self.open_session(op, seed, membership, connector).await
    }
}

struct Shell {
    owner: Mutex<Option<Owned>>,
    outgoing: Arc<Outgoing>,
    stop: watch::Receiver<bool>,
    channel: ShellChannel,
}
impl Link for Shell {
    fn read(self: Arc<Self>) -> Io<Result<Received, SshError>> {
        Box::pin(async move {
            Ok(match self.channel.read(32 * 1024).await? {
                ChannelRead::Data(display) => Received::Output(Chunk {
                    display,
                    ..Chunk::default()
                }),
                ChannelRead::Eof { exit_status } => Received::Ended { exit: exit_status },
            })
        })
    }
    fn write(self: Arc<Self>, item: Write) -> Io<Result<(), WriteError>> {
        Box::pin(async move {
            // Every write failure stops the writer.
            match item {
                Write::Resize { size, .. } => self.channel.resize(size).await?,
                Write::Data(bytes, _) | Write::Wire(bytes) => self.channel.write(&bytes).await?,
            }
            Ok(())
        })
    }
    fn close(&self) {
        self.channel.close();
        if let Some(owner) = self.owner.lock().unwrap().take() {
            self.outgoing.retire(owner, *self.stop.borrow());
        }
    }
}

pub(crate) fn address(host: &RouteHost) -> Result<Target, SshError> {
    let e = &host.endpoint;
    if host.telnet || !(1..=65535).contains(&e.port) {
        return Err(SshError::Callback);
    }
    Ok(Target {
        host: e.address.clone(),
        port: e.port as u16,
        user: e.username.clone(),
    })
}

pub(crate) async fn command(route: &SshSession, command: &str) -> Option<String> {
    let channel = route.open_exec().await.ok()?;
    output(&channel, command).await.ok()
}

/// The output of a command that succeeded on a channel of its own.
pub(super) async fn output(channel: &ExecChannel, command: &str) -> Result<String, Unreached> {
    match channel
        .run_script(command, Duration::from_secs(10), false)
        .await
    {
        Ok(ExecOutcome::Closed {
            exit_status: Some(0),
            stdout: Some(text),
            ..
        }) => Ok(text),
        Ok(ExecOutcome::Closed { .. }) => Err(Unreached::Failed),
        Ok(ExecOutcome::StillOpen) | Err(_) => Err(Unreached::Unfinished),
    }
}

pub(super) fn probe_result(answer: &Probe) -> (TmuxCapability, Option<TmuxSystem>) {
    match answer {
        Probe::Output(text) => tmux_probed(text),
        Probe::Refused | Probe::PeerClosed => (TmuxCapability::Unsupported, None),
        Probe::ConnectionLost | Probe::TimedOut | Probe::Failed => (TmuxCapability::Failure, None),
    }
}

fn terminal_command(
    result: TmuxCapability,
    token: &str,
    original: Option<&str>,
    short_exec: bool,
) -> (Option<String>, Option<String>) {
    match result {
        TmuxCapability::Supported => {
            if let Some(mut wrapper) = tmux_plan::launch(token, original) {
                // Replace the extra receiver shell so the observer keeps its PID.
                if short_exec {
                    wrapper.insert_str(0, "exec ");
                }
                return (Some(token.to_owned()), Some(wrapper));
            }
        }
        TmuxCapability::Unsupported => return (None, None),
        TmuxCapability::Failure => {}
    }
    // A slow probe says nothing about the requested attachment. It is
    // still an internal script and follows the same transport rules.
    (None, original.map(str::to_owned))
}

struct Started {
    owner: Owned,
    channel: ShellChannel,
    nonce: Option<String>,
    capability: Option<TmuxCapability>,
}

async fn connect_shell(
    options: SshOptions,
    opening: Opening,
    executor: SshExecutor,
) -> Result<Live, Failure> {
    let Opening {
        platform,
        size,
        server,
        stop,
        outgoing,
        ..
    } = opening;
    let HostAnswer::Commands {
        startup,
        login,
        trust_wait,
    } = platform.ask(HostRequest::Prepare).await?
    else {
        return Err(SshError::Callback.into());
    };
    let override_command = options.startup.as_ref().filter(|s| !s.trim().is_empty());
    let original = override_command.cloned().or(startup);
    let Started {
        owner,
        channel,
        nonce,
        capability,
    } = if let Some((owner, channel)) = handoff::receive(&platform, &options, &size).await? {
        Started {
            owner,
            channel,
            nonce: options.observer.clone(),
            capability: Some(TmuxCapability::Supported),
        }
    } else {
        fresh(
            &options,
            &platform,
            &size,
            server,
            original.as_deref(),
            trust_wait,
            executor,
        )
        .await?
    };
    if options.suppress_login
        && options.startup.is_none()
        && nonce.is_some()
        && capability == Some(TmuxCapability::Supported)
        && owner.route.independent_terminals()
    {
        outgoing.enable();
    }
    let system = owner.system;
    let route = owner.route.clone();
    Ok(Live {
        link: Arc::new(Shell {
            owner: Mutex::new(Some(owner)),
            outgoing,
            stop,
            channel,
        }),
        origin: if route.console_host() {
            Origin::Console
        } else {
            Origin::Remote
        },
        login: Login::new(login, options.startup.is_some()).hold(options.suppress_login),
        tmux: Some(TmuxReady {
            nonce,
            capability,
            require_owner: false,
        }),
        system,
        server: Some(route.host_keys()),
        lend: Some(Lender::Route(route)),
        dial: None,
        exit_notice: original.filter(|_| options.startup.is_none()),
        extension: None,
    })
}

async fn fresh(
    options: &SshOptions,
    platform: &Arc<Platform>,
    size: &watch::Receiver<Size>,
    server: Server,
    original: Option<&str>,
    trust_wait: bool,
    executor: SshExecutor,
) -> Result<Started, Failure> {
    let target = platform.target.clone();
    let attempt = SshConnect::with_provider(
        address(&target.host)?,
        target.jump.as_ref().map(address).transpose()?,
        ConnectOptions {
            keepalive: true,
            trust_wait,
        },
        Expecting::over(options.server.clone(), platform.clone()),
    );
    let route = Arc::new(attempt.connect(executor).await?);
    platform.ask(platform.authenticated()).await?;
    let mut nonce = None;
    let mut capability = None;
    let mut system = None;
    let window = || pty(*size.borrow());
    let observer = options.observer.as_ref().filter(|_| {
        options.observe_default
            || options
                .startup
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty())
    });
    let channel = if let Some(token) = observer {
        let verified = route.host_keys();
        let mut peer_closed = false;
        let choose = |answer: Probe| {
            peer_closed = answer == Probe::PeerClosed;
            let (result, found) = probe_result(&answer);
            capability = Some(result);
            system = found;
            let (owner, script) =
                terminal_command(result, token, original, route.requires_short_exec());
            nonce = owner;
            (window(), script)
        };
        let channel = route
            .open_probed_shell(&tmux_plan::capability(), choose)
            .await
            .map_err(|error| {
                let mut failure = Failure::from(error);
                // Later failures while opening a terminal have their own
                // cause, even when the probe explicitly reported no support.
                if peer_closed && !matches!(failure.error, SshError::Cancelled) {
                    let _ = server.set(verified);
                    failure.key = "RemoteUnsupported".into();
                }
                failure
            })?;
        if channel.script_refused() {
            nonce = None;
            capability = Some(TmuxCapability::Unsupported);
        }
        channel
    } else {
        route.open_shell(window(), original).await?
    };
    Ok(Started {
        owner: Owned {
            route,
            dial: platform.dial.clone(),
            system,
        },
        channel,
        nonce,
        capability,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_receiver_shell_needs_to_be_replaced_by_the_observer() {
        let token = "0123456789abcdef0123456789abcdef";
        let script = tmux_plan::launch(token, None).unwrap();
        for (short, expected) in [(true, format!("exec {script}")), (false, script)] {
            let (_, command) = terminal_command(TmuxCapability::Supported, token, None, short);
            assert_eq!(command, Some(expected));
        }
    }

    #[test]
    fn a_slow_probe_keeps_the_attachment_without_claiming_an_observer() {
        let token = "0123456789abcdef0123456789abcdef";
        let attach = tmux_plan::restore("work", None, None, false).unwrap();
        assert!(attach.len() > 9000);
        for answer in [
            Probe::ConnectionLost,
            Probe::TimedOut,
            Probe::Failed,
            Probe::Output("incomplete".into()),
        ] {
            let (capability, _) = probe_result(&answer);
            assert_eq!(capability, TmuxCapability::Failure);
            assert_eq!(
                terminal_command(capability, token, Some(&attach), true),
                (None, Some(attach.clone()))
            );
        }
        for answer in [
            Probe::Refused,
            Probe::PeerClosed,
            Probe::Output("__MOKE_TMUX_V1__|CAPABILITY|UNSUPPORTED\n".into()),
        ] {
            let (capability, _) = probe_result(&answer);
            assert_eq!(capability, TmuxCapability::Unsupported);
            assert_eq!(
                terminal_command(capability, token, Some(&attach), true),
                (None, None)
            );
        }
    }
}
