// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Local identities live only for one verified hop.

mod files;
mod sign;

use super::*;
use crate::local::{ConfiguredAuth, FileProblem as Problem, Identities, LocalEvent, OpenFile};
use files::{FileKey, Material};
use russh::keys::agent::AgentIdentity;
use sign::{Failure, Source};
use ssh_key::{Certificate, HashAlg, PublicKey};
use std::{collections::HashSet, path::PathBuf};

#[derive(Debug, PartialEq)]
enum Candidate {
    File(usize),
    Agent(usize),
}

fn order(ids: &Identities, agents: usize) -> Vec<Candidate> {
    let files = ids.files.as_ref().unwrap_or(&ids.defaults);
    let mut seen = HashSet::new();
    let files = files
        .iter()
        .enumerate()
        .filter(|(_, path)| seen.insert(*path))
        .map(|(n, _)| Candidate::File(n));
    let agents = (0..agents).map(Candidate::Agent);
    if ids.identities_only {
        files.collect()
    } else if ids.files.is_some() {
        files.chain(agents).collect()
    } else {
        agents.chain(files).collect()
    }
}

#[derive(Debug, PartialEq)]
enum Next {
    Done,
    Key,
    Password,
    Interactive,
    Stop,
}

fn next(result: &AuthResult, auth: Option<ConfiguredAuth>, keys_left: bool) -> Next {
    match result {
        AuthResult::Success => Next::Done,
        AuthResult::Failure {
            remaining_methods: more,
            partial_success,
        } => {
            let key = keys_left
                && auth.is_none_or(|a| a.public_key)
                && more.contains(&MethodKind::PublicKey);
            let continue_login = *partial_success || auth.is_some();
            if key && !partial_success {
                Next::Key
            } else if continue_login
                && auth.is_none_or(|a| a.keyboard_interactive)
                && more.contains(&MethodKind::KeyboardInteractive)
            {
                Next::Interactive
            } else if continue_login
                && auth.is_none_or(|a| a.password)
                && more.contains(&MethodKind::Password)
            {
                Next::Password
            } else if key {
                Next::Key
            } else {
                Next::Stop
            }
        }
    }
}

fn matching_agent(agents: &[AgentIdentity], key: &PublicKey) -> Option<usize> {
    agents
        .iter()
        .position(|identity| identity.public_key().key_data() == key.key_data())
}

fn identity(public: PublicKey, certs: &[Certificate], agents: &[AgentIdentity]) -> AgentIdentity {
    if let Some(cert) = certs
        .iter()
        .find(|cert| cert.public_key() == public.key_data())
    {
        return cert.clone().into();
    }
    for agent in agents {
        if let AgentIdentity::Certificate { certificate, .. } = agent
            && certificate.cert_type().is_user()
            && certificate.public_key() == public.key_data()
        {
            return agent.clone();
        }
    }
    public.into()
}

type Report = Arc<dyn Fn(LocalEvent) + Send + Sync>;

impl Authentication {
    async fn read<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, SshError> {
        let stop = self.stop.clone();
        let disconnected = self.disconnected.clone();
        let read = self.executor.local_file(move || {
            check_active(&stop, &disconnected)?;
            Ok(work())
        });
        tokio::select! {
            biased;
            _ = self.stop.cancelled() => Err(SshError::Cancelled),
            _ = self.disconnected.cancelled() => Err(SshError::Io {kind:IoKind::Reset}),
            result = read => result,
        }
    }

    async fn certificates(
        &self,
        ids: &Identities,
        report: &Report,
        open_file: Option<&Arc<OpenFile>>,
    ) -> Result<Vec<Certificate>, SshError> {
        let explicit = !ids.certificates.is_empty();
        let paths: Vec<PathBuf> = if explicit {
            ids.certificates.clone()
        } else {
            ids.files
                .as_ref()
                .unwrap_or(&ids.defaults)
                .iter()
                .map(|p| files::adjacent(p))
                .collect()
        };
        let mut certs = Vec::new();
        for (index, path) in paths.into_iter().enumerate() {
            let open = open_file.cloned();
            match self
                .read(move || files::certificate(&path, open.as_deref()))
                .await?
            {
                Ok(cert) => certs.push(cert),
                Err(Problem::Missing) if !explicit => (),
                Err(problem @ (Problem::Permission | Problem::Unreadable))
                    if open_file.is_some() =>
                {
                    report(LocalEvent::Certificate { index, problem });
                    return Err(SshError::AuthFailed);
                }
                Err(problem) => report(LocalEvent::Certificate { index, problem }),
            }
        }
        Ok(certs)
    }

