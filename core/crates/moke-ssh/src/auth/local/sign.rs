// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    files::{self, Material},
    *,
};
use crate::agent::Client;
use russh::{
    Signer,
    keys::{agent::AgentIdentity, signature::Signer as _},
};
use ssh_key::{HashAlg, Signature, encoding::Encode, private::KeypairData};
use tokio::sync::oneshot;

pub(super) enum Source<'a> {
    File {
        path: &'a std::path::Path,
        material: Material,
    },
    Agent(&'a mut Client, &'a AgentIdentity),
}

pub(super) enum Failure {
    Skipped,
    File(Problem),
    Refused,
    BrokenAgent,
    Fatal(SshError),
}

impl From<russh::SendError> for Failure {
    fn from(_: russh::SendError) -> Self {
        Self::Fatal(SshError::Io {
            kind: IoKind::Reset,
        })
    }
}

pub(super) async fn unlock(
    auth: &Authentication,
    peer: &Peer<'_>,
    path: &std::path::Path,
    bytes: Zeroizing<Vec<u8>>,
) -> Result<Box<PrivateKey>, Failure> {
    if !peer.hooks.asks() {
        return Err(Failure::File(Problem::PassphraseRequired));
    }
    let text = peer
        .hooks
        .configured_auth(peer.hop)
        .unwrap_or_default()
        .text;
    let name = path.to_string_lossy().replace(
        |c: char| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'),
        "�",
    );
    let bytes = Arc::new(bytes);
    for attempt in 0..LOGIN_PROMPTS {
        let question = Question {
            lead: if attempt == 0 {
                String::new()
            } else {
                text.wrong_passphrase.into()
            },
            prompt: format!("{} '{}': ", text.passphrase, name),
            echo: false,
        };
        let answer = match ask(peer, question).await {
            Ok(answer) => answer,
            Err(SshError::AuthInput) => return Err(Failure::File(Problem::PassphraseRequired)),
            Err(e) => return Err(Failure::Fatal(e)),
        };
        if answer.is_empty() {
            return Err(Failure::Skipped);
        }
        peer.hooks
            .before_local_auth(peer.hop)
            .await
            .map_err(Failure::Fatal)?;
        let bytes = bytes.clone();
        match auth
            .derive(true, move || {
                Ok(files::decode(&bytes, Some(&answer)).map(Box::new))
            })
            .await
            .map_err(Failure::Fatal)?
        {
            Ok(key) => return Ok(key),
            Err(Problem::WrongPassphrase) => continue,
            Err(problem) => return Err(Failure::File(problem)),
        }
    }
    Err(Failure::File(Problem::WrongPassphrase))
}

struct LocalSigner<'a> {
    auth: &'a Authentication,
    peer: &'a Peer<'a>,
    request: Option<(Source<'a>, oneshot::Sender<()>, oneshot::Sender<()>)>,
}

impl Signer for LocalSigner<'_> {
    type Error = Failure;

    async fn auth_sign(
        &mut self,
        offered: &AgentIdentity,
        hash: Option<HashAlg>,
        data: Vec<u8>,
    ) -> Result<Vec<u8>, Failure> {
        let Some((source, begin, end)) = self.request.take() else {
            return Err(Failure::Fatal(SshError::AuthFailed));
        };
        let _ = begin.send(());
        let probe = self
            .peer
            .probe
            .as_deref()
            .ok_or(Failure::Fatal(SshError::Callback))?;
        let result = tokio::select! {
            biased;
            error = std::future::poll_fn(probe) => Err(Failure::Fatal(error)),
            result = async {
                let signed = self.sign(source, offered, hash, data).await?;
                if self.peer.hooks.configured_auth(self.peer.hop).is_some() {
                    self.peer.hooks.before_local_auth(self.peer.hop).await.map_err(Failure::Fatal)?;
                }
                Ok(signed)
            } => result,
        };
        let _ = end.send(());
        result
    }
}

