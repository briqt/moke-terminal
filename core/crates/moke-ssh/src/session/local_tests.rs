// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exercise the real key exchange and authentication over in-memory streams.
use super::*;
use crate::{
    Agent, Credential, DialTicket,
    hooks::{Expecting, GatewayLease, Hook, Question},
    known_hosts::{HostStatus, KnownHosts},
    local::{FileProblem, Identities},
    runtime::{block_on, executor},
    test_dir::TestDir,
};
use russh::server;
use ssh_key::{PrivateKey, private::Ed25519Keypair};
use std::{
    path::PathBuf,
    sync::{Mutex, atomic::AtomicUsize},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Notify,
};
use zeroize::Zeroizing;

const ENCRYPTED: &str = include_str!("../../tests/fixtures/keys/corpus/ossh-ed25519-enc");
const PEM: &str = include_str!("../../tests/fixtures/keys/corpus/pem-rsa2048-enc");

fn key(seed: u8) -> PrivateKey {
    Ed25519Keypair::from_seed(&[seed; 32]).into()
}
fn public(seed: u8) -> String {
    key(seed).public_key().to_openssh().unwrap()
}
fn endpoint(host: &str) -> Target {
    Target {
        host: host.into(),
        port: 22,
        user: "test".into(),
    }
}

#[derive(Default)]
struct Events {
    lookups: Vec<(Hop, HostStatus)>,
    steps: Vec<&'static str>,
    mismatches: Vec<(Hop, String, String)>,
    questions: Vec<(String, String)>,
    problems: Vec<FileProblem>,
}

struct Hooks {
    records: KnownHosts,
    jump: KnownHosts,
    files: Vec<PathBuf>,
    notice: String,
    defaults: bool,
    agent: Agent,
    answer: Option<&'static str>,
    changed: bool,
    app_conflict: bool,
    open_file: Option<Arc<crate::local::OpenFile>>,
    enabled: bool,
    waiting: Arc<Notify>,
    events: Arc<Mutex<Events>>,
}

