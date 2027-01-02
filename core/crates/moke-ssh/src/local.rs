// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Optional settings for a single hop. The caller resolves paths and chooses
//! which configuration to trust. No keys or passphrases are stored here.

use crate::{
    Agent,
    known_hosts::{KnownHosts, Lookup},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Open an approved local file for reading. Inspect the same handle that is
/// returned. Only an absent file may be reported as `NotFound`.
pub type OpenFile = dyn Fn(&Path) -> std::io::Result<std::fs::File> + Send + Sync;

/// Control characters, line separators and directional formatting can
/// change the apparent order or origin of a login prompt.
pub fn unsafe_for_prompt(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2066}'..='\u{2069}')
}

/// Text supplied by the application for local questions. A server's own
/// interactive prompts always pass through unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoginText {
    pub password: &'static str,
    pub passphrase: &'static str,
    pub wrong_passphrase: &'static str,
    pub denied: &'static str,
}
impl Default for LoginText {
    fn default() -> Self {
        Self {
            password: "Password: ",
            passphrase: "Passphrase for key",
            wrong_passphrase: "Incorrect key passphrase.",
            denied: "Permission denied, please try again.",
        }
    }
}

/// Permitted methods for a connection from a configuration file. A server
/// must also offer each method. By default none are allowed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ConfiguredAuth {
    pub text: LoginText,
    pub public_key: bool,
    pub keyboard_interactive: bool,
    pub password: bool,
}

#[derive(Clone)]
pub struct LocalSsh {
    pub known_hosts: KnownHosts,
    /// None keeps the host's normal credential request.
    pub identities: Option<Identities>,
    /// Must return immediately. Server text is for display only. Do not log it.
    pub report: Arc<dyn Fn(LocalEvent) + Send + Sync>,
}

#[derive(Clone, Default)]
pub struct Identities {
    /// For this hop's first login question, never a key passphrase.
    pub login_notice: String,
    /// None selects the default paths. Some(empty) selects no files.
    pub files: Option<Vec<PathBuf>>,
    pub defaults: Vec<PathBuf>,
    pub certificates: Vec<PathBuf>,
    pub agent: Agent,
    pub identities_only: bool,
}

impl Identities {
    /// Default paths relative to an already resolved SSH directory.
    pub fn standard(directory: &Path) -> Self {
        let names = [
            "id_rsa",
            "id_ecdsa",
            "id_ecdsa_sk",
            "id_ed25519",
            "id_ed25519_sk",
        ];
        Self {
            defaults: names.iter().map(|name| directory.join(name)).collect(),
            agent: Agent::System,
            ..Self::default()
        }
    }
}

/// File numbers are zero based in the selected list. Never includes key
/// material, agent comments, local file contents or passphrases.
pub enum LocalEvent {
    Host(Lookup),
    File { index: usize, problem: FileProblem },
    Certificate { index: usize, problem: FileProblem },
    AgentRefused,
    AgentUnavailable,
    Rejected { fingerprint: String },
    Disconnected(String),
    AgentEmpty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileProblem {
    Missing,
    Permission,
    Unreadable,
    Invalid,
    Unsupported,
    NoAgentKey,
    PassphraseRequired,
    WrongPassphrase,
    KeyMismatch,
}
