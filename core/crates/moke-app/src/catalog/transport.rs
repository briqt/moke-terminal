// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop terminals share the saved route and the session's own executor.
use super::*;
use crate::reader::Control;
use moke_kernel::{
    session::{
        MoshOptions, MoshText, Seed, Session, TelnetBackspace, TelnetCharset, TelnetCoding,
        TelnetOptions,
    },
    udp::{MoshHealth, MoshSendFailure, MoshStatus},
};
use std::time::Duration;

impl Host {
    pub fn uses_mosh(&self) -> bool {
        self.target.host.use_mosh && !self.target.host.telnet && self.card["sshFallback"] != true
    }

    pub fn telnet_coding(&self, fields: &Value) -> Result<TelnetCoding> {
        if !self.target.host.telnet {
            return Err("unsupported");
        }
        Ok(TelnetCoding {
            charset: match fields["telnetCharset"].as_str() {
                Some("UTF_8") => TelnetCharset::Utf8,
                Some("GB18030") => TelnetCharset::Gb18030,
                _ => return Err("invalid"),
            },
            backspace: match fields["telnetBackspace"].as_str() {
                Some("DEL") => TelnetBackspace::Del,
                Some("CTRL_H") => TelnetBackspace::CtrlH,
                _ => return Err("invalid"),
            },
        })
    }
}

pub fn mosh_wait(health: Option<MoshHealth>) -> Option<(&'static str, u64)> {
    let h = health?;
    let code = match h.send_failure {
        Some(MoshSendFailure::NoNetwork) => "offline",
        Some(MoshSendFailure::HostUnreachable) => "unreachable",
        None => match h.status {
            MoshStatus::Waiting => "first",
            MoshStatus::NoContact => "server",
            MoshStatus::NoReply => "ack",
            _ => return None,
        },
    };
    Some((code, h.age_seconds))
}

impl Control {
    /// Recheck a suspended route before any more mosh traffic. A network
    /// change alone only needs a fresh path, without restarting the session.
    pub async fn transport_event<'a>(
        &self,
        kernel: &Kernel,
        resumed: bool,
        sessions: impl Iterator<Item = (&'a Arc<Login>, &'a Session)>,
    ) -> Result<()> {
        static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let epoch = if resumed {
            kernel.port.resume().await.map_err(|_| "closed")?;
            Some(EPOCH.fetch_add(1, Ordering::Relaxed))
        } else {
            None
        };
        for (login, session) in sessions {
            if login.host.uses_mosh() {
                if let Some(epoch) = epoch {
                    login.resumed(session, epoch);
                } else {
                    session.path_changed();
                }
            }
        }
        Ok(())
    }

    /// Reserve the serial immediately following a mosh attempt for its
    /// resource guard. The control reader owns that root until Terminal.
    pub async fn open_remote(
        &self,
        kernel: &Kernel,
        login: Arc<Login>,
        link: &sessions::Link,
        mut seed: Seed,
    ) -> Result<Session> {
        let local = match login.host.config.as_deref() {
            Some(ConfigLogin::Local(launch)) => {
                let start = launch.lock().unwrap().take().ok_or("stale")?;
                let (notice, connector) = start(login.catalog.chinese.load(Ordering::Relaxed))?;
                seed.text.connecting = notice;
                Some(connector)
            }
            _ => None,
        };
        let port = if local.is_some() {
            kernel.port.clone()
        } else {
            login.port()?
        };
        let op = OperationId {
            instance: port.instance(),
            serial: login.attempt,
        };
        let host = &login.host;
        seed.target = host.target.clone();
        seed.epoch = host.epoch;
        seed.id = link.scope.connection_id.clone();
        let options = link.options()?;
        if let Some(ports) = host.card["forwardPorts"].as_str() {
            let parsed = moke_domain::parse_forward_ports(ports);
            if !parsed.invalid.is_empty() {
                return Err("forwardPorts");
            }
            seed.forwards = parsed.ports.into_iter().map(|p| p as u16).collect();
        }
        let telnet = host
            .target
            .host
            .telnet
            .then(|| host.telnet_coding(&host.card))
            .transpose()?;
        let recover = host.uses_mosh() && !seed.forwards.is_empty();
        self.register(login.clone());
        let result = if let Some(connector) = local {
            port.open_session(
                op,
                seed,
                moke_kernel::session::Membership::Absent,
                connector,
            )
            .await
        } else if let Some(coding) = telnet {
            let (member, connector) = TelnetOptions {
                coding,
                suppress_login: false,
            }
            .link(kernel.ssh.clone());
            port.open_session(op, seed, member, connector).await
        } else if host.uses_mosh() {
            let guard = login.guard();
            let owner = OperationId {
                serial: guard.attempt,
                ..op
            };
            self.register(guard);
            let settings = MoshOptions {
                control_login: Some(Arc::new({
                    let owner = Arc::downgrade(&login);
                    move |error| {
                        if let Some(login) = owner.upgrade() {
                            login.control_login_needed(error);
                        }
                    }
                })),
                startup: options.startup,
                observer: options.observer,
                suppress_login: options.suppress_login,
                server: options.server,
                // The UI renders localized failure keys and wait states.
                text: MoshText::default(),
            };
            let admission = port
                .open_mosh(
                    op,
                    owner,
                    kernel.ssh.clone(),
                    kernel.pools.clone(),
                    seed,
                    settings,
                )
                .await;
            if !matches!(admission, Ok(Admission::Accepted)) {
                self.unregister(owner.serial);
            }
            admission
        } else {
            let (member, connector) = options.link(kernel.ssh.clone());
            port.open_session(op, seed, member, connector).await
        };
        if !matches!(result, Ok(Admission::Accepted)) {
            self.unregister(op.serial);
            return Err("rejected");
        }
        match port.session(op).await {
            Ok(Some(session)) => {
                if recover {
                    session.recover_mosh_forwards();
                }
                Ok(session)
            }
            _ => {
                self.unregister(op.serial);
                let _ = port.cancel(op).await;
                Err("closed")
            }
        }
    }
}