impl Hooks {
    fn new() -> Self {
        Self {
            records: KnownHosts::default(),
            jump: KnownHosts::default(),
            files: vec![],
            notice: String::new(),
            defaults: false,
            agent: Agent::Disabled,
            answer: Some("pw-test"),
            changed: false,
            app_conflict: false,
            open_file: None,
            enabled: true,
            waiting: Default::default(),
            events: Default::default(),
        }
    }
    fn connect(self: &Arc<Self>) -> SshConnect {
        SshConnect::with_provider(
            endpoint("original"),
            None,
            ConnectOptions::default(),
            self.clone(),
        )
    }
}
impl AsyncHooks for Hooks {
    fn report(&self, hop: Hop, report: crate::hooks::Report<'_>) {
        if let crate::hooks::Report::DifferentServer {
            expected,
            presented,
        } = report
        {
            self.events
                .lock()
                .unwrap()
                .mismatches
                .push((hop, expected.into(), presented.into()));
        }
    }
    fn configured_auth(&self, _: Hop) -> Option<crate::local::ConfiguredAuth> {
        self.open_file
            .is_some()
            .then_some(crate::local::ConfiguredAuth {
                public_key: true,
                password: true,
                ..Default::default()
            })
    }
    fn configured_files(&self, _: Hop) -> Option<Arc<crate::local::OpenFile>> {
        self.open_file.clone()
    }
    fn local_ssh(&self, hop: Hop) -> Result<Option<LocalSsh>, SshError> {
        if !self.enabled {
            return Ok(None);
        }
        let events = self.events.clone();
        Ok(Some(LocalSsh {
            known_hosts: match hop {
                Hop::Target => self.records.clone(),
                Hop::Jump => self.jump.clone(),
            },
            identities: Some(Identities {
                files: (!self.defaults).then(|| self.files.clone()),
                defaults: self.files.clone(),
                login_notice: self.notice.clone(),
                agent: self.agent.clone(),
                ..Default::default()
            }),
            report: Arc::new(move |event| {
                let mut seen = events.lock().unwrap();
                match event {
                    LocalEvent::AgentUnavailable => seen.steps.push("unavailable"),
                    LocalEvent::AgentEmpty => seen.steps.push("empty"),
                    LocalEvent::Host(status) => seen.lookups.push((hop, status.status)),
                    LocalEvent::File { problem, .. } => seen.problems.push(problem),
                    _ => (),
                }
            }),
        }))
    }
    fn before_local_auth(&self, _: Hop) -> Hook<()> {
        let mut events = self.events.lock().unwrap();
        let stale = self.changed && events.steps.contains(&"ask");
        events.steps.push("check");
        Box::pin(async move {
            if stale {
                Err(SshError::Dial {
                    code: "changed".into(),
                })
            } else {
                Ok(())
            }
        })
    }
    fn before_dial(&self, _: Hop) -> Hook<()> {
        unreachable!()
    }
    fn open_dial(&self, _: Hop) -> Hook<Option<GatewayLease>> {
        unreachable!()
    }
    fn dial_error(&self, _: Arc<DialTicket>) -> Hook<Option<String>> {
        unreachable!()
    }
    fn verify_host_key(&self, _: Hop, _: HostKeyInfo) -> Hook<HostKeyVerdict> {
        self.events.lock().unwrap().steps.push("verify");
        let changed = self.app_conflict;
        Box::pin(async move {
            Ok(if changed {
                HostKeyVerdict::Changed
            } else {
                HostKeyVerdict::Trust
            })
        })
    }
    fn credentials(&self, _: Hop, _: Box<dyn Fn() -> bool + Send>) -> Hook<Credential> {
        self.events.lock().unwrap().steps.push("credentials");
        Box::pin(async {
            Ok(Credential::Key {
                pem: ENCRYPTED.into(),
                passphrase: Some("pw-test".into()),
            })
        })
    }
    fn auth_banner(&self, _: Hop, _: String) -> Hook<()> {
        unreachable!()
    }
    fn asks(&self) -> bool {
        true
    }
    fn ask_user(&self, _: Hop, q: Question) -> Hook<Zeroizing<String>> {
        assert!(!q.echo);
        self.events
            .lock()
            .unwrap()
            .questions
            .push((q.lead, q.prompt));
        self.events.lock().unwrap().steps.push("ask");
        match self.answer {
            Some(answer) => Box::pin(async move { Ok(Zeroizing::new(answer.into())) }),
            None => {
                self.waiting.notify_one();
                Box::pin(std::future::pending())
            }
        }
    }
}

#[derive(Clone, Default)]
struct Server(Arc<AtomicUsize>, bool);
impl server::Handler for Server {
    type Error = russh::Error;
    async fn auth_password(&mut self, _: &str, value: &str) -> Result<server::Auth, Self::Error> {
        if self.1 && value == "pw-test" {
            Ok(server::Auth::Accept)
        } else {
            Ok(server::Auth::reject())
        }
    }
    async fn auth_publickey(
        &mut self,
        _: &str,
        _: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth, Self::Error> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(server::Auth::Accept)
    }
}

async fn login(
    connect: &SshConnect,
    hop: Hop,
    server: impl server::Handler<Error = russh::Error> + Send + 'static,
    close: Option<Arc<Notify>>,
) -> Result<Link, SshError> {
    let (a, b) = tokio::io::duplex(65536);
    let seed = if hop == Hop::Target { 1 } else { 2 };
    let config = server::Config {
        keys: vec![key(seed)],
        auth_rejection_time: Duration::ZERO,
        ..Default::default()
    };
    let mut auth = auth::Authentication::new(
        executor(),
        connect.stop.clone(),
        connect.disconnected.clone(),
    );
    let stop = if hop == Hop::Target {
        &connect.stop
    } else {
        &connect.jump_stop
    };
    let serve = async {
        let session = server::run_stream(Arc::new(config), b, server)
            .await
            .unwrap();
        if let Some(close) = close {
            close.notified().await;
            session
                .handle()
                .disconnect(
                    russh::Disconnect::ByApplication,
                    "closed".into(),
                    String::new(),
                )
                .await
                .unwrap();
        }
        (session,)
    };
    let (result, _) = tokio::join!(connect.login(a, hop, stop, &mut auth), serve);
    result
}

