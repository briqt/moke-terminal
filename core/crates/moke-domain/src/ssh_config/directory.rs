// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A read-only listing from an explicit snapshot. An evaluated record is
//! not a route authorization. Opening it needs a fresh, trusted snapshot.
use super::{
    SshConfigContext, SshConfigError, SshConfigFile, SshConfigProblem, SshConfigReason,
    SshConfigSkipped,
    import::directory_matches,
    list::{Entry, Names, Target, group_names},
    parse::Keyword,
    program::Sources,
};
use crate::store::{ConfigPlace, RestoreHost, Stored};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, PartialEq, Eq)]
pub struct SshConfigPeer {
    pub place: ConfigPlace,
    /// Effective values, including the full list of keys and the individual
    /// paths of each known-hosts directive. Never log these values.
    pub options: BTreeMap<&'static str, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshConfigUse {
    /// A target and options were obtained, without testing their availability.
    Evaluated,
    /// Requires semantics only the local client can provide.
    Local(SshConfigProblem),
    /// Do not attempt to connect with either client.
    Blocked(SshConfigProblem),
}

pub struct ConfiguredHost {
    pub names: Vec<String>,
    pub file: String,
    pub line: u32,
    pub target: SshConfigPeer,
    pub via: Vec<(String, SshConfigPeer)>,
    pub usage: SshConfigUse,
    pub unused: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SshConfigSource {
    Main,
    System,
    Included(String),
}

pub struct SshConfigDirectory {
    pub revision: String,
    /// The explicit root of this snapshot.
    pub source: String,
    pub groups: Vec<(SshConfigSource, Vec<ConfiguredHost>)>,
    pub code_hosts: Vec<ConfiguredHost>,
    /// The saved host id and the configuration row it represents.
    pub represented: Vec<(String, ConfiguredHost)>,
    pub missing_includes: u32,
    pub skipped: Vec<SshConfigSkipped>,
}

pub(super) fn sensitive(key: &str) -> bool {
    matches!(
        key,
        "AddressFamily"
            | "BindAddress"
            | "BindInterface"
            | "CanonicalizeHostname"
            | "IdentityFile"
            | "IdentityFile2"
            | "IdentitiesOnly"
            | "IdentityAgent"
            | "CertificateFile"
            | "PKCS11Provider"
            | "SecurityKeyProvider"
            | "SmartcardDevice"
            | "PubkeyAuthentication"
            | "PreferredAuthentications"
            | "PasswordAuthentication"
            | "KbdInteractiveAuthentication"
            | "KbdInteractiveDevices"
            | "ChallengeResponseAuthentication"
            | "BatchMode"
            | "NumberOfPasswordPrompts"
            | "HostbasedAuthentication"
            | "GSSAPIAuthentication"
            | "StrictHostKeyChecking"
            | "UserKnownHostsFile"
            | "GlobalKnownHostsFile"
            | "HostKeyAlias"
            | "UserKnownHostsFile2"
            | "GlobalKnownHostsFile2"
            | "CheckHostIP"
            | "RevokedHostKeys"
            | "VerifyHostKeyDNS"
            | "NoHostAuthenticationForLocalhost"
            | "NoHostAuthenticationForProxyCommand"
            | "KnownHostsCommand"
            | "ProxyCommand"
            | "ProxyJump"
            | "ProxyUseFdpass"
            | "LocalCommand"
            | "RemoteCommand"
            | "RefuseConnection"
            | "SessionType"
            | "RequestTTY"
    )
}

/// `jumps` tells that the way there is over jump hosts, so that a command to connect with only
/// names them.
fn external(options: &BTreeMap<Keyword, Vec<String>>, jumps: bool) -> Option<Keyword> {
    options.iter().find_map(|(&key, values)| {
        let first = values[0].to_ascii_lowercase();
        let supported = match key {
            // A jump host is judged by settings of its own.
            "ProxyJump" => true,
            "IdentityFile"
            | "UserKnownHostsFile"
            | "GlobalKnownHostsFile"
            | "IdentityAgent"
            | "HostKeyAlias" => values.iter().all(|v| {
                !v.is_empty()
                    && !v.contains('%')
                    && !v.contains("${")
                    && !v.starts_with("//")
                    && !v.starts_with('\\')
            }),
            "IdentitiesOnly" => matches!(first.as_str(), "yes" | "no"),
            "StrictHostKeyChecking" => {
                matches!(first.as_str(), "ask" | "yes" | "no" | "accept-new")
            }
            "AddressFamily" => first == "any",
            "SessionType" => first == "default",
            "CanonicalizeHostname"
            | "BatchMode"
            | "CheckHostIP"
            | "GSSAPIAuthentication"
            | "VerifyHostKeyDNS"
            | "ProxyUseFdpass" => first == "no",
            "ProxyCommand" => jumps || first == "none",
            "KnownHostsCommand" | "LocalCommand" | "RemoteCommand" | "CertificateFile"
            | "PKCS11Provider" => first == "none",
            _ => false,
        };
        (!supported).then_some(key)
    })
}

/// A connection to a card opens no forwards, not even those a saved host would keep.
fn unused(mut names: Vec<String>, forwards: bool) -> Vec<String> {
    names.retain(|name| !sensitive(name));
    let forward = "LocalForward";
    if forwards && !names.iter().any(|n| n == forward) {
        names.push(forward.to_owned());
    }
    names
}

pub(super) fn equivalent_known(target: &Target) -> bool {
    !target.needs_user
        && target.problem.is_none()
        && external(&target.options, !target.hops.is_empty()).is_none()
        && target
            .hops
            .iter()
            .all(|(_, hop)| external(&hop.options, false).is_none())
}

fn usage(entry: &Entry) -> SshConfigUse {
    use SshConfigUse::*;
    let target = &entry.target;
    if let Some(p) = target.problem.clone() {
        return match p.reason {
            SshConfigReason::Refused { .. }
            | SshConfigReason::JumpLoop
            | SshConfigReason::Line { .. } => Blocked(p),
            _ => Local(p),
        };
    }
    let issue = |jump: &str, key: &str| SshConfigProblem {
        jump: jump.to_owned(),
        reason: SshConfigReason::Setting {
            name: key.to_owned(),
        },
    };
    if target.needs_user {
        return Local(issue("", "User"));
    }
    if let Some(key) = external(&target.options, !target.hops.is_empty()) {
        return Local(issue("", key));
    }
    for (hop, peer) in &target.hops {
        if let Some(key) = external(&peer.options, false) {
            return Local(issue(hop, key));
        }
    }
    Evaluated
}

/// List one source. The first file of each slice is the entry point. Other
/// files are only Include candidates. Pass the system configuration directory
/// explicitly. Never probe a user directory, a key, an agent or a host.
pub fn ssh_config_directory(
    files: &[SshConfigFile],
    context: &SshConfigContext,
    system_directory: &str,
    saved: &[Stored<RestoreHost>],
) -> Result<SshConfigDirectory, SshConfigError> {
    ssh_config_snapshot(files, context, system_directory, saved, None)
}

/// Evaluate the exact Include expansion observed while opening the files.
/// Supplied snapshots without a reader retain conservative missing-file rules.
pub fn ssh_config_snapshot(
    files: &[SshConfigFile],
    context: &SshConfigContext,
    system_directory: &str,
    saved: &[Stored<RestoreHost>],
    matches: Option<&super::SshConfigMatches>,
) -> Result<SshConfigDirectory, SshConfigError> {
    let mut sources = Sources::read(files, context)?;
    let program = sources.directory(system_directory, matches)?;
    let mut names = Names::new(&program, context, files.len(), &sources);
    let entries = names.entries()?;
    let uses: Vec<_> = entries.iter().map(usage).collect();
    // A single fully resolved jump can be compared with a saved route.
    // A condition or a command that might alter the route cannot.
    let eligible: Vec<_> = entries
        .iter()
        .map(|e| equivalent_known(&e.target))
        .collect();
    let represented = directory_matches(&entries, saved, &eligible);
    let mut digest = Sha256::new();
    let mut field = |value: &[u8]| {
        digest.update((value.len() as u64).to_le_bytes());
        digest.update(value);
    };
    field(&(files.len() as u64).to_le_bytes());
    for s in [
        &context.home,
        &context.username,
        &context.local_user,
        system_directory,
    ] {
        field(s.as_bytes());
    }
    for file in &sources.files {
        field(file.name.as_bytes());
        field(&file.content)
    }
    if let Some(matches) = matches {
        for patterns in [&matches.user, &matches.system] {
            field(&(patterns.len() as u64).to_le_bytes());
            for (pattern, indices) in patterns {
                field(pattern.as_bytes());
                field(&(indices.len() as u64).to_le_bytes());
                for i in indices {
                    field(&(*i as u64).to_le_bytes());
                }
            }
        }
    }
    let mut result = SshConfigDirectory {
        source: sources
            .files
            .first()
            .map_or_else(String::new, |f| f.name.clone()),
        revision: format!("{:x}", digest.finalize()),
        groups: vec![],
        code_hosts: vec![],
        represented: vec![],
        missing_includes: program.cut.len() as u32,
        skipped: sources.skipped_in_directory(&program, &names.unknown),
    };
    let labels = group_names(
        &sources
            .files
            .iter()
            .map(|f| super::ssh_config_path(&f.name, system_directory))
            .collect::<Vec<_>>(),
    );
    let mut counts = HashMap::<usize, usize>::new();
    for (row, saved) in entries.iter().zip(&represented) {
        if saved.is_none() && !row.is_code_host() {
            *counts.entry(row.at.file).or_default() += 1
        }
    }
    for ((entry, usage), saved) in entries.into_iter().zip(uses).zip(represented) {
        let file = entry.at.file;
        let code = entry.is_code_host();
        let target = entry.target;
        let row = ConfiguredHost {
            names: entry.names,
            file: sources.files[file].name.clone(),
            line: entry.at.line,
            target: SshConfigPeer {
                place: target.place,
                options: target.options,
            },
            via: target.hops,
            usage,
            unused: unused(target.unused, !target.forward_ports.is_empty()),
        };
        if let Some(id) = saved {
            result.represented.push((id, row));
            continue;
        }
        if code {
            result.code_hosts.push(row);
            continue;
        }
        let source = if file >= files.len() {
            SshConfigSource::System
        } else if file == 0 || counts[&file] <= 1 {
            SshConfigSource::Main
        } else {
            SshConfigSource::Included(labels[file].clone())
        };
        if let Some((_, rows)) = result.groups.iter_mut().find(|(s, _)| *s == source) {
            rows.push(row)
        } else {
            result.groups.push((source, vec![row]))
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Error, json};
    fn file(name: &str, text: &str) -> SshConfigFile {
        SshConfigFile {
            name: name.to_owned(),
            content: text.as_bytes().to_vec(),
        }
    }
    fn read(
        files: &[SshConfigFile],
        system: Vec<SshConfigFile>,
        saved: &[Stored<RestoreHost>],
    ) -> SshConfigDirectory {
        let context = SshConfigContext {
            username: "desk".into(),
            local_user: "desk".into(),
            home: r"C:\Desk".into(),
            system,
            expansion: None,
        };
        ssh_config_directory(files, &context, r"C:\Site\ssh", saved).unwrap()
    }
    fn host<'a>(dir: &'a SshConfigDirectory, name: &str) -> &'a ConfiguredHost {
        dir.groups
            .iter()
            .flat_map(|g| &g.1)
            .find(|h| h.names[0] == name)
            .unwrap()
    }
    fn saved(name: &str, address: &str, network: &str) -> Stored<RestoreHost> {
        Stored::decode(
            json!({"id":name,"label":name,"username":"desk","host":address,"networkId":network}),
            |_, _| unreachable!(),
            || Err(Error::Invalid),
        )
        .unwrap()
    }