impl LocalSigner<'_> {
    async fn sign(
        &mut self,
        source: Source<'_>,
        offered: &AgentIdentity,
        hash: Option<HashAlg>,
        mut data: Vec<u8>,
    ) -> Result<Vec<u8>, Failure> {
        check_active(&self.auth.stop, &self.auth.disconnected).map_err(Failure::Fatal)?;
        let key = match source {
            Source::Agent(client, identity) => {
                // The agent may know only the raw key for a certificate supplied by file.
                return match tokio::time::timeout(
                    ANSWERED_TIMEOUT,
                    client.sign_request(identity, hash, data),
                )
                .await
                {
                    Ok(Ok(signed)) => Ok(signed),
                    Ok(Err(russh::keys::Error::AgentFailure)) => Err(Failure::Refused),
                    _ => Err(Failure::BrokenAgent),
                };
            }
            Source::File {
                material: Material::Public(problem),
                ..
            } => return Err(Failure::File(problem)),
            Source::File {
                material: Material::Ready(key),
                ..
            } => key,
            Source::File {
                material: Material::Encrypted(bytes),
                path,
            } => unlock(self.auth, self.peer, path, bytes).await?,
        };
        if key.algorithm().as_str().starts_with("sk-") {
            return Err(Failure::File(Problem::Unsupported));
        }
        if key.public_key().key_data() != offered.public_key().key_data() {
            return Err(Failure::File(Problem::KeyMismatch));
        }
        self.auth
            .derive(false, move || {
                let signature: Signature = match key.key_data() {
                    KeypairData::Rsa(rsa) => (rsa, hash).try_sign(&data),
                    other => other.try_sign(&data),
                }
                .map_err(|_| SshError::AuthFailed)?;
                let encoded: Vec<u8> = signature.try_into().map_err(|_| SshError::AuthFailed)?;
                encoded
                    .encode(&mut data)
                    .map_err(|_| SshError::AuthFailed)?;
                Ok(data)
            })
            .await
            .map_err(Failure::Fatal)
    }
}

/// The peer's time budget stops while the signer owns the request. Only a
/// PK_OK can start the signer. A refusal before that never reaches the user.
pub(super) async fn offer<H: Handler>(
    auth: &Authentication,
    peer: &Peer<'_>,
    handle: &mut Handle<H>,
    identity: AgentIdentity,
    source: Source<'_>,
    left: &mut Duration,
) -> Result<AuthResult, Failure> {
    let hash = if identity.public_key().algorithm().is_rsa() {
        within(left, handle.best_supported_rsa_hash())
            .await
            .map_err(Failure::Fatal)?
            .flatten()
    } else {
        None
    };
    let (begin, started) = oneshot::channel();
    let (end, finished) = oneshot::channel();
    let mut signer = LocalSigner {
        auth,
        peer,
        request: Some((source, begin, end)),
    };
    let reply = async {
        match identity {
            AgentIdentity::PublicKey { key, .. } => {
                handle
                    .authenticate_publickey_with(peer.user, key, hash, &mut signer)
                    .await
            }
            AgentIdentity::Certificate { certificate, .. } => {
                handle
                    .authenticate_certificate_with(peer.user, certificate, hash, &mut signer)
                    .await
            }
        }
    };
    tokio::pin!(reply);
    let start = Instant::now();
    let timed_out = || {
        Failure::Fatal(SshError::Io {
            kind: IoKind::Timeout,
        })
    };
    tokio::select! {
        biased;
        _ = started => (),
        result = &mut reply => {
            *left=left.saturating_sub(start.elapsed());
            return result;
        }
        _ = tokio::time::sleep(*left) => return Err(timed_out()),
    }
    *left = left.saturating_sub(start.elapsed());
    tokio::select! {
        result = &mut reply => return result,
        _ = finished => (),
        _ = tokio::time::sleep(ANSWER_TIMEOUT * LOGIN_PROMPTS + ANSWERED_TIMEOUT) => return Err(timed_out()),
    }
    let start = Instant::now();
    let result = timeout(*left, reply).await.map_err(|_| timed_out())?;
    *left = left.saturating_sub(start.elapsed());
    result
}
