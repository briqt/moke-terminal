// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What is opened from the configuration here has to go where the installed ssh goes, over the
//! same jump host and with the same settings for each of the two.
//!
//! ssh starts another ssh for a jump host. Here that one is a script, which has the real ssh print
//! its settings (`-G`) for the very words it was started with. Nothing is ever dialed: the first
//! ssh waits for the output of the script, and a host without a jump host is only asked about.

use super::oracle::{Case, Folder, ask, installed, names, settings};
use crate::ssh_config::directory::sensitive;
use crate::ssh_config::program::Sources;
use crate::{ConfiguredHost, SshConfigPeer, SshConfigUse, ssh_config_directory};
use std::collections::{BTreeMap, HashMap};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Settings = HashMap<String, Vec<String>>;

/// A folder with nothing but the script in it, for the only place to look for programs.
struct Relay {
    folder: PathBuf,
    ssh: PathBuf,
}

impl Relay {
    fn new(root: &Path) -> Self {
        let path = std::env::var_os("PATH").unwrap();
        let ssh = std::env::split_paths(&path)
            .map(|p| p.join("ssh"))
            .find(|p| p.is_file())
            .unwrap();
        let folder = root.join("bin");
        std::fs::create_dir_all(&folder).unwrap();
        let script = folder.join("ssh");
        // A command of its own does not name the file, unlike the one ssh makes of `ProxyJump`. The
        // first ssh ends this one as soon as its output is closed, so it stays open until the end.
        let text = format!(
            "#!/bin/sh\n'{}' -G -F \"$MOKE_CONFIG\" \"$@\" >\"$MOKE_HOP\" 2>&1 </dev/null\n",
            ssh.display()
        );
        std::fs::write(&script, text).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self { folder, ssh }
    }

    /// The settings of the ssh that is started for the way to `name`, or its message. Only for a
    /// host that has one.
    fn hop(&self, config: &str, name: &str) -> Result<Settings, String> {
        use std::os::unix::process::CommandExt;
        let found = self.folder.join("found");
        let _ = std::fs::remove_file(&found);
        let out = Command::new(&self.ssh)
            // It starts the program it was started as if that has a path.
            .arg0("ssh")
            .args(["-F", config, "-o", "BatchMode=yes"])
            .args(["-o", "IdentityFile=none", "-o", "IdentityAgent=none"])
            .arg(name)
            .env("PATH", &self.folder)
            .env("SHELL", "/bin/sh")
            .env("MOKE_CONFIG", config)
            .env("MOKE_HOP", &found)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        let Ok(text) = std::fs::read_to_string(&found) else {
            return Err(said);
        };
        if text.lines().any(|l| l.starts_with("hostname ")) {
            Ok(settings(&text))
        } else {
            Err(text)
        }
    }
}

fn first<'a>(settings: &'a Settings, keyword: &str) -> Option<&'a str> {
    let value = settings.get(keyword)?.first()?.as_str();
    (value != "none").then_some(value)
}

/// What one of the two hosts is reached with here, but not by ssh.
fn differences(ours: &SshConfigPeer, theirs: &Settings, default: &Settings) -> Vec<String> {
    let mut out = Vec::new();
    let mut compare = |what: &str, ours: String, theirs: String| {
        if ours != theirs {
            out.push(format!("{what}: {ours:?}, ssh {theirs:?}"));
        }
    };
    let one = |keyword: &str| theirs[keyword][0].clone();
    compare("hostname", ours.place.address.clone(), one("hostname"));
    compare("port", ours.place.port.to_string(), one("port"));
    compare("user", ours.place.username.clone(), one("user"));
    let home = default["userknownhostsfile"][0]
        .split_once("/.ssh/")
        .unwrap()
        .0;
    let plain = |keyword: &str, value: &str| {
        let value = match value.strip_prefix("~/") {
            Some(rest) => format!("{home}/{rest}"),
            None => value.to_owned(),
        };
        match value.as_str() {
            // The names of the same thing.
            "true" => "yes".to_owned(),
            "false" => "no".to_owned(),
            // Replaced by ssh when it opens the file, so that it prints them as written.
            _ if keyword == "identityfile" => value
                .replace("%h", &one("hostname"))
                .replace("%n", &one("host")),
            _ => value,
        }
    };
    let every = |keyword: &str, values: &[String]| {
        let values: Vec<_> = values.iter().map(|v| plain(keyword, v)).collect();
        values.join(" ")
    };
    for (keyword, values) in theirs {
        let known = ours
            .options
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(keyword));
        // These are compared by where they lead, and nothing but the way on is asked of a jump host.
        let elsewhere = ["proxyjump", "proxycommand", "requesttty", "sessiontype"];
        if elsewhere.contains(&keyword.as_str()) {
            continue;
        }
        let here = match known {
            Some((_, values)) => every(keyword, values),
            // It is one that would matter, so nothing but what ssh does anyway is allowed.
            None if crate::ssh_config::parse::KEYWORDS
                .iter()
                .any(|k| k.eq_ignore_ascii_case(keyword) && sensitive(k)) =>
            {
                match default.get(keyword) {
                    Some(values) => every(keyword, values),
                    None => "none".to_owned(),
                }
            }
            None => continue,
        };
        compare(keyword, here, every(keyword, values));
    }
    out
}

