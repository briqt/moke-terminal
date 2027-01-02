// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Authentication starts only after the server's key has been accepted.

mod local;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::hooks::{AsyncHooks, Question, Report};
use crate::runtime::SshExecutor;
use aws_lc_rs::{constant_time, hmac, rand};
use russh::client::{
    AuthResult, Handle, Handler, KeyboardInteractiveAuthResponse as Challenge, Prompt,
};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg};
use russh::{MethodKind, MethodSet};
#[cfg(not(test))]
use tokio::time::{Instant, timeout};
use zeroize::Zeroizing;

use crate::{Credential, Hop, IoKind, SshError, TailscaleAuthKind, session::Stop};
#[cfg(test)]
use replies::clock::{Instant, timeout};

const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);
/// How long the user may take over one question.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(300);
/// How long a server may take over an answer where the user can be asked. It
/// may wait for an approval on another device.
const ANSWERED_TIMEOUT: Duration = Duration::from_secs(120);
/// How many rounds of one conversation the saved password answers. A server
/// may ask for it twice; one that still asks after that does not take it, and
/// may lock the account or the address for trying on.
const PASSWORD_ROUNDS: usize = 2;
/// How many rounds of one conversation may ask something. Rounds that only
/// tell something do not count: a server may send them while it waits for an
/// approval, and the time for signing in limits them.
const QUESTION_ROUNDS: usize = 32;

/// Who signs in to a server, and who is asked what it wants to know.
pub(crate) struct Peer<'a> {
    pub(crate) probe: Option<Box<crate::session::signing::Probe>>,
    pub(crate) user: &'a str,
    pub(crate) hop: Hop,
    pub(crate) hooks: &'a dyn AsyncHooks,
    /// How the server names its software.
    pub(crate) server: &'a [u8],
    /// Set before the first secret goes out to any server of the connection.
    pub(crate) disclosed: &'a AtomicBool,
}

// OpenSSH's default NumberOfPasswordPrompts, per identity and method.
const LOGIN_PROMPTS: u32 = 3;

/// What a sign-in with a password or a conversation has left.
struct Turn {
    /// The time for the server's replies.
    left: Duration,
    /// A local explanation to show before the next prompt.
    retry: &'static str,
    /// The methods for another password, once the server refused one and
    /// nothing else can have been wrong.
    again: MethodSet,
    prompt: Option<crate::hooks::PasswordPrompt>,
    // A method change must not reset the budget for rejected answers.
    retries_left: u32,
    notice: String,
}

impl Turn {
    fn new(left: Duration) -> Self {
        Self {
            left,
            retry: "",
            again: MethodSet::empty(),
            prompt: None,
            retries_left: LOGIN_PROMPTS - 1,
            notice: String::new(),
        }
    }

    fn lead(&mut self, text: String) -> String {
        let notice = std::mem::take(&mut self.notice);
        if notice.is_empty() {
            text
        } else if text.trim().is_empty() {
            notice
        } else {
            format!("{notice}\n{text}")
        }
    }

    fn retry_prompt(&mut self) -> bool {
        if self.prompt.is_none() || self.retries_left == 0 {
            return false;
        }
        self.retries_left -= 1;
        true
    }

    fn done(&mut self, reply: AuthResult) -> Result<(), SshError> {
        match reply {
            AuthResult::Success => Ok(()),
            AuthResult::Failure {
                remaining_methods,
                partial_success,
            } => {
                self.again = if partial_success {
                    MethodSet::empty()
                } else {
                    remaining_methods
                };
                Err(SshError::AuthFailed)
            }
        }
    }
}

/// Lives only on the connection attempt, never on the authenticated session.
pub(crate) struct Authentication {
    pub(crate) executor: SshExecutor,
    stop: Stop,
    disconnected: Stop,
    jump_key: Option<JumpKey>,
    /// Shared by both hops: one may tell the other what it was sent.
    pub(crate) disclosed: Arc<AtomicBool>,
}

struct JumpKey {
    key: Arc<PrivateKey>,
    secret: hmac::Key,
    tag: hmac::Tag,
}

// Compare both inputs without retaining the PEM or the passphrase between hops.
// A fresh secret makes the tag usable only within this one attempt.
fn key_tag(secret: &hmac::Key, pem: &str, passphrase: &str) -> hmac::Tag {
    let mut mac = hmac::Context::with_key(secret);
    mac.update(&(pem.len() as u64).to_be_bytes());
    mac.update(pem.as_bytes());
    mac.update(passphrase.as_bytes());
    mac.sign()
}