    #[test]
    fn desktop_readers_preserve_selected_file_order_and_unresolved_patterns() {
        for (home, system, include) in [
            (r"C:\Desk", r"C:\Site\ssh", r"parts\*.conf"),
            ("/desk", "/etc/ssh", "parts/*.conf"),
        ] {
            let context = SshConfigContext {
                home: home.into(),
                username: "user".into(),
                ..Default::default()
            };
            let files = [
                file("config", &format!("Include {include}\nHost app\n")),
                file("parts/Zulu.conf", "Port 2222"),
                file("parts/alpha.conf", "Port 2223"),
            ];
            let pattern =
                super::super::ssh_config_includes(&files[0].content, home, None).remove(0);
            let read = |selection: Option<Vec<usize>>| {
                let mut matches = super::super::SshConfigMatches::default();
                if let Some(indices) = selection {
                    matches.user.insert(pattern.clone(), indices);
                }
                ssh_config_snapshot(&files, &context, system, &[], Some(&matches)).unwrap()
            };
            let first = read(Some(vec![1, 2]));
            let other = read(Some(vec![2, 1]));
            assert_eq!(host(&first, "app").target.place.port, 2222);
            assert_eq!(host(&other, "app").target.place.port, 2223);
            assert_ne!(first.revision, other.revision);
            assert_eq!(
                host(&read(Some(vec![])), "app").usage,
                SshConfigUse::Evaluated
            );
            for unresolved in [None, Some(vec![0]), Some(vec![3])] {
                assert!(matches!(
                    host(&read(unresolved), "app").usage,
                    SshConfigUse::Blocked(_)
                ));
            }
        }
    }

