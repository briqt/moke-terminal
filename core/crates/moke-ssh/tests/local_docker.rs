// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Disposable sshd with two host keys, MaxAuthTries 3 and a private agent.
//! Supply MOKE_SSH_IT (host:port) and MOKE_LOCAL_IT (fixture directory).
#![cfg(unix)]

mod common;
use moke_ssh::{
    Agent, ConnectOptions, Credential, DialTicket, Hop, HostKeyInfo, HostKeyVerdict, SshConnect,
    SshError, Target,
    hooks::{AsyncHooks, GatewayLease, Hook, Question},
    known_hosts::{HostStatus, KnownHosts, Lookup},
    local::{FileProblem, Identities, LocalEvent, LocalSsh},
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Default)]
struct Observed {
    verified: usize,
    authorized: usize,
    questions: Vec<String>,
    problems: Vec<(usize, FileProblem)>,
    refused: usize,
    rejected: usize,
    lookup: Option<Lookup>,
    disconnected: bool,
}

struct Client {
    settings: LocalSsh,
    observed: Arc<Mutex<Observed>>,
    interactive: bool,
    hold: Option<Arc<tokio::sync::Notify>>,
}

impl AsyncHooks for Client {
    fn local_ssh(&self, _: Hop) -> Result<Option<LocalSsh>, SshError> {
        Ok(Some(self.settings.clone()))
    }
    fn before_local_auth(&self, _: Hop) -> Hook<()> {
        self.observed.lock().unwrap().authorized += 1;
        Box::pin(async { Ok(()) })
    }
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
        self.observed.lock().unwrap().verified += 1;
        Box::pin(async { Ok(HostKeyVerdict::Trust) })
    }
    fn credentials(&self, _: Hop, _: Box<dyn Fn() -> bool + Send>) -> Hook<Credential> {
        unreachable!()
    }
    fn auth_banner(&self, _: Hop, _: String) -> Hook<()> {
        unreachable!()
    }
    fn asks(&self) -> bool {
        self.interactive
    }
    fn ask_user(&self, _: Hop, q: Question) -> Hook<Zeroizing<String>> {
        assert!(!q.echo);
        self.observed.lock().unwrap().questions.push(q.prompt);
        if let Some(hold) = &self.hold {
            hold.notify_one();
            return Box::pin(std::future::pending());
        }
        Box::pin(async { Ok(Zeroizing::new("fixture".into())) })
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("MOKE_LOCAL_IT").unwrap()).join(name)
}

fn login(
    files: &[&str],
    records: &[&str],
    agent: Agent,
    only: bool,
    interactive: bool,
) -> (Result<(), SshError>, Observed) {
    attempt(files, records, agent, only, interactive, None, false)
}