#[derive(Default)]
struct Seen {
    direct: usize,
    jumps: usize,
    /// By what is wrong, the first configuration that shows it.
    wrong: BTreeMap<String, String>,
}

impl Seen {
    fn report(&self, at_least: usize) {
        println!("{} direct, {} over a jump host", self.direct, self.jumps);
        let shown = self
            .wrong
            .iter()
            .map(|(what, text)| format!("--- {what}\n{text}\n"));
        let shown = shown.collect::<String>();
        assert!(self.wrong.is_empty(), "{}:\n{shown}", self.wrong.len());
        assert!(self.jumps >= at_least, "too few to tell: {}", self.jumps);
    }
}

/// Compares every name of one configuration that can be opened from here.
fn check(case: &Case, relay: &Relay, default: &Settings, seen: &mut Seen) {
    let directory = ssh_config_directory(&case.files, &case.context, "/nowhere", &[]).unwrap();
    let rows: Vec<&ConfiguredHost> = directory
        .groups
        .iter()
        .flat_map(|(_, rows)| rows)
        .chain(&directory.code_hosts)
        .collect();
    let sources = Sources::read(&case.files, &case.context).unwrap();
    for name in names(&sources.programs().unwrap()[0]) {
        let Some(row) = rows.iter().find(|r| r.names.contains(&name)) else {
            continue;
        };
        if row.usage != SshConfigUse::Evaluated {
            continue;
        }
        *(if row.via.is_empty() {
            &mut seen.direct
        } else {
            &mut seen.jumps
        }) += 1;
        if let Err(found) = compare(row, &case.files[0].name, &name, relay, default) {
            let text = String::from_utf8_lossy(&case.files[0].content);
            let text = format!("# {name}\n{text}");
            seen.wrong.entry(found).or_insert(text);
        }
    }
}

fn compare(
    row: &ConfiguredHost,
    config: &str,
    name: &str,
    relay: &Relay,
    default: &Settings,
) -> Result<(), String> {
    let same = |what: &str, ours, theirs: &Settings| {
        let found = differences(ours, theirs, default);
        let same = found.is_empty().then_some(());
        same.ok_or(format!("{what}{}", found.join("; ")))
    };
    let theirs = ask(config, name)?;
    same("", &row.target, &theirs)?;
    let way = |s: &Settings| {
        first(s, "proxyjump")
            .or(first(s, "proxycommand"))
            .map(str::to_owned)
    };
    let via = match (row.via.as_slice(), way(&theirs)) {
        ([], None) => return Ok(()),
        ([(_, via)], Some(_)) => via,
        (via, way) => return Err(format!("{} jump hosts, ssh {way:?}", via.len())),
    };
    // Only one found by its name is the script. Another must not be started.
    if let Some(command) = first(&theirs, "proxycommand").filter(|c| !c.starts_with("ssh ")) {
        return Err(format!("a jump host, ssh {command:?}"));
    }
    let hop = relay.hop(config, name)?;
    same("jump host: ", via, &hop)?;
    match way(&hop) {
        Some(more) => Err(format!("the jump host has one too: {more}")),
        None => Ok(()),
    }
}