fn run(work: impl Future<Output = ()>) {
    block_on(async {
        timeout(Duration::from_secs(8), work)
            .await
            .expect("login did not finish")
    })
}

#[test]
fn a_missed_heartbeat_during_a_probe_is_not_a_refused_command() {
    struct Silent(Arc<Notify>);
    impl server::Handler for Silent {
        type Error = russh::Error;

        async fn auth_publickey(
            &mut self,
            _: &str,
            _: server::VerifiedPublicKey<'_>,
        ) -> Result<server::Auth, Self::Error> {
            Ok(server::Auth::Accept)
        }

        async fn channel_open_session(
            &mut self,
            _: Channel<server::Msg>,
            reply: server::ChannelOpenHandle,
            _: &mut server::Session,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            Ok(())
        }

        async fn exec_request(
            &mut self,
            _: russh::ChannelId,
            _: &[u8],
            _: &mut server::Session,
        ) -> Result<(), Self::Error> {
            // Stop processing packets, including keepalives, only after exec.
            let _ = timeout(Duration::from_secs(6), self.0.notified()).await;
            Ok(())
        }
    }
    run(async {
        let mut hooks = Hooks::new();
        hooks.enabled = false;
        let mut connect = Arc::new(hooks).connect();
        connect.heartbeat_test = Some(Duration::from_millis(100));
        let release = Arc::new(Notify::new());
        let target = login(&connect, Hop::Target, Silent(release.clone()), None)
            .await
            .unwrap();
        let session = SshSession {
            short_exec: false,
            executor: executor(),
            disconnected: connect.disconnected,
            route: Route {
                target: connect.stop,
                jump: connect.jump_stop,
            },
            target,
            peer: Some("127.0.0.1:22".parse().unwrap()),
            jump: None,
            file_openings: Arc::new(Semaphore::new(1)),
        };
        let result = session.probe("pending", Duration::from_secs(4)).await;
        release.notify_one();
        assert!(!session.alive());
        assert_eq!(result, Probe::ConnectionLost);
    });
}

#[test]
fn relay_dials_the_literal_but_checks_the_original_name_before_secrets() {
    run(async {
        let dir = TestDir::new();
        let ec = crate::keys::load_private_key(
            include_str!("../../tests/fixtures/keys/corpus/pem-ecdsa256-plain"),
            None,
        )
        .unwrap();
        let ec = ec.public_key().to_openssh().unwrap();
        for (n, entry, status, error) in [
            (
                1,
                format!("@revoked original {}", public(1)),
                HostStatus::Revoked,
                SshError::HostKeyRejected,
            ),
            (
                2,
                format!("original {ec}"),
                HostStatus::Changed,
                SshError::HostKeyChanged,
            ),
        ] {
            let mut hooks = Hooks::new();
            let (agent, _) = tokio::io::duplex(128);
            let socket = Arc::new(Mutex::new(Some(agent)));
            hooks.agent = Agent::Memory(socket.clone());
            hooks.files.push(dir.0.join("absent"));
            hooks
                .records
                .files
                .push(dir.write(&n.to_string(), format!("{entry}\n127.0.0.1 {}", public(1))));
            let hooks = Arc::new(hooks);
            let dial = hooks.connect().with_dial_host(Some("127.0.0.1".into()));
            assert_eq!(dial.target_address(), "127.0.0.1");
            let result = login(&dial, Hop::Target, Server::default(), None).await;
            assert_eq!(result.err(), Some(error));
            let events = hooks.events.lock().unwrap();
            assert_eq!(events.lookups, [(Hop::Target, status)]);
            assert!(events.steps.is_empty() && events.problems.is_empty());
            assert!(socket.lock().unwrap().is_some());
        }
    })
}