fn check_active(stop: &Stop, disconnected: &Stop) -> Result<(), SshError> {
    if stop.stopped() {
        Err(SshError::Cancelled)
    } else if disconnected.stopped() {
        Err(SshError::Io {
            kind: IoKind::Reset,
        })
    } else {
        Ok(())
    }
}

impl Authentication {
    pub(crate) fn new(executor: SshExecutor, stop: Stop, disconnected: Stop) -> Self {
        Self {
            executor,
            stop,
            disconnected,
            jump_key: None,
            disclosed: Default::default(),
        }
    }

    async fn derive<T: Send + 'static>(
        &self,
        encrypted: bool,
        work: impl FnOnce() -> Result<T, SshError> + Send + 'static,
    ) -> Result<T, SshError> {
        let stop = self.stop.clone();
        let disconnected = self.disconnected.clone();
        let derive = async move {
            let permit = if encrypted {
                Some(
                    self.executor
                        .derivation()
                        .acquire_owned()
                        .await
                        .map_err(|_| SshError::Cancelled)?,
                )
            } else {
                None
            };
            self.executor
                .blocking(move || {
                    let _permit = permit;
                    // Cancellation can race both the permit and the blocking pool's queue.
                    check_active(&stop, &disconnected)?;
                    work()
                })
                .await
                .map_err(|_| SshError::AuthFailed)?
        };
        tokio::select! {
            biased;
            _ = self.stop.cancelled() => Err(SshError::Cancelled),
            _ = self.disconnected.cancelled() => Err(SshError::Io { kind: IoKind::Reset }),
            result = derive => result,
        }
    }

    async fn load(
        &mut self,
        hop: Hop,
        pem: String,
        passphrase: Option<String>,
    ) -> Result<Arc<PrivateKey>, SshError> {
        let pem = Zeroizing::new(pem);
        let passphrase = Zeroizing::new(passphrase.unwrap_or_default());
        check_active(&self.stop, &self.disconnected)?;
        if let Some(jump) = self.jump_key.take() {
            let current = key_tag(&jump.secret, &pem, &passphrase);
            if constant_time::verify_slices_are_equal(current.as_ref(), jump.tag.as_ref()).is_ok() {
                return Ok(jump.key);
            }
        }
        let tag = if hop == Hop::Jump {
            let secret = hmac::Key::generate(hmac::HMAC_SHA256, &rand::SystemRandom::new())
                .map_err(|_| SshError::AuthFailed)?;
            let tag = key_tag(&secret, &pem, &passphrase);
            Some((secret, tag))
        } else {
            None
        };
        let key = self
            .derive(crate::keys::is_encrypted(&pem), move || {
                crate::keys::load_private_key(&pem, Some(&passphrase))
                    .map(Arc::new)
                    .map_err(|_| SshError::AuthFailed)
            })
            .await?;
        if let Some((secret, tag)) = tag {
            self.jump_key = Some(JumpKey {
                key: key.clone(),
                secret,
                tag,
            });
        }
        Ok(key)
    }

    /// The host's next password for a hop that refused the last one. The
    /// server only waits so long for it.
    async fn another_password(&self, peer: &Peer<'_>) -> Result<Zeroizing<String>, SshError> {
        let stop = self.stop.clone();
        let asked = peer
            .hooks
            .credentials(peer.hop, Box::new(move || stop.stopped()));
        let answer = tokio::select! {
            biased;
            _ = self.disconnected.cancelled() => Err(SshError::Io { kind: IoKind::Reset }),
            answer = asked => answer,
        };
        match answer {
            Ok(Credential::Password(password)) => Ok(Zeroizing::new(password)),
            Ok(_) => Err(SshError::Callback),
            // There is nobody to ask, so the refusal stands.
            Err(SshError::AuthInput) => Err(SshError::AuthFailed),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn authenticate<H: Handler>(
        &mut self,
        handle: &mut Handle<H>,
        peer: &Peer<'_>,
        credential: Credential,
        auth_timeout: Duration,
    ) -> Result<(), SshError> {
        if !matches!(credential, Credential::Key { .. }) {
            self.jump_key = None;
        }
        let user = peer.user;
        let mut left = auth_timeout;
        match credential {
            Credential::Password(password) => {
                let mut password = Zeroizing::new(password);
                let mut conversation = false;
                // Where the user can be asked, OpenSSH says first what it
                // takes, as for its own client. If it asks for a code besides,
                // it may not let anybody in whose password it refused before
                // that. Another server may list nothing here, which ends the
                // connection.
                if peer.hooks.asks() && peer.server.starts_with(b"SSH-2.0-OpenSSH") {
                    let none = handle.authenticate_none(user);
                    let listed = match within(&mut left, none).await? {
                        AuthResult::Success => return Ok(()),
                        AuthResult::Failure {
                            remaining_methods, ..
                        } => remaining_methods,
                    };
                    conversation = listed.contains(&MethodKind::KeyboardInteractive);
                }
                loop {
                    let mut turn = Turn::new(left);
                    let result = offer(handle, peer, &password, conversation, &mut turn).await;
                    let again = turn.again.contains(&MethodKind::Password)
                        || turn.again.contains(&MethodKind::KeyboardInteractive);
                    if result != Err(SshError::AuthFailed) || !again || !peer.hooks.retries() {
                        return result;
                    }
                    password = self.another_password(peer).await?;
                    left = auth_timeout;
                    // Through PAM, OpenSSH drops a login by conversation that
                    // follows a refusal by the password method. That method
                    // goes first from now on, where the server takes it.
                    conversation = !turn.again.contains(&MethodKind::Password);
                }
            }
            Credential::PromptPassword(prompt) => {
                // An unattended connection can still succeed without a
                // password. Ask the server before looking for a terminal.
                // OpenSSH can require a conversation before any password.
                let methods = match within(&mut left, handle.authenticate_none(user)).await? {
                    AuthResult::Success => return Ok(()),
                    AuthResult::Failure {
                        remaining_methods, ..
                    } => remaining_methods,
                };
                if !peer.hooks.asks() {
                    return Err(SshError::AuthInput);
                }
                let mut turn = Turn::new(left);
                turn.prompt = Some(prompt);
                let login = async {
                    let password = methods.contains(&MethodKind::Password);
                    if methods.contains(&MethodKind::KeyboardInteractive)
                        && (!password || peer.server.starts_with(b"SSH-2.0-OpenSSH"))
                    {
                        talk(handle, peer, None, true, &mut turn).await
                    } else if password {
                        give_password(handle, peer, None, &mut turn).await
                    } else {
                        Err(SshError::AuthFailed)
                    }
                };
                tokio::select! {
                    biased;
                    _ = self.disconnected.cancelled() => Err(SshError::Io { kind: IoKind::Reset }),
                    result = login => result,
                }
            }
            Credential::Key { pem, passphrase } => {
                // Bounded local key derivation must not consume the peer's response time.
                let key = self.load(peer.hop, pem, passphrase).await?;
                check_active(&self.stop, &self.disconnected)?;
                let reply = async {
                    let hash = if key.algorithm().is_rsa() {
                        handle.best_supported_rsa_hash().await?.flatten()
                    } else {
                        None
                    };
                    let key = PrivateKeyWithHashAlg::new(key, hash);
                    handle.authenticate_publickey(user, key).await
                };
                let reply = within(&mut left, reply).await?;
                let mut turn = Turn::new(left);
                match reply {
                    // The key was accepted, and the server wants more.
                    AuthResult::Failure {
                        remaining_methods: more,
                        partial_success: true,
                    } if more.contains(&MethodKind::KeyboardInteractive) => {
                        talk(handle, peer, None, false, &mut turn).await
                    }
                    AuthResult::Failure {
                        remaining_methods: more,
                        partial_success: true,
                    } if more.contains(&MethodKind::Password) => {
                        give_password(handle, peer, None, &mut turn).await
                    }
                    reply => turn.done(reply),
                }
            }
            Credential::None => {
                // The approval banner and disconnect text can contain a private link.
                let kind = match timeout(APPROVAL_TIMEOUT, handle.authenticate_none(user)).await {
                    Ok(Ok(AuthResult::Success)) => return Ok(()),
                    Ok(_) => TailscaleAuthKind::Rejected,
                    Err(_) => TailscaleAuthKind::TimedOut,
                };
                Err(SshError::TailscaleAuth {
                    kind,
                    detail: String::new(),
                })
            }
        }
    }
}

/// Signs in with `password` by the methods there are for it.
async fn offer<H: Handler>(
    handle: &mut Handle<H>,
    peer: &Peer<'_>,
    password: &Zeroizing<String>,
    conversation: bool,
    turn: &mut Turn,
) -> Result<(), SshError> {
    if conversation {
        return talk(handle, peer, Some(password), true, turn).await;
    }
    let reply = send_password(handle, peer, password, &mut turn.left).await?;
    if proves(&reply) {
        peer.hooks.report(peer.hop, Report::PasswordAccepted);
    }
    match reply {
        AuthResult::Failure {
            remaining_methods, ..
        } if remaining_methods.contains(&MethodKind::KeyboardInteractive) => {
            talk(handle, peer, Some(password), false, turn).await
        }
        reply => turn.done(reply),
    }
}

async fn send_password<H: Handler>(
    handle: &mut Handle<H>,
    peer: &Peer<'_>,
    password: &Zeroizing<String>,
    left: &mut Duration,
) -> Result<AuthResult, SshError> {
    peer.disclosed.store(true, Ordering::Release);
    let reply = handle.authenticate_password(peer.user, password.as_str());
    within(left, reply).await
}

/// Whether the server took what it was sent, though it may want more.
fn proves(reply: &AuthResult) -> bool {
    match reply {
        AuthResult::Success => true,
        AuthResult::Failure {
            partial_success, ..
        } => *partial_success,
    }
}

/// How a conversation ended.
enum Talk {
    Accepted,
    Refused {
        methods: MethodSet,
        /// The answers were right, and the server wants more.
        partial: bool,
        /// The user answered something in it.
        asked: bool,
    },
}

/// Waits for the server's reply. The time for that adds up in `left`, and
/// does not include what the user takes to answer.
async fn within<T, E: Into<SshError>>(
    left: &mut Duration,
    reply: impl Future<Output = Result<T, E>>,
) -> Result<T, SshError> {
    let asked = Instant::now();
    let reply = timeout(*left, reply).await;
    *left = left.saturating_sub(asked.elapsed());
    reply?.map_err(Into::into)
}

async fn ask(peer: &Peer<'_>, question: Question) -> Result<Zeroizing<String>, SshError> {
    timeout(ANSWER_TIMEOUT, peer.hooks.ask_user(peer.hop, question)).await?
}

/// Signs in with the password method: with `saved`, or else with what the user
/// enters for it, as often as the host retries.
async fn give_password<H: Handler>(
    handle: &mut Handle<H>,
    peer: &Peer<'_>,
    saved: Option<&Zeroizing<String>>,
    turn: &mut Turn,
) -> Result<(), SshError> {
    if peer
        .hooks
        .configured_auth(peer.hop)
        .is_some_and(|auth| !auth.password)
    {
        return Err(SshError::AuthFailed);
    }
    let config = peer.hooks.configured_auth(peer.hop);
    let text = config.unwrap_or_default().text;
    let mut lead = turn.retry;
    let mut attempts = 0;
    loop {
        let typed;
        let password = if let Some(password) = saved {
            password
        } else {
            typed = if let Some(prompt) = &turn.prompt {
                timeout(ANSWER_TIMEOUT, prompt(attempts != 0)).await??
            } else {
                let question = Question {
                    lead: turn.lead(lead.into()),
                    prompt: text.password.into(),
                    echo: false,
                };
                ask(peer, question).await?
            };
            attempts += 1;
            turn.left = ANSWERED_TIMEOUT;
            &typed
        };
        if peer.hooks.configured_auth(peer.hop).is_some() {
            peer.hooks.before_local_auth(peer.hop).await?;
        }
        let reply = send_password(handle, peer, password, &mut turn.left).await?;
        if saved.is_some() && proves(&reply) {
            peer.hooks.report(peer.hop, Report::PasswordAccepted);
        }
        let result = turn.done(reply);
        if result != Err(SshError::AuthFailed)
            || saved.is_some()
            || !turn.again.contains(&MethodKind::Password)
        {
            return result;
        }
        let retry = if turn.prompt.is_some() {
            turn.retry_prompt()
        } else {
            peer.hooks.retries() && (config.is_none() || attempts < LOGIN_PROMPTS)
        };
        if !retry {
            return result;
        }
        lead = text.denied;
    }
}

/// Signs in with a conversation. The password method follows where the server
/// wants it as well, or if it is `untried` and the user was asked nothing.
async fn talk<H: Handler>(
    handle: &mut Handle<H>,
    peer: &Peer<'_>,
    password: Option<&Zeroizing<String>>,
    untried: bool,
    turn: &mut Turn,
) -> Result<(), SshError> {
    let mut answered = false;
    let signed_in = async {
        loop {
            match converse(handle, peer, password, &mut answered, turn).await? {
                Talk::Accepted => return Ok(()),
                Talk::Refused {
                    methods,
                    partial: false,
                    asked: true,
                } if methods.contains(&MethodKind::KeyboardInteractive) && turn.retry_prompt() => {
                    // Let the server supply the next prompt and instructions.
                    continue;
                }
                Talk::Refused {
                    methods,
                    partial,
                    asked,
                } if methods.contains(&MethodKind::Password) && (partial || untried && !asked) => {
                    if partial {
                        turn.retry = "";
                    }
                    return give_password(handle, peer, password, turn).await;
                }
                Talk::Refused {
                    methods,
                    partial,
                    asked,
                } => {
                    // An answer of the user may have been wrong instead of the
                    // password. Without one there is nothing to enter again.
                    if !partial && asked == password.is_none() {
                        turn.again = methods;
                    }
                    return Err(SshError::AuthFailed);
                }
            }
        }
    };
    match signed_in.await {
        // The server may wait for an approval elsewhere. Nobody expects that
        // here, and signing in again would ask for another one.
        Err(SshError::Io {
            kind: IoKind::Timeout,
        }) if answered && !peer.hooks.asks() => Err(SshError::AuthInput),
        result => result,
    }
}

/// Lets go of the answers without another copy of them.
fn hand_over(mut answers: Vec<Zeroizing<String>>) -> Vec<String> {
    let taken = answers
        .iter_mut()
        .map(|answer| std::mem::take(&mut **answer));
    taken.collect()
}

/// Answers a server's questions one by one: those for `password` with it, and
/// whatever else it wants to know by asking the user. Tells whether it got
/// any answer.
async fn converse<H: Handler>(
    handle: &mut Handle<H>,
    peer: &Peer<'_>,
    password: Option<&Zeroizing<String>>,
    answered: &mut bool,
    turn: &mut Turn,
) -> Result<Talk, SshError> {
    let start = handle.authenticate_keyboard_interactive_start(peer.user, None);
    let mut request = within(&mut turn.left, start).await?;
    let (mut password_rounds, mut question_rounds, mut asked) = (0, 0, false);
    // With another answer in the conversation, that may be what counted.
    let proven = |password_rounds: usize, asked: bool| {
        if password_rounds > 0 && !asked {
            peer.hooks.report(peer.hop, Report::PasswordAccepted);
        }
    };
    loop {
        let (name, instructions, prompts) = match request {
            Challenge::Success => {
                proven(password_rounds, asked);
                return Ok(Talk::Accepted);
            }
            Challenge::Failure {
                remaining_methods: methods,
                partial_success: partial,
            } => {
                if partial {
                    proven(password_rounds, asked);
                }
                return Ok(Talk::Refused {
                    methods,
                    partial,
                    asked,
                });
            }
            Challenge::InfoRequest {
                name,
                instructions,
                prompts,
            } => (name, instructions, prompts),
        };
        let mut lead = format!("{name}\n{instructions}");
        let password = password.filter(|_| !another_secret(&lead));
        let saved = |p: &Prompt| password.filter(|_| password_prompt(&p.prompt, p.echo, peer.user));
        password_rounds += usize::from(prompts.iter().any(|p| saved(p).is_some()));
        question_rounds += usize::from(!prompts.is_empty());
        if password_rounds > PASSWORD_ROUNDS || question_rounds > QUESTION_ROUNDS {
            return Err(SshError::AuthFailed);
        }
        if !asked && !turn.retry.is_empty() && lead.trim().is_empty() {
            lead = turn.retry.to_owned();
        }
        let mut answers = Vec::with_capacity(prompts.len());
        for prompt in prompts {
            if let Some(password) = saved(&prompt) {
                answers.push(password.clone());
                continue;
            }
            let question = Question {
                lead: turn.lead(std::mem::take(&mut lead)),
                prompt: prompt.prompt,
                echo: prompt.echo,
            };
            answers.push(ask(peer, question).await?);
            asked = true;
        }
        *answered |= !answers.is_empty();
        if !answers.is_empty() && peer.hooks.asks() {
            turn.left = ANSWERED_TIMEOUT;
        }
        if !answers.is_empty() && peer.hooks.configured_auth(peer.hop).is_some() {
            peer.hooks.before_local_auth(peer.hop).await?;
        }
        if !answers.is_empty() {
            peer.disclosed.store(true, Ordering::Release);
        }
        let respond = handle.authenticate_keyboard_interactive_respond(hand_over(answers));
        request = within(&mut turn.left, respond).await?;
    }
}

/// Whether the server speaks of a secret that is not the password of the login.
/// It may well ask for that with no more than `Password:`.
fn another_secret(said: &str) -> bool {
    /// Whole words. A welcome has some of them too, such as a code of conduct.
    const PHRASES: [&str; 29] = [
        "otp",
        "totp",
        "one time password",
        "one time passcode",
        "one time code",
        "one time pin",
        "onetime password",
        "passcode",
        "pin",
        "token",
        "tokencode",
        "access code",
        "authentication code",
        "authenticator code",
        "digit code",
        "factor code",
        "mfa code",
        "security code",
        "sms code",
        "verification code",
        "enter code",
        "enter a code",
        "enter the code",
        "enter your code",
        "code from your",
        "code sent",
        "code was sent",
        "sent a code",
        "new password",
    ];
    const CHINESE: [&str; 9] = [
        "一次性",
        "令牌",
        "动态口令",
        "动态密码",
        "动态码",
        "動態密碼",
        "校验码",
        "验证码",
        "驗證碼",
    ];
    let lower = said.to_lowercase();
    let words = lower.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<_> = words.filter(|w| !w.is_empty()).collect();
    let words = format!(" {} ", words.join(" "));
    PHRASES.iter().any(|p| words.contains(&format!(" {p} ")))
        || CHINESE.iter().any(|p| said.contains(p))
}

/// Whether a hidden prompt plainly asks `user` for the password of the login.
/// One that says anything else may want another secret, such as a code or a new
/// password, so that is for the user to answer.
fn password_prompt(prompt: &str, echo: bool, user: &str) -> bool {
    if another_secret(prompt) {
        return false;
    }
    let line = prompt
        .strip_suffix([' ', '\t', '\n', '\r', '\x0b', '\x0c'])
        .unwrap_or(prompt)
        .rsplit(['\n', '\r'])
        .next()
        .unwrap_or_default();
    let Some(question) = line.strip_suffix(':').filter(|_| !echo) else {
        return false;
    };
    // `CORP\u`, `u` and `u@host` are the same user, and `OTHER\u` is another.
    let account = |name: &str| {
        let name = name.to_lowercase();
        let (domain, name) = match name.rsplit_once('\\') {
            Some((domain, name)) => (Some(domain.to_owned()), name.to_owned()),
            None => (None, name),
        };
        let name = name.split('@').next().unwrap_or_default().to_owned();
        (domain, name)
    };
    let is_user = |name: &str| {
        let (asked, own) = (account(name), account(user));
        asked.1 == own.1 && (asked.0.is_none() || own.0.is_none() || asked.0 == own.0)
    };
    let question = match question.rsplit_once(" for ") {
        Some((question, name)) => {
            let name = name.strip_prefix("user ").unwrap_or(name);
            if !is_user(name.trim_matches(['\'', '"', '`'])) {
                return false;
            }
            question
        }
        None => question,
    };
    let mut words = question.split_whitespace().rev();
    matches!(words.next(), Some("Password" | "password"))
        && words.all(|word| {
            let name = match word.strip_prefix('(') {
                Some(word) => word.strip_suffix(')'),
                None => word.strip_suffix("'s"),
            };
            ["please", "enter", "the", "your", "login", "ldap"].contains(&&*word.to_lowercase())
                || name.is_some_and(is_user)
        })
}

#[cfg(test)]
mod replies;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::block_on;
    use russh::{client, keys::PublicKeyOrCertificate, server};
    use ssh_key::private::Ed25519Keypair;

    struct Peer;
    impl client::Handler for Peer {
        type Error = russh::Error;
        async fn check_server_key(
            &mut self,
            _: &PublicKeyOrCertificate,
        ) -> Result<bool, Self::Error> {
            Ok(true)
        }
    }
    impl server::Handler for Peer {
        type Error = russh::Error;
        async fn auth_publickey(
            &mut self,
            _: &str,
            _: server::VerifiedPublicKey<'_>,
        ) -> Result<server::Auth, Self::Error> {
            tokio::time::sleep(Duration::from_millis(100)).await;
            Ok(server::Auth::Accept)
        }
    }

    #[test]
    fn key_decryption_precedes_the_network_deadline() {
        block_on(async {
            let executor = SshExecutor::new(tokio::runtime::Handle::current());
            let (a, b) = tokio::io::duplex(64 * 1024);
            let config = server::Config {
                keys: vec![Ed25519Keypair::from_seed(&[1; 32]).into()],
                ..Default::default()
            };
            let (client, server) = tokio::join!(
                client::connect_stream(Arc::new(client::Config::default()), a, Peer),
                server::run_stream(Arc::new(config), b, Peer),
            );
            let mut client = client.unwrap();
            let server = server.unwrap();
            let credential = |pass: &str| Credential::Key {
                pem: include_str!("../tests/fixtures/keys/corpus/ossh-ed25519-enc").into(),
                passphrase: Some(pass.into()),
            };
            let mut auth = Authentication::new(executor.clone(), Stop::new(), Stop::new());
            let peer = super::Peer {
                probe: None,
                user: "user",
                hop: Hop::Target,
                hooks: &replies::user(None),
                server: b"",
                disclosed: &AtomicBool::new(false),
            };
            // A wrong passphrase is a local failure even if the network budget is zero.
            assert_eq!(
                auth.authenticate(&mut client, &peer, credential("wrong"), Duration::ZERO)
                    .await,
                Err(SshError::AuthFailed)
            );
            // A valid key still has to meet the peer's response deadline.
            assert_eq!(
                auth.authenticate(
                    &mut client,
                    &peer,
                    credential("pw-test"),
                    Duration::from_millis(10)
                )
                .await,
                Err(SshError::Io {
                    kind: IoKind::Timeout
                })
            );
            drop(client);
            let _ = timeout(Duration::from_secs(3), server).await.unwrap();
        });
    }

    #[test]
    fn cancellation_does_not_release_a_busy_worker_or_run_a_queued_derivation() {
        block_on(async {
            let executor = SshExecutor::new(tokio::runtime::Handle::current());
            let running = Authentication::new(executor.clone(), Stop::new(), Stop::new());
            let cancel = running.stop.clone();
            let (started, entered) = tokio::sync::oneshot::channel();
            let (release, gate) = std::sync::mpsc::channel();
            let worker = tokio::spawn(async move {
                running
                    .derive(true, move || {
                        started.send(()).unwrap();
                        gate.recv_timeout(Duration::from_secs(10)).unwrap();
                        Ok(())
                    })
                    .await
            });
            entered.await.unwrap();
            cancel.cancel();
            assert_eq!(
                timeout(Duration::from_secs(2), worker)
                    .await
                    .unwrap()
                    .unwrap(),
                Err(SshError::Cancelled)
            );
            assert_eq!(executor.derivation().available_permits(), 0);

            let queued = Authentication::new(executor.clone(), Stop::new(), Stop::new());
            let ran = Arc::new(AtomicBool::new(false));
            let observed = ran.clone();
            let pending = queued.derive(true, move || {
                observed.store(true, Ordering::Release);
                Ok(())
            });
            tokio::pin!(pending);
            assert!(
                timeout(Duration::from_millis(10), &mut pending)
                    .await
                    .is_err()
            );
            queued.stop.cancel();
            assert_eq!(pending.await, Err(SshError::Cancelled));
            assert_eq!(executor.derivation().available_permits(), 0);
            release.send(()).unwrap();

            let next = Authentication::new(executor.clone(), Stop::new(), Stop::new());
            next.derive(true, || Ok(())).await.unwrap();
            assert!(!ran.load(Ordering::Acquire));
            next.disconnected.cancel();
            assert_eq!(
                next.derive(true, || Ok(())).await,
                Err(SshError::Io {
                    kind: IoKind::Reset
                })
            );
        });
    }

    #[test]
    fn plain_keys_do_not_wait_for_an_encrypted_key_derivation() {
        block_on(async {
            let executor = SshExecutor::new(tokio::runtime::Handle::current());
            let _busy = executor.derivation().acquire_owned().await.unwrap();
            let mut auth = Authentication::new(executor.clone(), Stop::new(), Stop::new());
            for pem in [
                include_str!("../tests/fixtures/keys/corpus/ossh-ed25519-plain"),
                include_str!("../tests/fixtures/keys/corpus/ppk3-ed25519-plain"),
                include_str!("../tests/fixtures/keys/corpus/p8-ecdsa384-plain"),
                include_str!("../tests/fixtures/keys/corpus/pem-rsa2048-plain"),
            ] {
                timeout(
                    Duration::from_secs(2),
                    auth.load(Hop::Target, pem.into(), Some("unused".into())),
                )
                .await
                .expect("plain key waited for a derivation permit")
                .unwrap();
            }

            let encrypted = include_str!("../tests/fixtures/keys/corpus/ppk3-ed25519-enc");
            let shadowed = format!("{encrypted}\nencryption: none");
            assert!(crate::keys::is_encrypted(&shadowed));
            let pending = auth.load(Hop::Target, shadowed, Some("pw-test".into()));
            tokio::pin!(pending);
            assert!(
                timeout(Duration::from_millis(30), &mut pending)
                    .await
                    .is_err()
            );
            assert_eq!(executor.derivation().available_permits(), 0);
        });
    }

    #[test]
    fn jump_key_is_reused_once_only_for_identical_credentials() {
        block_on(async {
            let executor = SshExecutor::new(tokio::runtime::Handle::current());
            let pem = include_str!("../tests/fixtures/keys/corpus/ppk2-ed25519-enc");
            let pass = || Some("pw-test".to_owned());
            let mut auth = Authentication::new(executor.clone(), Stop::new(), Stop::new());
            let jump = auth.load(Hop::Jump, pem.into(), pass()).await.unwrap();
            let target = auth.load(Hop::Target, pem.into(), pass()).await.unwrap();
            assert!(Arc::ptr_eq(&jump, &target));
            assert!(auth.jump_key.is_none());

            let next = auth.load(Hop::Jump, pem.into(), pass()).await.unwrap();
            assert!(!Arc::ptr_eq(&jump, &next));
            assert_eq!(
                auth.load(Hop::Target, pem.into(), Some("wrong".into()))
                    .await
                    .err(),
                Some(SshError::AuthFailed)
            );
            assert!(auth.jump_key.is_none());

            let jump = auth.load(Hop::Jump, pem.into(), pass()).await.unwrap();
            let other = include_str!("../tests/fixtures/keys/corpus/pem-rsa2048-enc");
            let target = auth.load(Hop::Target, other.into(), pass()).await.unwrap();
            assert_ne!(jump.public_key(), target.public_key());
            assert!(auth.jump_key.is_none());
        });
    }

    #[test]
    fn the_password_answers_only_what_plainly_asks_for_it() {
        for prompt in [
            "Password: ",
            "password:",
            "\r\nPassword:",
            "Welcome\nPassword:",
            "Enter password: ",
            "Please enter your password:",
            "LDAP Password: ",
            "login password for user:\t",
            "Password for user@host.example:",
            "Password for 'user':",
            "user's Password: ",
            "user@host's password: ",
            "(user@host) Password: ",
            "Enter the password for user:",
            "Please enter the login password for user@host:",
            "Password for user user: ",
            "Only for those who work here. See the code of conduct.\nPassword: ",
        ] {
            assert!(password_prompt(prompt, false, "user"), "{prompt:?}");
            assert!(password_prompt(prompt, false, "CORP\\user"), "{prompt:?}");
            assert!(!password_prompt(prompt, true, "user"), "{prompt:?}");
        }
        for prompt in [
            "",
            "password",
            "PASSWORD:",
            "Password:  ",
            "Password for:",
            "OTP:",
            "PIN: ",
            "One-time password:",
            "One-time password for user:",
            "Enter one-time password: ",
            "New password: ",
            "Enter new password:",
            "Retype new password: ",
            "Current password:",
            "(current) UNIX password: ",
            "Password for vpn:",
            "Password for user of vpn:",
            "other@host's password: ",
            "(vpn) Password:",
            "Password:\nCode:",
            "One-time\nPassword:",
            "New\nPassword: ",
            "Enter the 6-digit code.\nPassword:",
            "Enter the vpn password for user:",
            "Password for the user:",
        ] {
            assert!(!password_prompt(prompt, false, "user"), "{prompt:?}");
        }
        // The same name in two domains is two users.
        for (user, asks) in [
            ("CORP\\u", true),
            ("corp\\U", true),
            ("u", true),
            ("OTHER\\u", false),
        ] {
            for prompt in ["Password for CORP\\u:", "(CORP\\u@host) Password: "] {
                assert_eq!(
                    password_prompt(prompt, false, user),
                    asks,
                    "{user} {prompt:?}"
                );
            }
        }
    }

    #[test]
    fn a_welcome_speaks_of_no_other_secret() {
        for said in [
            "\n",
            "Sign in\nTwo steps",
            "Welcome to build-7\nLast login: Mon Dec 21 09:12:44 from 192.0.2.7",
            "Unauthorized access is a violation of 18 U.S. Code 1030.",
            "Authorized users only. The code of conduct applies.",
            "Nobody can sign in from more than five places at one time.",
            "This server wants two-factor authentication.",
            "Typing is recorded. Report what you find to security.",
            "Do not copy code from this server. Code reviews are on Monday.",
            "欢迎使用\n您的密码将在 5 天后过期",
        ] {
            assert!(!another_secret(said), "{said:?}");
        }
        for said in [
            "Enter your OTP",
            "One-time password",
            "Enter the one time code",
            "RSA SecurID\nEnter PASSCODE",
            "Sign in\nToken:",
            "Type the PIN of your card",
            "A verification code is on its way to you",
            "Enter the 6-digit code from the app",
            "Enter the code that we sent to ***0000",
            "Enter your authenticator code.",
            "Google Authenticator code",
            "Two-factor code",
            "MFA code required",
            "Type in the code from your phone",
            "Your password has expired. Choose a new password.",
            "请输入动态口令",
            "短信验证码已发送",
            "請輸入驗證碼",
        ] {
            assert!(another_secret(said), "{said:?}");
        }
    }
}