/// Ways to name a jump host, and what can differ between the two hosts.
const CONDITIONS: &[&str] = &[
    "Host app",
    "Host app db",
    "Host gw",
    "Host gw relay",
    "Host relay",
    "Host *",
    "Host * !gw",
    "Host g?",
    "Host \"app\" 'gw'",
    "Match all",
    "Match host gw",
    "Match host *.example",
    "Match host !*.example,*",
    "Match originalhost gw",
    "Match !originalhost gw,relay",
    "Match user me",
    "Match user !me,*",
    "Match localuser *",
    "Match final host gw.example",
    "Match final all",
];
/// Known to newer versions only.
const NEWER: &[&str] = &[
    "Match sessiontype none",
    "Match sessiontype shell",
    "Match sessiontype exec",
    "Match command \"\"",
    "Match command *",
    "Match tagged x",
];
const SETTINGS: &[&str] = &[
    "HostName %h.example",
    "HostName 10.0.0.1",
    "HostName gw",
    "Port 2200",
    "Port 22",
    "User me",
    "User ops",
    "IdentityFile ~/.ssh/a",
    "IdentityFile ~/.ssh/%h",
    "IdentityFile none",
    "IdentitiesOnly yes",
    "IdentityAgent none",
    "UserKnownHostsFile ~/.ssh/known-a ~/.ssh/known-b",
    "GlobalKnownHostsFile none",
    "HostKeyAlias other",
    "StrictHostKeyChecking yes",
    "StrictHostKeyChecking accept-new",
    "ForwardAgent yes",
    "PreferredAuthentications password",
];
const WAYS: &[&str] = &[
    "ProxyJump gw",
    "ProxyJump gw",
    "ProxyJump GW",
    "ProxyJump \"gw\"",
    "ProxyJump me@gw",
    "ProxyJump gw:2200",
    "ProxyJump relay",
    "ProxyJump ssh://ops@gw:2200",
    "ProxyJump %r@gw",
    "ProxyJump gw-%p",
    "ProxyJump gw-%k",
    "ProxyJump gw,relay",
    // A comment needs no space before it.
    "ProxyJump gw#2",
    "ProxyJump user#1@gw",
    "ProxyJump \"ops@gw\"",
    "ProxyJump \"-gw\"",
    "ProxyJump \"\"",
    "ProxyJump app",
    r"ProxyJump corp\me@gw",
    "ProxyJump $USER@gw",
    "ProxyJump none",
    "ProxyCommand none",
    "ProxyCommand ssh -W %h:%p gw",
    "ProxyCommand ssh -q -W [%h]:%p gw",
    "ProxyCommand ssh -l me -W %h:%p ops@gw",
    "ProxyCommand ssh -W %h:%p ops@gw -l me",
    "ProxyCommand ssh -p 2200 -W %h:%p ssh://gw:2300",
    "ProxyCommand ssh -W %h:%p gw:2200",
    "ProxyCommand ssh -W %h:%p [gw]",
    "ProxyCommand ssh -l %r -W %h:%p gw",
    "ProxyCommand ssh -l $USER -W %h:%p gw",
    "ProxyCommand ssh -W %h:%p gw&true",
    r"ProxyCommand ssh -l corp\me -W %h:%p gw",
    "ProxyCommand ssh -q me@gw nc -w 5 %h %p 2>/dev/null",
    "ProxyCommand ssh gw nc %h %p",
    "ProxyCommand knock&&/usr/bin/ssh -W %h:%p gw",
    "ProxyCommand $DIR/ssh -W %h:%p gw",
    "ProxyCommand /opt/%h/ssh -W %h:%p gw",
    "ProxyCommand /opt/corp/wrapper/ssh -W %h:%p gw",
    "ProxyCommand ssh -W %h:%p gw #2",
];
/// Settings with tokens. ssh replaces them in some of these only.
const TOKENS: &[&str] = &[
    "UserKnownHostsFile ~/.ssh/%h-%n-%p-%r-%k",
    "UserKnownHostsFile ~/.ssh/%k\n  HostKeyAlias a",
    "UserKnownHostsFile ~/.ssh/%k\n  HostKeyAlias a-%h",
    "HostKeyAlias a-%h",
    "HostKeyAlias a%%b",
    "HostKeyAlias foo bar",
    "HostKeyAlias \"foo bar\"",
    "GlobalKnownHostsFile /etc/ssh/%h",
];
/// Known to newer versions only.
const JUMP_TOKEN: &str = "UserKnownHostsFile ~/.ssh/known-%j";