    #[test]
    fn system_alone_and_explicit_roots() {
        let system = vec![
            file(
                r"C:\Site\ssh\ssh_config",
                "Include defaults/*.conf\nHost sys\n",
            ),
            file(r"C:\Site\ssh\defaults\base.conf", "User ops\nPort 3022\n"),
            file(r"C:\Site\ssh\other.conf", "Host unreachable\n"),
        ];
        let dir = read(&[], system.clone(), &[]);
        assert_eq!(dir.groups.len(), 1);
        assert_eq!(dir.groups[0].0, SshConfigSource::System);
        assert_eq!(dir.groups[0].1.len(), 1);
        let sys = host(&dir, "sys");
        assert_eq!(sys.target.place.username, "ops");
        assert_eq!(sys.target.place.port, 3022);
        assert_eq!(sys.line, 2);
        let user = file(r"C:\Desk\.ssh\config", "Host sys\n  Port 2233\n");
        let dir = read(&[user], system, &[]);
        assert_eq!(host(&dir, "sys").target.place.port, 2233);
        assert_eq!(host(&dir, "sys").target.place.username, "ops");
    }

    #[test]
    fn windows_paths_aliases_and_login_options_are_retained() {
        let paths = [
            file(
                r"C:\Desk\.ssh\config",
                r#"Include profile\*.cfg
Include ~\.ssh\shared
Include "D:\Sources\host file"
"#,
            ),
            file(
                r"C:\Desk\.ssh\PROFILE\10-team.cfg",
                r#"Host west alias
 HostName box
 IdentityFile "~\my keys\first"
 IdentityFile "D:\keys\second"
 UserKnownHostsFile "~\list one" "~\list two"
 StrictHostKeyChecking yes
 IdentitiesOnly yes
Host build other
 HostName different
 IdentityFile %n
"#,
            ),
            file(r"C:\Desk\.ssh\shared", "Host once\n"),
            file(r"D:\Sources\host file", "Host twice\n"),
            file(r"C:\Desk\.ssh\unused", "Host private\n"),
        ];
        let dir = read(&paths, vec![], &[]);
        assert_eq!(dir.missing_includes, 0);
        assert_eq!(dir.groups.len(), 2);
        assert_eq!(dir.groups[0].0, SshConfigSource::Included("team".into()));
        assert_eq!(dir.groups[0].1.len(), 3);
        assert_eq!(dir.groups[1].0, SshConfigSource::Main);
        assert_eq!(dir.groups[1].1.len(), 2);
        let west = host(&dir, "west");
        assert_eq!(west.names, ["west", "alias"]);
        assert_eq!(west.file, paths[1].name);
        assert_eq!(west.line, 1);
        assert_eq!(
            west.target.options["IdentityFile"],
            [r"~\my keys\first", r"D:\keys\second"]
        );
        assert_eq!(
            west.target.options["UserKnownHostsFile"],
            [r"~\list one", r"~\list two"]
        );
        assert_eq!(west.target.options["StrictHostKeyChecking"], ["yes"]);
        assert_eq!(
            host(&dir, "other").target.options["IdentityFile"],
            ["other"]
        );
        let mut changed = paths;
        changed[2].content.extend_from_slice(b" Port 2222\n");
        assert_ne!(read(&changed, vec![], &[]).revision, dir.revision);
    }