    pub(crate) async fn local<H: Handler>(
        &mut self,
        handle: &mut Handle<H>,
        peer: &Peer<'_>,
        ids: Identities,
        report: Report,
        open_file: Option<Arc<OpenFile>>,
        mut left: Duration,
    ) -> Result<(), SshError> {
        self.jump_key = None;
        check_active(&self.stop, &self.disconnected)?;
        let methods = peer.hooks.configured_auth(peer.hop);
        let mut latest = within(&mut left, handle.authenticate_none(peer.user)).await?;
        let mut action = next(&latest, methods, true);
        if action != Next::Key {
            return finish(action, handle, peer, left, false, false, ids.login_notice).await;
        }
        let certs = self.certificates(&ids, &report, open_file.as_ref()).await?;
        let (mut client, agents) = match ids.agent.identities(handle.agent_session_binding()).await
        {
            Some((client, agents)) => {
                if agents.is_empty() {
                    report(LocalEvent::AgentEmpty);
                }
                (Some(client), agents)
            }
            None => {
                if !matches!(ids.agent, crate::Agent::Disabled) {
                    report(LocalEvent::AgentUnavailable);
                }
                (None, Vec::new())
            }
        };
        let paths = ids.files.as_ref().unwrap_or(&ids.defaults);
        let mut tried = HashSet::new();
        let mut exhausted = false;
        let mut needs_input = false;
        let mut candidates = order(&ids, agents.len());
        if ids.identities_only && !ids.certificates.is_empty() {
            // An explicit certificate also names its signing key, even if
            // there is no IdentityFile and only the agent holds that key.
            for cert in &certs {
                if let Some(n) = agents
                    .iter()
                    .position(|a| a.public_key().key_data() == cert.public_key())
                {
                    candidates.push(Candidate::Agent(n));
                }
            }
        }
        for candidate in candidates {
            check_active(&self.stop, &self.disconnected)?;
            let (public, material, index) = match candidate {
                Candidate::Agent(n) => (
                    agents[n].public_key().into_owned(),
                    Material::Public(Problem::NoAgentKey),
                    None,
                ),
                Candidate::File(n) => {
                    let path = paths[n].clone();
                    let open = open_file.clone();
                    let loaded = self
                        .read(move || files::load(&path, open.as_deref()))
                        .await?;
                    let file = match loaded {
                        Ok(Some(file)) => file,
                        Ok(None) => {
                            report(LocalEvent::File {
                                index: n,
                                problem: Problem::Permission,
                            });
                            continue;
                        }
                        Err(problem) => {
                            if problem != Problem::Missing || ids.files.is_some() {
                                report(LocalEvent::File { index: n, problem });
                            }
                            if open_file.is_some()
                                && matches!(problem, Problem::Permission | Problem::Unreadable)
                            {
                                return Err(SshError::AuthFailed);
                            }
                            continue;
                        }
                    };
                    match file {
                        FileKey {
                            public: Some(key),
                            material,
                        } => (key, material, Some(n)),
                        // Encrypted formats with neither a public header nor a companion.
                        FileKey {
                            public: None,
                            material: Material::Encrypted(bytes),
                        } => match sign::unlock(self, peer, &paths[n], bytes).await {
                            Ok(key) => (key.public_key().clone(), Material::Ready(key), Some(n)),
                            Err(failure) => {
                                exhausted |=
                                    matches!(failure, Failure::File(Problem::WrongPassphrase));
                                needs_input |= failed(failure, Some(n), &report, &mut client)?;
                                continue;
                            }
                        },
                        _ => return Err(SshError::AuthFailed),
                    }
                }
            };
            let fingerprint = public.fingerprint(HashAlg::Sha256);
            if tried.contains(&fingerprint) {
                continue;
            }
            let agent = matching_agent(&agents, &public).and_then(|n| agents.get(n));
            let offered = identity(public, &certs, &agents);
            let source = match (client.as_mut(), agent, index, material) {
                (Some(client), Some(key), _, _) => Source::Agent(client, key),
                (_, _, Some(index), Material::Public(problem)) => {
                    report(LocalEvent::File { index, problem });
                    continue;
                }
                (_, _, Some(index), material) => Source::File {
                    path: &paths[index],
                    material,
                },
                (_, _, None, _) => continue,
            };
            tried.insert(fingerprint);
            check_active(&self.stop, &self.disconnected)?;
            match sign::offer(self, peer, handle, offered, source, &mut left).await {
                Ok(reply) => {
                    if proves(&reply) {
                        exhausted = false;
                    } else {
                        report(LocalEvent::Rejected {
                            fingerprint: fingerprint.to_string(),
                        });
                    }
                    latest = reply;
                    action = next(&latest, methods, true);
                    if action != Next::Key {
                        break;
                    }
                }
                Err(failure) => {
                    exhausted |= matches!(failure, Failure::File(Problem::WrongPassphrase));
                    needs_input |= failed(failure, index, &report, &mut client)?;
                }
            }
        }
        check_active(&self.stop, &self.disconnected)?;
        // No more identities. Only the most recent reply can authorize a
        // different method, including when no key was available to offer.
        if action == Next::Key && methods.is_some() {
            action = next(&latest, methods, false);
        }
        finish(
            action,
            handle,
            peer,
            left,
            needs_input,
            exhausted,
            ids.login_notice,
        )
        .await
    }
}