impl Login {
    /// Only the latest resume may restore or revoke a direct connection.
    /// A temporary inability to read the catalog leaves the review pending.
    pub fn resumed(self: &Arc<Self>, session: &Session, epoch: u64) {
        let login = self.clone();
        let session = session.clone();
        session.begin_resume(epoch);
        tokio::spawn(async move {
            let review = async {
                let mut delay = Duration::from_millis(100);
                loop {
                    if !session.reviewing(epoch) {
                        return;
                    }
                    let guard = login.catalog.writes.lock().await;
                    let valid = match login.catalog.revalidate_locked(&guard, &login.host).await {
                        Ok(_) => true,
                        Err("read" | "keyRead" | "busy") => {
                            drop(guard);
                            tokio::time::sleep(delay).await;
                            delay = (delay * 2).min(Duration::from_secs(2));
                            continue;
                        }
                        Err(_) => false,
                    };
                    if session.reviewing(epoch) {
                        session.reconcile_resume(epoch, valid);
                    }
                    return;
                }
            };
            tokio::select! {
                _ = session.stopping() => {}
                _ = review => {}
            }
        });
    }

    pub fn open_failure(&self, key: &str, error: Option<&moke_ssh::SshError>) -> &'static str {
        use super::login::Failure;
        if self.host.local_ssh() {
            return "launch.start";
        }
        let failure = if key == "RemoteUnsupported" {
            Failure::RemoteUnsupported
        } else if !self.host.uses_mosh() {
            return self.failure(error);
        } else if moke_domain::mosh_ssh_retry(key) {
            if key == "Unanswered" {
                Failure::MoshNoReply
            } else {
                Failure::MoshMissing
            }
        } else if key == "MoshTimeout" {
            Failure::MoshTimeout
        } else if key.starts_with("Mosh") {
            Failure::MoshFailed
        } else {
            return self.failure(error);
        };
        failure.code()
    }
}