    #[test]
    fn uncertain_sources_commands_and_refusals_are_not_direct_routes() {
        let dir = read(
            &[file(
                "config",
                r#"Host conditional
  User person
 Match originalhost conditional exec never
  IdentitiesOnly yes
Host custom
  ProxyCommand arbitrary
Host stop
  RefuseConnection blocked
Host cycle
  ProxyJump cycle
Host absent
  Include not-given
Host agent
  IdentityAgent none
  PreferredAuthentications publickey,password
  CertificateFile one
  CertificateFile two
Host other
  ForwardAgent yes
"#,
            )],
            vec![],
            &[],
        );
        for name in ["conditional", "custom", "agent"] {
            assert!(
                matches!(host(&dir, name).usage, SshConfigUse::Local(_)),
                "{name}"
            )
        }
        for name in ["stop", "cycle", "absent"] {
            assert!(
                matches!(host(&dir, name).usage, SshConfigUse::Blocked(_)),
                "{name}"
            )
        }
        let agent = host(&dir, "agent");
        assert_eq!(agent.target.options["IdentityAgent"], ["none"]);
        assert_eq!(agent.target.options["CertificateFile"], ["one", "two"]);
        assert_eq!(
            agent.target.options["PreferredAuthentications"],
            ["publickey,password"]
        );
        assert_eq!(host(&dir, "other").usage, SshConfigUse::Evaluated);
        assert_eq!(host(&dir, "other").unused, ["ForwardAgent"]);
        assert_eq!(dir.missing_includes, 1);
        let system = read(
            &[],
            vec![file(
                "C:/Site/ssh/ssh_config",
                "Include ~/not-allowed\nHost sys",
            )],
            &[],
        );
        assert!(matches!(
            host(&system, "sys").usage,
            SshConfigUse::Blocked(_)
        ));
    }

    #[test]
    fn unresolved_authentication_cannot_turn_into_a_direct_listing() {
        let dir = read(
            &[file(
                "config",
                r#"Host conditional
 IdentityFile first
Match originalhost conditional exec never
 IdentityFile second
Host cascade
 ProxyCommand none
 ProxyJump gateway
Host server
 ProxyJump gateway
 PKCS11Provider provider
Host gateway
 RefuseConnection disabled
"#,
            )],
            vec![],
            &[],
        );
        assert!(matches!(
            host(&dir, "conditional").usage,
            SshConfigUse::Local(_)
        ));
        let plain = host(&dir, "cascade");
        assert!(plain.via.is_empty() && !plain.target.options.contains_key("ProxyJump"));
        assert!(matches!(
            host(&dir, "server").usage,
            SshConfigUse::Blocked(_)
        ));
    }