async fn finish<H: Handler>(
    action: Next,
    handle: &mut Handle<H>,
    peer: &Peer<'_>,
    left: Duration,
    needs_input: bool,
    exhausted: bool,
    notice: String,
) -> Result<(), SshError> {
    let methods = peer.hooks.configured_auth(peer.hop);
    let text = methods.unwrap_or_default().text;
    let mut turn = Turn::new(left);
    turn.notice = notice;
    if exhausted {
        turn.retry = text.wrong_passphrase;
    }
    match action {
        Next::Done => Ok(()),
        Next::Password => give_password(handle, peer, None, &mut turn).await,
        Next::Interactive => {
            let untried = methods.is_some_and(|a| a.password);
            for attempt in 0..LOGIN_PROMPTS {
                if attempt != 0 {
                    turn = Turn::new(left);
                    turn.retry = text.denied;
                }
                let result = talk(handle, peer, None, untried, &mut turn).await;
                if result != Err(SshError::AuthFailed)
                    || !turn.again.contains(&MethodKind::KeyboardInteractive)
                    || !peer.hooks.retries()
                {
                    return result;
                }
            }
            Err(SshError::AuthFailed)
        }
        Next::Key if needs_input => Err(SshError::AuthInput),
        Next::Key | Next::Stop => Err(SshError::AuthFailed),
    }
}