#[test]
fn a_configured_match_still_checks_the_application_fingerprint() {
    run(async {
        let dir = TestDir::new();
        let mut hooks = Hooks::new();
        hooks.app_conflict = true;
        hooks.open_file = Some(Arc::new(|path| std::fs::File::open(path)));
        hooks
            .records
            .files
            .push(dir.write("known", format!("original {}", public(1))));
        let hooks = Arc::new(hooks);
        let result = login(&hooks.connect(), Hop::Target, Server::default(), None).await;
        assert_eq!(result.err(), Some(SshError::HostKeyChanged));
        let events = hooks.events.lock().unwrap();
        assert_eq!(events.lookups, [(Hop::Target, HostStatus::Matches)]);
        assert_eq!(events.steps, ["verify"]);
    })
}

#[test]
fn configured_files_use_only_the_handles_approved_for_the_attempt() {
    run(async {
        let dir = TestDir::new();
        let trust = dir.write("approved-trust", format!("original {}", public(1)));
        let key = dir.write("approved-key", ENCRYPTED);
        let records = KnownHosts {
            files: vec![trust.clone()],
            alias: None,
        };
        let denied = |_: &std::path::Path| Err(std::io::ErrorKind::PermissionDenied.into());
        assert!(
            records
                .read_with(&endpoint("original"), Some(&denied), || false)
                .is_err()
        );
        for denied in [
            None,
            Some("identity"),
            Some("identity-cert.pub"),
            Some("identity.pub"),
        ] {
            let mut hooks = Hooks::new();
            hooks.records.files.push(dir.0.join("trust"));
            hooks.files.push(dir.0.join("identity"));
            let seen = Arc::new(Mutex::new(vec![]));
            let (seen_by_open, trust, key) = (seen.clone(), trust.clone(), key.clone());
            hooks.open_file = Some(Arc::new(move |path| {
                let name = path.file_name().unwrap().to_str().unwrap();
                seen_by_open.lock().unwrap().push(name.to_owned());
                if denied == Some(name) {
                    return Err(std::io::ErrorKind::PermissionDenied.into());
                }
                match name {
                    "trust" => std::fs::File::open(&trust),
                    "identity" if denied == Some("identity.pub") => {
                        Err(std::io::ErrorKind::NotFound.into())
                    }
                    "identity" => std::fs::File::open(&key),
                    "identity-cert.pub" => Err(std::io::ErrorKind::NotFound.into()),
                    _ => panic!("unexpected file"),
                }
            }));
            let hooks = Arc::new(hooks);
            let server = Server::default();
            let result = login(&hooks.connect(), Hop::Target, server.clone(), None).await;
            assert_eq!(result.is_ok(), denied.is_none());
            assert_eq!(
                server.0.load(Ordering::Relaxed),
                usize::from(denied.is_none())
            );
            let mut expected = vec!["trust", "identity-cert.pub"];
            if denied != Some("identity-cert.pub") {
                expected.push("identity");
            }
            if denied == Some("identity.pub") {
                expected.push("identity.pub");
            }
            assert_eq!(*seen.lock().unwrap(), expected);
            if denied.is_some() {
                assert!(!hooks.events.lock().unwrap().steps.contains(&"ask"));
            }
        }
    })
}

#[test]
#[cfg(unix)]
fn a_shared_default_is_not_read_and_does_not_block_the_next_method() {
    use std::{fs::File, io::Seek, os::unix::fs::PermissionsExt};
    run(async {
        let dir = TestDir::new();
        let bad = dir.write("first", ENCRYPTED);
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o644)).unwrap();
        let good = dir.write(
            "second",
            include_str!("../../tests/fixtures/keys/corpus/ossh-ed25519-plain"),
        );
        for next_key in [true, false] {
            let mut hooks = Hooks::new();
            hooks.defaults = true;
            hooks.files.push(bad.clone());
            if next_key {
                hooks.files.push(good.clone());
            }
            let mut original = File::open(&bad).unwrap();
            let approved = original.try_clone().unwrap();
            hooks.open_file = Some(Arc::new(move |path| {
                match path.file_name().unwrap().to_str().unwrap() {
                    "first" => approved.try_clone(),
                    "second" | "first-cert.pub" | "second-cert.pub" => File::open(path),
                    _ => panic!("must not use the shared key's companion"),
                }
            }));
            let hooks = Arc::new(hooks);
            let server = Server(Default::default(), true);
            let result = login(&hooks.connect(), Hop::Target, server.clone(), None).await;
            assert_eq!(original.stream_position().unwrap(), 0);
            assert!(result.is_ok());
            assert_eq!(server.0.load(Ordering::Relaxed), usize::from(next_key));
            let events = hooks.events.lock().unwrap();
            assert_eq!(events.steps.contains(&"ask"), !next_key);
        }
    })
}