fn attempt(
    files: &[&str],
    records: &[&str],
    agent: Agent,
    only: bool,
    interactive: bool,
    hold: Option<Arc<tokio::sync::Notify>>,
    pinned: bool,
) -> (Result<(), SshError>, Observed) {
    let addr = std::env::var("MOKE_SSH_IT").unwrap();
    let (host, port) = addr.rsplit_once(':').unwrap();
    let target = Target {
        host: host.into(),
        port: port.parse().unwrap(),
        user: std::env::var("MOKE_SSH_IT_USER").unwrap(),
    };
    let observed = Arc::new(Mutex::new(Observed::default()));
    let events = observed.clone();
    let settings = LocalSsh {
        known_hosts: KnownHosts {
            files: records.iter().map(|name| fixture(name)).collect(),
            alias: Some("alias".into()),
        },
        identities: Some(Identities {
            login_notice: if files.contains(&"agent-only") {
                "missing key".into()
            } else {
                String::new()
            },
            files: Some(files.iter().map(|name| fixture(name)).collect()),
            certificates: if files.contains(&"detached") {
                vec![fixture("signed-cert.pub")]
            } else {
                vec![]
            },
            agent,
            identities_only: only,
            ..Default::default()
        }),
        report: Arc::new(move |e| {
            let mut state = events.lock().unwrap();
            match e {
                LocalEvent::Host(lookup) => state.lookup = Some(lookup),
                LocalEvent::File { index, problem } => state.problems.push((index, problem)),
                LocalEvent::Rejected { .. } => state.rejected += 1,
                LocalEvent::Disconnected(text) => {
                    state.disconnected = text.contains("authentication failures")
                }
                LocalEvent::AgentRefused => state.refused += 1,
                _ => (),
            }
        }),
    };
    let hooks = Arc::new(Client {
        settings,
        observed: observed.clone(),
        interactive,
        hold: hold.clone(),
    });
    let server = pinned.then(|| moke_ssh::HostKeys {
        target: "different".into(),
        jump: None,
    });
    let hooks = moke_ssh::hooks::Expecting::over(server, hooks);
    let connect = SshConnect::with_provider(target, None, ConnectOptions::default(), hooks);
    let result = common::block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let login = connect.connect(common::executor());
            tokio::pin!(login);
            if let Some(hold) = hold {
                tokio::select! {
                    _ = hold.notified() => connect.cancel(),
                    _ = &mut login => panic!("expected a passphrase request"),
                }
            }
            let session = login.await?;
            assert!(session.alive());
            session.close();
            Ok(())
        })
        .await
        .unwrap()
    });
    let state = std::mem::take(&mut *observed.lock().unwrap());
    (result, state)
}

#[test]
#[ignore = "requires disposable identities and server"]
fn file_order_and_deferred_passphrases() {
    use FileProblem::*;
    for files in [&["badenc", "enc"], &["badpem", "pem"]] {
        let (result, state) = login(files, &["ec"], Agent::Disabled, false, true);
        result.unwrap();
        assert_eq!(state.verified, 0);
        assert_eq!(state.lookup.unwrap().status, HostStatus::Matches);
        assert_eq!(state.questions, ["Passphrase for key #2: "]);
        assert_eq!(state.rejected, 1);
    }
    let (result, state) = login(
        &["absent", "unsafe", "malformed", "plain", "locked"],
        &["absent", "ec"],
        Agent::Disabled,
        false,
        true,
    );
    result.unwrap();
    assert_eq!(
        state.problems,
        [(0, Missing), (1, Permission), (2, Invalid)]
    );
    assert!(state.questions.is_empty());
    let (result, state) = login(
        &["locked", "locked", "plain"],
        &["ed"],
        Agent::Disabled,
        false,
        true,
    );
    result.unwrap();
    assert_eq!(state.questions.len(), 1);
    assert_eq!(state.problems, [(0, WrongPassphrase)]);
    let (result, state) = login(&["enc", "plain"], &["ed"], Agent::Disabled, false, false);
    result.unwrap();
    assert_eq!(state.problems, [(0, PassphraseRequired)]);
    assert_eq!(
        login(&["enc"], &["ed"], Agent::Disabled, false, false).0,
        Err(SshError::AuthInput)
    );
    for file in ["pem-no-pub", "rsa", "signed", "detached"] {
        let (result, state) = login(&[file], &["ed"], Agent::Disabled, false, true);
        assert_eq!(result, Ok(()), "{file}");
        assert_eq!(state.questions.len(), usize::from(file == "pem-no-pub"));
    }
}

#[test]
#[ignore = "requires a disposable server and the public companion of a key held by a private agent"]
fn an_agent_identity_needs_no_missing_key_prompt() {
    assert!(!fixture("agent-only").exists());
    assert!(fixture("agent-only.pub").is_file());
    let (result, state) = login(
        &["agent-only"],
        &["ed"],
        Agent::Path(fixture("sock")),
        true,
        true,
    );
    result.unwrap();
    assert!(state.questions.is_empty());
    assert_eq!(state.rejected, 0);
}