/// The fewest lines that tell each way apart, so that a random mixture is not all there is.
const EACH: &[&str] = &[
    "Host gw\n  HostName gw.example\n  Port 2222\n  User ops\n",
    "Match user me\n  Port 2223\n  IdentityFile ~/.ssh/me\n",
    "Match user !me,*\n  IdentityFile ~/.ssh/not-me\n",
    "Match originalhost gw\n  UserKnownHostsFile ~/.ssh/known-gw\n  StrictHostKeyChecking yes\n",
    "Match !originalhost gw\n  HostKeyAlias not-gw\n  IdentityAgent none\n",
    "Match host gw.example\n  IdentitiesOnly yes\n",
];

#[test]
fn a_host_and_its_jump_host_are_reached_as_ssh_reaches_them() {
    let Some(user) = installed() else { return };
    let folder = Folder::new("hops");
    let relay = Relay::new(&folder.0);
    let home = |name: String| folder.0.join(name).to_str().unwrap().to_owned();
    let empty = Case::write(&[("~/.ssh/config", "")], &home("empty".into()), &user);
    let default = ask(&empty.files[0].name, "other").unwrap();
    let mut seen = Seen::default();
    for (i, way) in WAYS.iter().enumerate() {
        let start = format!("Host app\n  HostName app.example\n  {way}\n");
        for (j, end) in EACH.iter().enumerate() {
            // One at a time, and all of them.
            for (k, end) in [end.to_string(), EACH[j..].concat()].iter().enumerate() {
                let text = format!("{start}{end}");
                let home = home(format!("each-{i}-{j}-{k}"));
                let case = Case::write(&[("~/.ssh/config", &text)], &home, &user);
                check(&case, &relay, &default, &mut seen);
            }
        }
    }
    seen.report(150);

    let mut tokens = TOKENS.to_vec();
    let text = format!("Host gw\n  {JUMP_TOKEN}\n");
    let case = Case::write(&[("~/.ssh/config", &text)], &home("token".into()), &user);
    if ask(&case.files[0].name, "gw").is_ok() {
        tokens.push(JUMP_TOKEN);
    }
    let mut seen = Seen::default();
    for (i, way) in WAYS.iter().enumerate() {
        for (j, setting) in tokens.iter().enumerate() {
            let text = format!(
                "Host app\n  HostName app.example\n  {way}\nHost gw\n  User ops\nHost *\n  {setting}\n"
            );
            let home = home(format!("tokens-{i}-{j}"));
            let case = Case::write(&[("~/.ssh/config", &text)], &home, &user);
            check(&case, &relay, &default, &mut seen);
        }
    }
    seen.report(40);

    let mut conditions = CONDITIONS.to_vec();
    for line in NEWER {
        let text = format!("{line}\n  Port 5\n");
        let home = home("newer".into());
        let case = Case::write(&[("~/.ssh/config", &text)], &home, &user);
        if ask(&case.files[0].name, "gw").is_ok() {
            conditions.push(line);
        }
    }
    let mut seed = 7u32;
    let mut pick = |n: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % n
    };
    let mut seen = Seen::default();
    for round in 0..200 {
        let mut text = String::new();
        for name in ["app", "db"] {
            text += &format!("Host {name}\n  {}\n", WAYS[pick(WAYS.len())]);
        }
        for _ in 0..5 {
            text += conditions[pick(conditions.len())];
            text += "\n";
            for _ in 0..pick(3) {
                text += &format!("  {}\n", SETTINGS[pick(SETTINGS.len())]);
            }
            if pick(8) == 0 {
                text += &format!("  {}\n", WAYS[pick(WAYS.len())]);
            }
        }
        // The names have to be there, for a list only has those.
        text += "Host gw relay\n";
        let home = home(format!("mixture-{round}"));
        let case = Case::write(&[("~/.ssh/config", &text)], &home, &user);
        check(&case, &relay, &default, &mut seen);
    }
    seen.report(60);
}