#[test]
fn matching_local_record_cannot_override_a_pin() {
    run(async {
        let dir = TestDir::new();
        let mut hooks = Hooks::new();
        hooks
            .records
            .files
            .push(dir.write("known", format!("original {}", public(1))));
        let hooks = Arc::new(hooks);
        let pinned = Expecting::over(
            Some(HostKeys {
                target: "other".into(),
                jump: None,
            }),
            hooks.clone(),
        );
        let dial = SshConnect::with_provider(
            endpoint("original"),
            None,
            ConnectOptions::default(),
            pinned,
        );
        assert_eq!(
            login(&dial, Hop::Target, Server::default(), None)
                .await
                .err(),
            Some(SshError::OtherHostKey)
        );
        let events = hooks.events.lock().unwrap();
        assert!(events.steps.is_empty());
        let [(hop, expected, presented)] = events.mismatches.as_slice() else {
            panic!("expected one rejected fingerprint");
        };
        assert_eq!(*hop, Hop::Target);
        assert_eq!(expected, "other");
        assert!(presented.starts_with("SHA256:"));
    })
}

#[test]
fn hops_have_separate_files_and_aliases() {
    run(async {
        let dir = TestDir::new();
        let mut hooks = Hooks::new();
        hooks.jump = KnownHosts {
            alias: Some("JumpAlias".into()),
            files: vec![dir.write("first", format!("jumpalias {}", public(2)))],
        };
        hooks.records = KnownHosts {
            alias: Some("TargetAlias".into()),
            files: vec![dir.write("second", format!("targetalias {}", public(1)))],
        };
        hooks.files.push(dir.write("key", ENCRYPTED));
        let hooks = Arc::new(hooks);
        let connect = SshConnect::with_provider(
            endpoint("target"),
            Some(endpoint("jump")),
            ConnectOptions::default(),
            hooks.clone(),
        );
        let _jump = login(&connect, Hop::Jump, Server::default(), None)
            .await
            .unwrap();
        let _target = login(&connect, Hop::Target, Server::default(), None)
            .await
            .unwrap();
        let events = hooks.events.lock().unwrap();
        assert_eq!(
            events.lookups,
            [
                (Hop::Jump, HostStatus::Matches),
                (Hop::Target, HostStatus::Matches)
            ]
        );
        assert!(!events.steps.contains(&"verify"));
    })
}

#[test]
fn a_later_key_can_sign_in_without_a_missing_key_notice_even_when_it_needs_unlocking() {
    run(async {
        let dir = TestDir::new();
        for (name, content, questions) in [
            (
                "plain",
                include_str!("../../tests/fixtures/keys/corpus/ossh-ed25519-plain"),
                0,
            ),
            ("encrypted", ENCRYPTED, 1),
        ] {
            let mut hooks = Hooks::new();
            hooks.files = vec![dir.0.join("absent"), dir.write(name, content)];
            hooks.notice = "missing key".into();
            hooks.open_file = Some(Arc::new(|path| std::fs::File::open(path)));
            let hooks = Arc::new(hooks);
            login(&hooks.connect(), Hop::Target, Server::default(), None)
                .await
                .unwrap();
            let events = hooks.events.lock().unwrap();
            assert_eq!(events.problems, [FileProblem::Missing]);
            assert_eq!(events.questions.len(), questions);
            assert!(events.questions.iter().all(|(lead, _)| lead.is_empty()));
        }
    })
}

