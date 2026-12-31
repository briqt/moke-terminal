// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a configuration says of one name. The first value of a setting counts, as in ssh.
//!
//! Nothing is run or looked up. A condition that would need it stays open, and a setting that
//! decides where a connection goes is in doubt if it depends on one.

use super::jump::{HopName, Purpose, command_as_jump, parse_hops, plain};
use super::parse::{Keyword, any_of, expand, port};
use super::program::{Op, Program, Step, Subject, Test};
use super::{SshConfigContext, SshConfigReason};
use std::collections::{BTreeMap, HashMap};

/// Settings that decide where a connection goes and as whom, or whether it can be made here.
const DECISIVE: &[Keyword] = &[
    "HostName",
    "Port",
    "User",
    "ProxyJump",
    "ProxyCommand",
    "IdentityFile",
    "CertificateFile",
    "PKCS11Provider",
    "SecurityKeyProvider",
    "CanonicalizeHostname",
    "RefuseConnection",
    "Tag",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Active {
    No,
    /// Depends on the condition of this step.
    Open(usize),
    Yes,
}

/// A place in the files.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct At {
    pub file: usize,
    pub line: u32,
}

/// Why a decisive setting is not known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Doubt {
    /// It depends on a condition, by its name.
    Condition(String),
    /// The line with this keyword cannot be read.
    Line(Keyword, At),
}

pub(super) struct Resolved {
    name: String,
    values: HashMap<Keyword, String>,
    pub identities: Vec<String>,
    pub options: BTreeMap<Keyword, Vec<String>>,
    pub forwards: Vec<String>,
    /// Settings of the user's files that apply, in the order they are met.
    pub set: Vec<Keyword>,
    pub doubts: Vec<Doubt>,
    /// The `Host` line with this very name that applies to it.
    pub declared: Option<At>,
    /// Whether a condition asked for the user name before the file said it.
    asked_user: bool,
    /// Whether something that can't be read or answered might give the address.
    pub address_in_doubt: bool,
}

fn is_none(value: &str) -> bool {
    value.eq_ignore_ascii_case("none")
}

impl Resolved {
    pub fn get(&self, keyword: &str) -> Option<&str> {
        self.values.get(keyword).map(String::as_str)
    }

    /// `get`, but `none` counts as unset.
    pub fn some(&self, keyword: &str) -> Option<&str> {
        self.get(keyword).filter(|v| !is_none(v))
    }