fn failed(
    failure: Failure,
    index: Option<usize>,
    report: &Report,
    client: &mut Option<crate::agent::Client>,
) -> Result<bool, SshError> {
    match failure {
        Failure::Skipped => return Ok(false),
        Failure::Fatal(e) => return Err(e),
        Failure::File(problem) => {
            report(LocalEvent::File {
                index: index.ok_or(SshError::AuthFailed)?,
                problem,
            });
            return Ok(problem == Problem::PassphraseRequired);
        }
        Failure::Refused => report(LocalEvent::AgentRefused),
        Failure::BrokenAgent => {
            *client = None;
            report(LocalEvent::AgentUnavailable);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Candidate::{Agent, File};

    #[test]
    fn explicit_files_precede_other_agent_keys_and_duplicates_disappear() {
        let mut ids = Identities::standard(std::path::Path::new("keys"));
        assert_eq!(
            order(&ids, 2),
            [
                Agent(0),
                Agent(1),
                File(0),
                File(1),
                File(2),
                File(3),
                File(4)
            ]
        );
        assert_eq!(
            ids.defaults,
            [
                "id_rsa",
                "id_ecdsa",
                "id_ecdsa_sk",
                "id_ed25519",
                "id_ed25519_sk"
            ]
            .map(|s| PathBuf::from("keys").join(s))
        );
        ids.files = Some(vec!["a".into(), "a".into(), "b.pub".into()]);
        assert_eq!(order(&ids, 2), [File(0), File(2), Agent(0), Agent(1)]);
        ids.identities_only = true;
        assert_eq!(order(&ids, 2), [File(0), File(2)]);
        ids.files = Some(Vec::new());
        assert!(order(&ids, 2).is_empty());
        ids.files = None;
        assert_eq!(
            order(&ids, 2),
            [File(0), File(1), File(2), File(3), File(4)]
        );
    }

    #[test]
    fn no_more_public_keys_after_the_server_withdraws_the_method() {
        use MethodKind::{KeyboardInteractive, Password, PublicKey};
        let reply = |methods: &[MethodKind], partial_success| {
            let mut remaining_methods = MethodSet::empty();
            for m in methods {
                remaining_methods.push(*m);
            }
            next(
                &AuthResult::Failure {
                    remaining_methods,
                    partial_success,
                },
                None,
                true,
            )
        };
        assert_eq!(reply(&[], false), Next::Stop);
        assert_eq!(reply(&[Password], false), Next::Stop);
        assert_eq!(reply(&[PublicKey], false), Next::Key);
        assert_eq!(reply(&[PublicKey], true), Next::Key);
        assert_eq!(reply(&[Password], true), Next::Password);
        assert_eq!(
            reply(&[KeyboardInteractive, Password], true),
            Next::Interactive
        );
        assert_eq!(next(&AuthResult::Success, None, true), Next::Done);
    }

    #[test]
    #[cfg(unix)]
    fn an_approved_handle_still_needs_private_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TestDir::new();
        let key = dir.write(
            "key",
            include_str!("../../tests/fixtures/keys/corpus/ossh-ed25519-plain"),
        );
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(files::load(&key, None), Err(Problem::Permission)));
        let open = move |_: &std::path::Path| std::fs::File::open(&key);
        assert!(matches!(
            files::load(&dir.0.join("logical"), Some(&open)),
            Ok(None)
        ));
        std::fs::set_permissions(dir.0.join("key"), std::fs::Permissions::from_mode(0o666))
            .unwrap();
        assert!(matches!(
            files::load(&dir.0.join("logical"), Some(&open)),
            Err(Problem::Permission)
        ));
    }

    #[test]
    fn configured_auth_uses_the_latest_offer_and_skips_disabled_keys() {
        use MethodKind::{KeyboardInteractive, Password, PublicKey};
        let only_password = ConfiguredAuth {
            password: true,
            ..Default::default()
        };
        let all = ConfiguredAuth {
            text: Default::default(),
            public_key: true,
            keyboard_interactive: true,
            password: true,
        };
        let choose = |offered: &[MethodKind], methods, keys| {
            next(
                &AuthResult::Failure {
                    remaining_methods: MethodSet::from(offered),
                    partial_success: false,
                },
                Some(methods),
                keys,
            )
        };
        assert_eq!(
            choose(&[PublicKey, Password], only_password, true),
            Next::Password
        );
        assert_eq!(
            choose(&[PublicKey, KeyboardInteractive], only_password, true),
            Next::Stop
        );
        assert_eq!(choose(&[Password], all, true), Next::Password);
        assert_eq!(choose(&[PublicKey, Password], all, true), Next::Key);
        assert_eq!(choose(&[PublicKey], all, false), Next::Stop);
        assert_eq!(
            choose(&[Password, KeyboardInteractive], all, false),
            Next::Interactive
        );
    }

    #[test]
    fn encrypted_header_matches_the_decrypted_public_key() {
        let raw = include_str!("../../tests/fixtures/keys/corpus/ossh-ed25519-enc");
        let public = crate::keys::openssh::public_key(raw).unwrap();
        let key = files::decode(raw.as_bytes(), Some("pw-test")).unwrap();
        assert_eq!(key.public_key().key_data(), public.key_data());
        assert!(matches!(
            files::decode(raw.as_bytes(), None),
            Err(Problem::PassphraseRequired)
        ));
        assert!(matches!(
            files::decode(raw.as_bytes(), Some("wrong")),
            Err(Problem::WrongPassphrase)
        ));
    }
}