    #[test]
    fn a_saved_jump_matches_only_with_the_same_endpoint() {
        let config = file(
            "config",
            "Host service\n HostName inside\n ProxyJump gateway\nHost gateway\n HostName via\n",
        );
        let mut route = saved("service", "inside", "");
        route.record.jump_host_id = "gateway".to_owned();
        let same = read(
            std::slice::from_ref(&config),
            vec![],
            &[route.clone(), saved("gateway", "via", "")],
        );
        assert_eq!(same.represented.len(), 2);
        let other = read(
            &[config],
            vec![],
            &[route, saved("gateway", "different", "")],
        );
        assert!(other.represented.is_empty());
        assert_eq!(host(&other, "service").via[0].1.place.address, "via");
    }

    #[test]
    fn saved_hosts_only_represent_one_matching_route() {
        let dir = read(
            &[file(
                "config",
                r#"Host first
 HostName box
Host preferred
 HostName box
Host same
 HostName elsewhere
Host through
 HostName box
 ProxyJump hop
Host hop
 IdentityFile first-key
 IdentityFile second-key
Host private
 HostName net
Host git
 User git
"#,
            )],
            vec![],
            &[
                saved("preferred", "BOX.", ""),
                saved("same", "different", ""),
                saved("net", "net", "network"),
            ],
        );
        assert_eq!(dir.represented.len(), 1);
        assert_eq!(dir.represented[0].0, "preferred");
        assert_eq!(dir.represented[0].1.names, ["preferred"]);
        assert_eq!(host(&dir, "first").target.place.address, "box");
        assert_eq!(host(&dir, "same").target.place.address, "elsewhere");
        assert_eq!(host(&dir, "private").target.place.address, "net");
        let through = host(&dir, "through");
        assert_eq!(
            through.via[0].1.options["IdentityFile"],
            ["first-key", "second-key"]
        );
        assert_eq!(through.usage, SshConfigUse::Evaluated);
        assert_eq!(dir.code_hosts.len(), 1);
    }

    #[test]
    fn one_jump_host_is_opened_with_settings_of_its_own() {
        let dir = read(
            &[file(
                "config",
                r#"Host app
 HostName inside
 Port 2201
 User deploy
 IdentityFile app-key
 HostKeyAlias app-name
 ProxyJump gw
Host named
 ProxyJump ops@gw:2202
Host old
 ProxyCommand ssh -W %h:%p gw
Host older
 ProxyCommand ssh gw nc %h %p
Host gw
 HostName outside
Match user desk
 IdentityFile gw-key
Match user ops
 StrictHostKeyChecking yes
Match user deploy
 IdentitiesOnly yes
Match sessiontype none
 UserKnownHostsFile relayed
Match originalhost gw
 Port 2203
Match final host outside
 GlobalKnownHostsFile none
"#,
            )],
            vec![],
            &[],
        );
        let option = |peer: &SshConfigPeer, name| peer.options.get(name).cloned();
        for (name, user, port, keys) in [
            ("app", "desk", 2203, Some(vec!["gw-key".to_owned()])),
            ("named", "ops", 2202, None),
            ("old", "desk", 2203, Some(vec!["gw-key".to_owned()])),
        ] {
            let row = host(&dir, name);
            assert_eq!(row.usage, SshConfigUse::Evaluated, "{name}");
            let [(_, gw)] = row.via.as_slice() else {
                panic!("{name}")
            };
            let place = &gw.place;
            assert_eq!(
                (&*place.address, &*place.username, place.port),
                ("outside", user, port),
                "{name}"
            );
            assert_eq!(option(gw, "IdentityFile"), keys, "{name}");
            assert_eq!(option(gw, "HostKeyAlias"), None);
            assert_eq!(option(gw, "IdentitiesOnly"), None);
            let strict = option(gw, "StrictHostKeyChecking");
            assert_eq!(strict.is_some(), user == "ops", "{name}");
            // ssh only opens a connection there, and no shell.
            assert_eq!(option(gw, "UserKnownHostsFile").unwrap(), ["relayed"]);
            assert_eq!(option(gw, "GlobalKnownHostsFile").unwrap(), ["none"]);
        }
        let app = &host(&dir, "app").target;
        assert_eq!(app.place.port, 2201);
        assert_eq!(option(app, "IdentityFile").unwrap(), ["app-key"]);
        assert_eq!(option(app, "HostKeyAlias").unwrap(), ["app-name"]);
        assert!(option(app, "UserKnownHostsFile").is_none());
        // There ssh runs a command.
        let older = &host(&dir, "older").via[0].1;
        assert!(option(older, "UserKnownHostsFile").is_none());
    }