#[test]
fn retry_the_named_key_before_trying_another_method() {
    run(async {
        let dir = TestDir::new();
        let key = dir.write(
            "work\u{61c}\u{200e}\u{200f}\u{202e}\u{2066}station",
            ENCRYPTED,
        );
        let mut hooks = Hooks::new();
        hooks.answer = Some("mistyped");
        hooks.files.push(key);
        let hooks = Arc::new(hooks);
        let result = login(&hooks.connect(), Hop::Target, Server::default(), None).await;
        assert_eq!(result.err(), Some(SshError::AuthFailed));
        let events = hooks.events.lock().unwrap();
        assert_eq!(events.questions.len(), 3);
        for (i, (lead, prompt)) in events.questions.iter().enumerate() {
            assert!(prompt.contains("work\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}station"));
            assert_eq!(lead.is_empty(), i == 0);
        }
    })
}

#[test]
fn empty_answer_skips_the_key_without_retrying_it() {
    run(async {
        let dir = TestDir::new();
        let encrypted = dir.write("key", ENCRYPTED);
        let plain = dir.write(
            "next",
            include_str!("../../tests/fixtures/keys/corpus/ossh-ed25519-plain"),
        );
        for retry in [false, true] {
            let mut hooks = Hooks::new();
            hooks.answer = Some("");
            hooks.files.push(encrypted.clone());
            if retry {
                hooks.files.push(plain.clone());
            }
            let hooks = Arc::new(hooks);
            let result = login(&hooks.connect(), Hop::Target, Server::default(), None).await;
            assert_eq!(hooks.events.lock().unwrap().questions.len(), 1);
            assert_eq!(result.err(), (!retry).then_some(SshError::AuthFailed));
            assert!(hooks.events.lock().unwrap().problems.is_empty());
        }
    })
}

#[test]
fn changed_route_stops_before_derivation_and_wrong_companion_never_signs() {
    run(async {
        let dir = TestDir::new();
        let pem = dir.write("key", PEM);
        dir.write("key.pub", public(3));
        for changed in [true, false] {
            let mut hooks = Hooks::new();
            hooks.changed = changed;
            hooks.files.push(pem.clone());
            let hooks = Arc::new(hooks);
            let server = Server::default();
            let permit = if changed {
                Some(executor().derivation().try_acquire_owned().unwrap())
            } else {
                None
            };
            let result = login(&hooks.connect(), Hop::Target, server.clone(), None).await;
            drop(permit);
            assert_eq!(server.0.load(Ordering::Relaxed), 0);
            let events = hooks.events.lock().unwrap();
            assert_eq!(events.steps, ["verify", "check", "ask", "check"]);
            if changed {
                assert_eq!(
                    result.err(),
                    Some(SshError::Dial {
                        code: "changed".into()
                    })
                );
                assert!(events.problems.is_empty());
            } else {
                assert_eq!(result.err(), Some(SshError::AuthFailed));
                assert_eq!(events.problems, [FileProblem::KeyMismatch]);
            }
        }
    })
}

#[test]
fn disconnect_ends_a_pending_passphrase() {
    run(async {
        let dir = TestDir::new();
        let mut hooks = Hooks::new();
        hooks.answer = None;
        hooks.files.push(dir.write("key", ENCRYPTED));
        let hooks = Arc::new(hooks);
        let result = login(
            &hooks.connect(),
            Hop::Target,
            Server::default(),
            Some(hooks.waiting.clone()),
        )
        .await;
        assert_eq!(
            result.err(),
            Some(SshError::Io {
                kind: IoKind::Reset
            })
        );
        assert_eq!(
            hooks.events.lock().unwrap().steps,
            ["verify", "check", "ask"]
        );
    })
}