    pub fn yes(&self, keyword: &str) -> bool {
        self.get(keyword)
            .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "yes" | "true" | "always"))
    }

    fn taken(&self, keyword: Keyword) -> bool {
        match keyword {
            "IdentityFile" => !self.identities.is_empty(),
            // The first of the two counts. `ProxyJump none` leaves the way open for a command,
            // `ProxyCommand none` does not leave it open for a jump host.
            "ProxyJump" => self.get(keyword).or(self.get("ProxyCommand")).is_some(),
            "ProxyCommand" => self.get(keyword).or(self.some("ProxyJump")).is_some(),
            _ => self.values.contains_key(keyword),
        }
    }

    /// The address, before it is known to be one.
    pub fn address(&self) -> String {
        let written = self.get("HostName").unwrap_or("%h");
        // Lines with other tokens are not taken in.
        let address = expand(written, |c| (c == 'h').then_some(self.name.as_str()));
        address.unwrap_or_default().to_ascii_lowercase()
    }

    pub fn port(&self) -> i32 {
        self.get("Port").and_then(port).unwrap_or(22)
    }

    pub fn user(&self) -> Option<&str> {
        self.get("User")
    }

    pub fn asks_user(&self) -> bool {
        self.user().is_none() || self.asked_user
    }

    /// Whether this goes by a user name that is still to be asked for.
    pub fn leans_on_user(&self) -> bool {
        let named = |jump: &str| jump.contains("%r");
        self.asked_user || (self.user().is_none() && self.some("ProxyJump").is_some_and(named))
    }

    /// Replaces the tokens in a value that differ from host to host. The others stay as written,
    /// and then it is not complete: they stand for something of the computer the file is from.
    pub fn fill(&self, text: &str, user: &str) -> (String, bool) {
        let (address, port) = (self.address(), self.port().to_string());
        // Only the name of the jump host, as written.
        let last = self.some("ProxyJump").and_then(parse_hops);
        let last = last.and_then(|mut hops| hops.pop());
        let last = last.map_or(String::new(), |hop| hop.host);
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        let mut complete = true;
        while let Some(at) = rest.find('%') {
            out.push_str(&rest[..at]);
            let token = &rest[at..];
            let end = token.char_indices().nth(2).map_or(token.len(), |(i, _)| i);
            out.push_str(match &token[..end] {
                "%%" => "%",
                "%h" => &address,
                "%n" => &self.name,
                "%p" => &port,
                "%r" => user,
                "%k" => self.get("HostKeyAlias").unwrap_or(&self.name),
                "%j" => &last,
                other => {
                    complete = false;
                    if other == "%d" { "~" } else { other }
                }
            });
            rest = &token[end..];
        }
        (out + rest, complete)
    }

    /// The hosts on the way, as named. Otherwise the setting that only ssh can carry out: a command
    /// that is not one of the two that mean the same as a jump host, or a name for one that can
    /// come out as another in the command that ssh makes of it.
    pub fn jump(&self, user: &str) -> Result<Vec<HopName>, SshConfigReason> {
        let only_ssh = |name: Keyword| SshConfigReason::Setting { name: name.into() };
        if let Some(jump) = self.some("ProxyJump") {
            let (address, port) = (self.address(), self.port().to_string());
            let written = expand(jump, |c| match c {
                'h' => Some(&address),
                'n' => Some(&self.name),
                'p' => Some(&port),
                'r' => Some(user),
                _ => None,
            });
            let mut hops = written.as_deref().and_then(parse_hops);
            // The shell that ssh starts takes the quotes off a name of its own.
            for hop in hops.iter_mut().flatten() {
                let quoted = hop.host.strip_prefix('"');
                let name = quoted.and_then(|h| h.strip_suffix('"'));
                // Without them, these are an option and nothing at all.
                if let Some(name) = name.filter(|n| !n.is_empty() && !n.starts_with('-')) {
                    hop.host = name.to_owned();
                }
            }
            let same = |hop: &HopName| plain(&hop.host) && hop.user.as_deref().is_none_or(plain);
            let hops = hops.filter(|h| h.iter().all(same));
            let hops = hops.ok_or_else(|| only_ssh("ProxyJump"))?;
            // ssh gives up on a jump host that is written like the host it is meant to lead to.
            let itself = |hop: &HopName| {
                hop.host.eq_ignore_ascii_case(&address)
                    && hop.port.unwrap_or(22) == self.port()
                    && hop.user.as_deref().is_none_or(|u| u == user)
            };
            return if hops.last().is_some_and(itself) {
                Err(SshConfigReason::JumpLoop)
            } else {
                Ok(hops)
            };
        }
        match self.some("ProxyCommand") {
            Some(command) => match command_as_jump(command) {
                Some(hop) => Ok(vec![hop]),
                None => Err(only_ssh("ProxyCommand")),
            },
            None => Ok(Vec::new()),
        }
    }
}

struct Reader<'a> {
    program: &'a Program,
    context: &'a SshConfigContext,
    /// Files from this one on belong to the system.
    users: usize,
    /// Whether the file that ssh started from is one of these. What a file of the user includes
    /// speaks for the user, wherever it is.
    system: bool,
    purpose: Purpose,
    out: Resolved,
}