    #[test]
    fn tokens_are_replaced_where_ssh_replaces_them() {
        let known = "UserKnownHostsFile";
        let app = |lines: &str| {
            let text = format!("Host app\n HostName inside\n User u\n {lines}\n");
            let mut dir = read(&[file("config", &text)], vec![], &[]);
            dir.groups[0].1.remove(0)
        };
        for (lines, path) in [
            // Only the name of the last jump host, as written.
            ("ProxyJump ops@gw:2200", "k-gw"),
            ("ProxyJump ssh://ops@gw:2200", "k-gw"),
            ("ProxyJump ops@[::1]:22", "k-::1"),
            ("ProxyJump a,ops@gw", "k-gw"),
            ("ProxyJump gw-%p", "k-gw-%p"),
            ("ProxyJump none", "k-"),
            ("ProxyCommand ssh -W %h:%p gw", "k-"),
            ("Port 22", "k-"),
        ] {
            let row = app(&format!("{lines}\n UserKnownHostsFile k-%j"));
            assert_eq!(row.target.options[known], [path], "{lines}");
        }
        for (lines, path) in [
            ("HostKeyAlias a", "k-a"),
            ("HostKeyAlias a-%h", "k-a-%h"),
            ("Port 22", "k-app"),
        ] {
            let row = app(&format!("{lines}\n UserKnownHostsFile k-%k"));
            assert_eq!(row.target.options[known], [path], "{lines}");
        }
        // An alias and the files of the system are taken as they are. Such names are left to ssh.
        for (name, value) in [
            ("HostKeyAlias", "a-%h"),
            ("HostKeyAlias", "a%%b"),
            ("GlobalKnownHostsFile", "/etc/ssh/k-%h"),
        ] {
            let row = app(&format!("{name} {value}"));
            assert_eq!(row.target.options[name], [value]);
            let reason = SshConfigReason::Setting { name: name.into() };
            let problem = SshConfigProblem {
                jump: String::new(),
                reason,
            };
            assert_eq!(row.usage, SshConfigUse::Local(problem), "{name} {value}");
        }
        // One value only, unless it is quoted.
        assert_ne!(app("HostKeyAlias a b").usage, SshConfigUse::Evaluated);
        let quoted = app("HostKeyAlias \"a b\"");
        assert_eq!(quoted.target.options["HostKeyAlias"], ["a b"]);
        assert_eq!(quoted.usage, SshConfigUse::Evaluated);
    }

    #[test]
    fn a_way_that_is_not_certain_or_too_long_is_not_opened() {
        let setting = |jump: &str, name: &str| {
            SshConfigUse::Local(SshConfigProblem {
                jump: jump.into(),
                reason: SshConfigReason::Setting { name: name.into() },
            })
        };
        let chain = |count| {
            SshConfigUse::Local(SshConfigProblem {
                jump: String::new(),
                reason: SshConfigReason::JumpChain { count },
            })
        };
        let looped = || {
            SshConfigUse::Blocked(SshConfigProblem {
                jump: String::new(),
                reason: SshConfigReason::JumpLoop,
            })
        };
        for (text, expected) in [
            // More than one, by either way to say so.
            (" ProxyJump gw,b\nHost gw\n", chain(2)),
            (" ProxyJump gw\nHost gw\n ProxyJump b\n", chain(2)),
            (
                " ProxyJump gw\nHost gw\n ProxyCommand ssh -W %h:%p b\n",
                chain(2),
            ),
            (
                " ProxyCommand ssh -W %h:%p gw\nHost gw\n ProxyJump b,c\n",
                chain(3),
            ),
            // Names that lead to each other or to themselves.
            (" ProxyJump gw\nHost gw\n ProxyJump app\n", looped()),
            (" ProxyJump gw\nHost *\n ProxyJump gw\n", looped()),
            (" ProxyJump app\n", looped()),
            (" HostName gw\n ProxyJump gw\n", looped()),
            (
                " ProxyCommand ssh gw nc %h %p\nHost gw\n ProxyCommand ssh app nc %h %p\n",
                looped(),
            ),
            // What the jump host would need.
            (
                " ProxyJump gw\nHost gw\n ProxyCommand other %h\n",
                setting("gw", "ProxyCommand"),
            ),
            (
                " ProxyJump me@gw\nHost gw\n CertificateFile c\n",
                setting("gw", "CertificateFile"),
            ),
            (
                " ProxyJump me@gw\nHost gw\n PreferredAuthentications password\n",
                setting("me@gw", "PreferredAuthentications"),
            ),
            // A condition that only holds for one of the two, and one nobody can tell.
            (
                " ProxyJump gw\nHost gw\nMatch originalhost gw exec x\n Port 2\n",
                setting("gw", "Match exec"),
            ),
            (
                " ProxyCommand ssh gw nc %h %p\nMatch command nc*\n User u\n",
                setting("gw", "Match command"),
            ),
            // A name that the shell or ssh changes.
            (" ProxyJump $GW\n", setting("", "ProxyJump")),
            (" ProxyJump a\\b@gw\n", setting("", "ProxyJump")),
            (" ProxyJump gw-%k\n", setting("", "ProxyJump")),
        ] {
            let dir = read(&[file("config", &format!("Host app\n{text}"))], vec![], &[]);
            assert!(
                host(&dir, "app").usage == expected,
                "{text}: {:?}",
                host(&dir, "app").usage
            );
        }
        // The same condition can be certain for one and not matter for the other.
        let text = "Host app\n ProxyJump gw\nMatch !originalhost app,gw exec x\n Port 2\n";
        let dir = read(&[file("config", text)], vec![], &[]);
        assert_eq!(host(&dir, "app").usage, SshConfigUse::Evaluated);
    }