#[test]
fn agent_listing_distinguishes_a_broken_connection_from_an_empty_list() {
    run(async {
        for empty in [false, true] {
            let (agent, mut fake) = tokio::io::duplex(4096);
            let mut hooks = Hooks::new();
            hooks.agent = Agent::Memory(Arc::new(Mutex::new(Some(agent))));
            let hooks = Arc::new(hooks);
            let serve = async move {
                if empty {
                    for kind in [27, 11] {
                        let n = fake.read_u32().await.unwrap();
                        assert!((1..4096).contains(&n));
                        let mut frame = vec![0; n as usize];
                        fake.read_exact(&mut frame).await.unwrap();
                        assert_eq!(frame[0], kind);
                        if kind == 27 {
                            fake.write_all(&[0, 0, 0, 1, 5]).await.unwrap();
                        } else {
                            fake.write_all(&[0, 0, 0, 5, 12, 0, 0, 0, 0]).await.unwrap();
                        }
                    }
                }
            };
            let connect = hooks.connect();
            let (result, ()) =
                tokio::join!(login(&connect, Hop::Target, Server::default(), None), serve);
            assert_eq!(result.err(), Some(SshError::AuthFailed));
            let expected = if empty { "empty" } else { "unavailable" };
            assert_eq!(hooks.events.lock().unwrap().steps.last(), Some(&expected));
        }
    })
}

#[test]
fn disconnect_ends_a_pending_agent_signature() {
    run(async {
        let (agent, mut fake) = tokio::io::duplex(4096);
        let mut hooks = Hooks::new();
        hooks.agent = Agent::Memory(Arc::new(Mutex::new(Some(agent))));
        let hooks = Arc::new(hooks);
        let serve = async {
            for kind in [27, 11, 13] {
                let n = fake.read_u32().await.unwrap();
                assert!((1..4096).contains(&n));
                let mut frame = vec![0; n as usize];
                fake.read_exact(&mut frame).await.unwrap();
                assert_eq!(frame[0], kind);
                match kind {
                    27 => fake.write_all(&[0, 0, 0, 1, 5]).await.unwrap(),
                    11 => {
                        let blob = key(4).public_key().to_bytes().unwrap();
                        fake.write_u32(13 + blob.len() as u32).await.unwrap();
                        fake.write_all(&[12, 0, 0, 0, 1]).await.unwrap();
                        fake.write_u32(blob.len() as u32).await.unwrap();
                        fake.write_all(&blob).await.unwrap();
                        fake.write_u32(0).await.unwrap();
                    }
                    _ => {
                        hooks.waiting.notify_one();
                        assert_eq!(fake.read(&mut [0]).await.unwrap(), 0);
                    }
                }
            }
        };
        let connect = hooks.connect();
        let (result, ()) = tokio::join!(
            login(
                &connect,
                Hop::Target,
                Server::default(),
                Some(hooks.waiting.clone())
            ),
            serve
        );
        assert_eq!(
            result.err(),
            Some(SshError::Io {
                kind: IoKind::Reset
            })
        );
    })
}

#[test]
fn disabled_settings_preserve_the_algorithm_lists_and_credential_order() {
    let actual = algorithms(None);
    let original = crate::hostkey::preferred();
    assert_eq!(actual.key, original.key);
    assert_eq!(actual.host_key_certificates, original.host_key_certificates);
    assert_eq!(actual.kex, original.kex);
    assert_eq!(actual.cipher, original.cipher);
    assert_eq!(actual.mac, original.mac);
    assert_eq!(actual.compression, original.compression);
    run(async {
        let mut hooks = Hooks::new();
        hooks.enabled = false;
        let hooks = Arc::new(hooks);
        let _link = login(&hooks.connect(), Hop::Target, Server::default(), None)
            .await
            .unwrap();
        let events = hooks.events.lock().unwrap();
        assert_eq!(events.steps, ["verify", "credentials"]);
        assert!(events.lookups.is_empty());
    });
}

#[test]
fn signing_probe_preserves_queued_input() {
    run(async {
        let (stream, mut peer) = tokio::io::duplex(128);
        let (mut reader, probe) = signing::watch(stream);
        peer.write_all(b"first").await.unwrap();
        std::future::poll_fn(|cx| {
            assert!(probe(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(probe);
        peer.write_all(b"next").await.unwrap();
        let mut data = [0; 9];
        reader.read_exact(&mut data).await.unwrap();
        assert_eq!(&data, b"firstnext");
    });
}