pub(super) fn resolve(
    program: &Program,
    context: &SshConfigContext,
    users: usize,
    name: &str,
    user: Option<&str>,
    port: Option<i32>,
    purpose: Purpose,
) -> Resolved {
    let given = [
        ("User", user.map(str::to_owned)),
        ("Port", port.map(|p| p.to_string())),
    ];
    let values = given.into_iter().filter_map(|(k, v)| Some((k, v?)));
    let mut reader = Reader {
        program,
        context,
        users,
        system: false,
        purpose,
        out: Resolved {
            name: name.to_owned(),
            values: values.collect(),
            identities: Vec::new(),
            options: BTreeMap::new(),
            forwards: Vec::new(),
            set: Vec::new(),
            doubts: Vec::new(),
            declared: None,
            asked_user: false,
            address_in_doubt: false,
        },
    };
    reader.run(false);
    if program.twice {
        // The address is settled by then, also if nothing has set it.
        let values = &mut reader.out.values;
        values.entry("HostName").or_insert_with(|| "%h".to_owned());
        reader.run(true);
    }
    reader.out
}

impl Reader<'_> {
    fn run(&mut self, last: bool) {
        let mut active = Active::Yes;
        let mut ignored: Option<String> = None;
        // The most an included file can be: what it was included in.
        let mut limit = Active::Yes;
        let mut outer = Vec::new();
        // The second reading compares with the address that the first one found.
        let name = if last {
            self.out.address()
        } else {
            self.out.name.clone()
        };
        let mut i = 0;
        while let Some(step) = self.program.steps.get(i) {
            i += 1;
            match &step.op {
                Op::File => {
                    self.system = step.file >= self.users;
                    ignored = None;
                    (active, limit) = (Active::Yes, Active::Yes);
                }
                Op::Enter => {
                    outer.push((active, limit));
                    limit = active;
                }
                Op::Leave => (active, limit) = outer.pop().expect("balanced"),
                Op::Host(patterns) => {
                    let hit = any_of(patterns.iter().map(String::as_str), &name);
                    active = if hit { limit } else { Active::No };
                    if hit && self.out.declared.is_none() && patterns.contains(&self.out.name) {
                        if self.program.directory
                            && let Active::Open(condition) = limit
                        {
                            let doubt = self.condition(condition);
                            self.out.doubts.push(doubt);
                        }
                        self.out.declared = Some(step.at());
                    }
                    if !hit {
                        i = step.after;
                    }
                }
                Op::Match(tests) => {
                    active = match self.check(tests, last) {
                        Some(true) => limit,
                        Some(false) => {
                            i = step.after;
                            Active::No
                        }
                        None => Active::Open(i - 1),
                    }
                }
                Op::Set(keyword, value) => {
                    if self.program.directory
                        && *keyword == "IgnoreUnknown"
                        && active == Active::Yes
                        && ignored.is_none()
                    {
                        ignored = Some(value.to_ascii_lowercase());
                    }
                    self.set(active, keyword, value)
                }
                Op::Unknown(keyword) => {
                    if active != Active::No
                        && !ignored
                            .as_ref()
                            .is_some_and(|p| any_of(p.split(','), keyword))
                    {
                        self.out.doubts.push(Doubt::Line("Unknown", step.at()));
                    }
                }
                Op::Paths(keyword, values) => {
                    if active == Active::Yes && !self.out.taken(keyword) {
                        self.out.options.insert(keyword, values.clone());
                    }
                    self.set(active, keyword, &values.join(" "))
                }
                Op::Bad(keyword) => {
                    self.out.address_in_doubt |= active != Active::No
                        && matches!(*keyword, "HostName" | "Include" | "Encoding")
                        && !self.out.taken("HostName");
                    if self.program.directory && active != Active::No
                        || DECISIVE.contains(keyword) && !self.out.taken(keyword)
                    {
                        self.out.doubts.push(Doubt::Line(keyword, step.at()));
                    }
                }
            }
        }
    }

    fn set(&mut self, active: Active, keyword: Keyword, value: &str) {
        if self.program.directory && active == Active::No {
            return;
        }
        // Distributions turn this on for everybody. Without a ticket ssh goes on with the other
        // ways to log in, which are the ones there are here.
        if self.program.directory && self.system && keyword == "GSSAPIAuthentication" {
            return;
        }
        if let Active::Open(condition) = active {
            let first = !self.out.taken(keyword);
            self.out.address_in_doubt |= first && keyword == "HostName";
            if DECISIVE.contains(&keyword) && first
                || self.program.directory
                    && (first || matches!(keyword, "IdentityFile" | "CertificateFile"))
                    && super::directory::sensitive(keyword)
            {
                let doubt = self.condition(condition);
                self.out.doubts.push(doubt);
            }
            return;
        }
        if (!self.system || self.program.directory && keyword == "LocalForward")
            && !self.out.set.contains(&keyword)
        {
            self.out.set.push(keyword);
        }
        if self.program.directory
            && super::directory::sensitive(keyword)
            && active == Active::Yes
            && (!self.out.taken(keyword) || matches!(keyword, "IdentityFile" | "CertificateFile"))
        {
            let values = self.out.options.entry(keyword).or_default();
            if values.is_empty()
                || matches!(keyword, "IdentityFile" | "CertificateFile")
                    && !values.iter().any(|v| v == value)
            {
                values.push(value.to_owned());
            }
        }
        let list = match keyword {
            "IdentityFile" => &mut self.out.identities,
            "LocalForward" => &mut self.out.forwards,
            _ => {
                if !self.out.taken(keyword) {
                    self.out.values.insert(keyword, value.to_owned());
                }
                return;
            }
        };
        if !list.iter().any(|v| v == value) {
            list.push(value.to_owned());
        }
    }

    fn condition(&self, index: usize) -> Doubt {
        let step = &self.program.steps[index];
        let Op::Match(tests) = &step.op else {
            unreachable!("only a condition stays open");
        };
        let open = tests.iter().find_map(|t| match &t.subject {
            Subject::Unanswered(name) => Some(name.clone()),
            Subject::LocalUser => Some("Match localuser".to_owned()),
            Subject::Command => Some("Match command".to_owned()),
            _ => None,
        });
        open.map_or(Doubt::Line("Match", step.at()), Doubt::Condition)
    }

    /// None when it cannot be told here.
    fn check(&mut self, tests: &[Test], last: bool) -> Option<bool> {
        let mut open = false;
        // The user name last, so that it is only asked for when it matters.
        let user = |t: &&Test| t.subject == Subject::User;
        let others = tests.iter().filter(|t| !user(t));
        for test in others.chain(tests.iter().filter(user)) {
            let Some(hit) = self.holds(test, last) else {
                open = true;
                continue;
            };
            if hit == test.negated {
                return Some(false);
            }
        }
        (!open).then_some(true)
    }

    fn holds(&mut self, test: &Test, last: bool) -> Option<bool> {
        let patterns = test.patterns.as_str();
        let among = |text: &str| any_of(patterns.split(','), text);
        let folded = |text: &str| {
            let (patterns, text) = (patterns.to_ascii_lowercase(), text.to_ascii_lowercase());
            any_of(patterns.split(','), &text)
        };
        // Something that is not set only equals an empty pattern.
        let optional = |value: Option<&str>| value.map_or(patterns.is_empty(), among);
        Some(match test.subject {
            Subject::All => true,
            Subject::Final | Subject::Canonical => last,
            Subject::Host => folded(&self.out.address()),
            Subject::OriginalHost => folded(&self.out.name),
            Subject::User => match self.out.user() {
                Some(user) => among(user),
                None => {
                    self.out.asked_user = true;
                    let known = &self.context.username;
                    !known.is_empty() && among(known)
                }
            },
            Subject::LocalUser if self.context.local_user.is_empty() => return None,
            Subject::LocalUser => among(&self.context.local_user),
            Subject::Tagged => optional(self.out.get("Tag")),
            // It is not known how the address and the port are written in it.
            Subject::Command if self.purpose == Purpose::Command => return None,
            Subject::Command => optional(None),
            Subject::SessionType => among(match self.purpose {
                Purpose::Shell => "shell",
                Purpose::Relay => "none",
                Purpose::Command => "exec",
            }),
            Subject::Unanswered(_) | Subject::Broken => return None,
        })
    }
}

impl Step {
    fn at(&self) -> At {
        At {
            file: self.file,
            line: self.line,
        }
    }
}