    #[test]
    fn a_refusing_jump_cannot_be_delegated_by_its_proxy_command() {
        let files = [file(
            "config",
            "Host app\n ProxyJump gw\nHost gw\n RefuseConnection blocked\n ProxyCommand custom",
        )];
        let dir = read(&files, vec![], &[]);
        let app = host(&dir, "app");
        assert!(matches!(&app.usage,SshConfigUse::Blocked(SshConfigProblem{
            jump, reason:SshConfigReason::Refused{..}
        }) if jump=="gw"));
    }

    #[test]
    fn the_same_unknown_condition_name_does_not_prove_equal_identities() {
        let files = [file(
            "config",
            "Host a b\n HostName box\nMatch originalhost a exec first\n IdentityFile key-a\nMatch originalhost b exec second\n IdentityFile key-b",
        )];
        let dir = read(&files, vec![], &[]);
        assert_eq!(host(&dir, "a").names, ["a"]);
        assert_eq!(host(&dir, "b").names, ["b"]);
    }

    /// ssh goes by the file it started from, wherever the ones are that this includes.
    #[test]
    fn a_file_of_the_system_that_the_user_includes_speaks_for_the_user() {
        let corp = r"C:\Site\ssh\corp.conf";
        let system = [
            file(r"C:\Site\ssh\ssh_config", "Include corp.conf\n"),
            file(corp, "GSSAPIAuthentication yes\nCiphers aes256-ctr\n"),
        ];
        let read = |text: String| read(&[file("config", &text)], system.to_vec(), &[]);
        let included = read(format!("Host app\n Include {corp}\nHost other\n"));
        let app = host(&included, "app");
        assert!(matches!(&app.usage, SshConfigUse::Local(p)
            if p.reason == SshConfigReason::Setting { name: "GSSAPIAuthentication".into() }));
        assert_eq!(app.unused, ["Ciphers"]);
        let other = host(&included, "other");
        assert_eq!(other.usage, SshConfigUse::Evaluated);
        assert!(other.unused.is_empty());
        // The first one counts, also across files.
        let dir = read(format!(
            "Host app\n GSSAPIAuthentication no\n Include {corp}\n"
        ));
        assert_eq!(host(&dir, "app").usage, SshConfigUse::Evaluated);
        let dir = read(format!(
            "Host app\n Include {corp}\n GSSAPIAuthentication no\n"
        ));
        assert!(matches!(host(&dir, "app").usage, SshConfigUse::Local(_)));
    }

    /// Whoever wrote such a name is told why it can't be used.
    #[test]
    fn a_name_whose_address_is_not_known_for_certain_is_listed_with_the_reason() {
        let local = |name: &str| {
            SshConfigUse::Local(SshConfigProblem {
                jump: String::new(),
                reason: SshConfigReason::Setting { name: name.into() },
            })
        };
        let block = " HostName 10.0.0.9\n";
        for (text, usage) in [
            (
                format!("Match originalhost prod/db exec check\n{block}"),
                Some(local("Match exec")),
            ),
            (
                format!("Match originalhost prod/db localnetwork 10.0.0.0/8\n{block}"),
                Some(local("Match localnetwork")),
            ),
            ("Host prod/db\n HostName a b\n".into(), None),
            ("Host prod/db\n Include not-given\n".into(), None),
        ] {
            // A setting that says nothing of the address is no reason to list the other one.
            let text = format!(
                "{text}Host prod/db .box\n User me\nMatch exec check\n IdentitiesOnly yes\n"
            );
            let dir = read(&[file("config", &text)], vec![], &[]);
            let rows: Vec<_> = dir.groups.iter().flat_map(|g| &g.1).collect();
            assert_eq!(rows.len(), 1, "{text}");
            assert_eq!(rows[0].names, ["prod/db"]);
            match usage {
                Some(usage) => assert_eq!(rows[0].usage, usage, "{text}"),
                None => assert!(matches!(rows[0].usage, SshConfigUse::Blocked(_)), "{text}"),
            }
        }
    }

    #[test]
    fn a_name_that_cannot_be_a_host_needs_an_address() {
        let vendor = "Host .box machine/.box\n ProxyCommand proxy %p\n";
        let user = r#"
Host prod/db .lab
  HostName 10.0.0.9
Host self/ref .Self
  HostName %h
Host .alone one/alone plain a.b
  ProxyCommand other
Host over
  ProxyJump gw
Host gw .gw
"#;
        for system in ["", vendor, "Match final all\n SendEnv LANG\n"] {
            let files = [file("config", &format!("{user}{vendor}"))];
            let system = vec![file(r"C:\Site\ssh\ssh_config", system)];
            let dir = read(&files, system.clone(), &[]);
            let names = |dir: &SshConfigDirectory| {
                let rows = dir.groups.iter().flat_map(|g| &g.1);
                rows.flat_map(|row| row.names.clone()).collect::<Vec<_>>()
            };
            assert_eq!(
                names(&dir),
                ["prod/db", ".lab", "plain", "a.b", "over", "gw"]
            );
            assert_eq!(host(&dir, "prod/db").target.place.address, "10.0.0.9");
            assert_eq!(host(&dir, "over").usage, SshConfigUse::Evaluated);
            assert!(names(&read(&[], system, &[])).is_empty());
        }
    }