#[test]
#[ignore = "requires disposable identities and server"]
fn agent_selection_and_attempt_budget() {
    let agent = || Agent::Path(fixture("sock"));
    for file in ["agent.pub", "signed-agent.pub"] {
        let (result, state) = login(&[file], &["ed"], agent(), true, false);
        result.unwrap();
        assert_eq!(state.rejected, 0);
    }
    let (result, state) = login(
        &["wrong", "wrong-copy", "wrong.pub"],
        &["ed"],
        agent(),
        true,
        false,
    );
    assert_eq!(result, Err(SshError::AuthFailed));
    assert_eq!(state.rejected, 1);
    let (result, state) = login(
        &["wrong", "wrong-copy", "wrong2"],
        &["ed"],
        agent(),
        false,
        false,
    );
    result.unwrap();
    assert_eq!(state.rejected, 2);
    let (result, state) = login(
        &["wrong", "wrong2", "wrong3", "plain"],
        &["ed"],
        Agent::Disabled,
        false,
        false,
    );
    assert!(result.is_err());
    assert!(state.disconnected);
}

#[test]
#[ignore = "requires disposable identities and server"]
fn trust_precedes_identity_access() {
    let (result, state) = attempt(&["enc"], &["ec"], Agent::Disabled, false, true, None, true);
    assert_eq!(result, Err(SshError::OtherHostKey));
    assert_eq!(state.authorized, 0);
    let hold = Arc::new(tokio::sync::Notify::new());
    let (result, state) = attempt(
        &["enc", "plain"],
        &["ec"],
        Agent::Disabled,
        false,
        true,
        Some(hold),
        false,
    );
    assert_eq!(result, Err(SshError::Cancelled));
    assert_eq!(state.questions.len(), 1);
    for (records, want) in [
        (vec!["ed", "revoked-ed"], SshError::HostKeyRejected),
        (vec!["changed"], SshError::HostKeyChanged),
    ] {
        let (result, state) = login(&["enc"], &records, Agent::Disabled, false, true);
        assert_eq!(result, Err(want));
        assert_eq!((state.verified, state.authorized), (0, 0));
        assert!(state.questions.is_empty());
    }
    let (result, state) = login(&["plain"], &["unknown"], Agent::Disabled, false, false);
    result.unwrap();
    assert!(state.lookup.unwrap().unsupported_ca);
    assert_eq!(state.verified, 1);
}

#[test]
#[ignore = "requires disposable identities and server"]
fn refusal_abandons_only_the_current_signature() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let path = fixture("refusing.sock");
    let listener = common::block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let agent = common::executor().handle().spawn(async move {
        tokio::time::timeout(Duration::from_secs(12), async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let key = std::fs::read_to_string(fixture("agent.pub")).unwrap();
            let blob = ssh_key::PublicKey::from_openssh(&key)
                .unwrap()
                .to_bytes()
                .unwrap();
            for expected in [27, 11, 13] {
                let n = stream.read_u32().await.unwrap();
                assert!((1..65536).contains(&n));
                let mut frame = vec![0; n as usize];
                stream.read_exact(&mut frame).await.unwrap();
                assert_eq!(frame[0], expected);
                let mut reply = vec![5];
                if expected == 11 {
                    reply = vec![12, 0, 0, 0, 1];
                    reply.extend((blob.len() as u32).to_be_bytes());
                    reply.extend(&blob);
                    reply.extend([0; 4]);
                }
                stream.write_u32(reply.len() as u32).await.unwrap();
                stream.write_all(&reply).await.unwrap();
            }
        })
        .await
    });
    let (result, state) = login(
        &["agent.pub", "plain"],
        &["ed"],
        Agent::Path(path),
        true,
        false,
    );
    common::block_on(agent).unwrap().unwrap();
    result.unwrap();
    assert_eq!(state.refused, 1);
    assert_eq!(state.rejected, 0);
}