    /// The other ways to log in are the same with and without a ticket.
    #[test]
    fn kerberos_only_counts_where_the_user_asks_for_it() {
        let user = |text: &str| vec![file("config", text)];
        let system = |text: &str| vec![file(r"C:\Site\ssh\ssh_config", text)];
        let asked = SshConfigReason::Setting {
            name: "GSSAPIAuthentication".into(),
        };
        let local = |jump: &str| {
            SshConfigUse::Local(SshConfigProblem {
                jump: jump.into(),
                reason: asked.clone(),
            })
        };
        let files = user(
            "Host box\nHost off\n GSSAPIAuthentication no\nHost own\n GSSAPIAuthentication yes\n\
             Host far\n ProxyJump box\nHost behind\n ProxyJump own\n",
        );
        for text in [
            "",
            "Host *\n SendEnv LANG\n GSSAPIAuthentication yes\n GSSAPIDelegateCredentials yes\n",
            "Match final all\n GSSAPIAuthentication yes\n",
            // Whether this applies is not known here, and does not matter.
            "Match exec check\n GSSAPIAuthentication yes\n",
        ] {
            let dir = read(&files, system(text), &[]);
            for name in ["box", "off", "far"] {
                let host = host(&dir, name);
                assert_eq!(host.usage, SshConfigUse::Evaluated, "{name}: {text}");
                assert!(host.unused.is_empty(), "{name}: {text}");
            }
            assert_eq!(host(&dir, "own").usage, local(""), "{text}");
            assert_eq!(host(&dir, "behind").usage, local("own"), "{text}");
        }
        // Other rules of the system are as good as those of the user.
        let refused = system("Match final all\n HostbasedAuthentication yes\n");
        let dir = read(&files, refused, &[]);
        assert!(matches!(host(&dir, "box").usage, SshConfigUse::Local(_)));
        // What the user says for all hosts does count, also where the system says it, too.
        let all = user("Host box\nMatch all\n GSSAPIAuthentication yes\n");
        let dir = read(&all, system("GSSAPIAuthentication yes\n"), &[]);
        assert_eq!(host(&dir, "box").usage, local(""));
    }

    #[test]
    fn ignore_unknown_must_already_apply_to_this_source() {
        let dir = read(
            &[file("config", "IgnoreUnknown Fut*\nFuture yes\nHost a")],
            vec![],
            &[],
        );
        assert_eq!(host(&dir, "a").usage, SshConfigUse::Evaluated);
        assert!(dir.skipped.is_empty());
        let files = [
            file(
                "config",
                "Host a\nFuture yes\nIgnoreUnknown Fut*\nHost b\nFuture yes",
            ),
            file("unused", "IgnoreUnknown Fut*"),
        ];
        let dir = read(&files, vec![], &[]);
        assert!(matches!(host(&dir, "a").usage, SshConfigUse::Blocked(_)));
        assert!(matches!(host(&dir, "b").usage, SshConfigUse::Blocked(_)));
        assert_eq!(dir.skipped[0].lines, [2, 5]);
        let dir = read(
            &[file(
                "config",
                "Host a\n IgnoreUnknown Fut*\nHost *\n Future yes\nHost b",
            )],
            vec![],
            &[],
        );
        assert_eq!(host(&dir, "a").usage, SshConfigUse::Evaluated);
        assert!(matches!(host(&dir, "b").usage, SshConfigUse::Blocked(_)));
        assert_eq!(dir.skipped[0].lines, [4]);
    }

    #[test]
    fn explicit_current_directory_does_not_hide_an_include() {
        let files = [
            file(
                r"C:\Desk\.ssh\config",
                "Include .\\profile\\*.cfg\nHost app",
            ),
            file(r"C:\Desk\.ssh\profile\.\a.cfg", "User deploy"),
        ];
        let dir = read(&files, vec![], &[]);
        assert_eq!(host(&dir, "app").target.place.username, "deploy");
        assert_eq!(dir.missing_includes, 0);
        let files = [
            file("config", "Include link/../known\nHost app"),
            file(r"C:\Desk\.ssh\known", "User deploy"),
        ];
        assert_eq!(read(&files, vec![], &[]).missing_includes, 1);
    }

    #[test]
    fn a_forward_the_import_can_store_is_still_unused_in_the_directory() {
        let files = [file(
            "config",
            "Host app\n LocalForward 8080 localhost:8080",
        )];
        let dir = read(&files, vec![], &[]);
        assert_eq!(host(&dir, "app").unused, ["LocalForward"]);
    }
}
