// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A card is a reference into a read-only snapshot, not a saved record.
use super::*;
use crate::config::{Approved, Changes, Roots, Snapshot};
use moke_domain::{
    ConfiguredHost, RouteAuth, RouteEndpoint, RouteHost, SshConfigPeer, SshConfigReason,
    SshConfigSource, SshConfigUse,
};
use moke_ssh::{Agent, known_hosts::KnownHosts, local::Identities};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, time::Duration};

use crate::catalog::config::{self as source, Authorization, ConfigHop, Pending, Resolved};
#[cfg(test)]
use std::sync::Weak;

type Groups = std::collections::HashMap<String, (String, RouteHost)>;

struct Permission {
    profile: Option<PathBuf>,
    revision: String,
    access: std::sync::Mutex<Option<Access>>,
    missing: [Vec<String>; 2],
}

struct Access {
    changes: Arc<Changes>,
    /// The files of each hop by themselves, so that none is read for the other one.
    host: Arc<Approved>,
    jump: Option<Arc<Approved>>,
}

impl Access {
    fn valid(&self) -> bool {
        self.changes.valid()
            && self.host.valid()
            && self.jump.as_ref().is_none_or(|files| files.valid())
    }
}

impl Authorization for Permission {
    fn missing_keys(&self, jump: bool) -> &[String] {
        &self.missing[usize::from(jump)]
    }

    fn login_text(&self, chinese: bool) -> moke_ssh::local::LoginText {
        if chinese {
            moke_ssh::local::LoginText {
                password: "密码：",
                passphrase: "私钥口令",
                wrong_passphrase: "私钥口令错误。",
                denied: "认证失败，请重试。",
            }
        } else {
            Default::default()
        }
    }

    /// No callbacks at the commit point, and no file is read. On macOS and Linux a few names are
    /// looked up again after something happened in a folder on the way to one.
    fn valid(&self) -> bool {
        self.access
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(Access::valid)
    }

    /// The host card can outlive authentication. Drop its watches and
    /// revoke file access even if a session or the port still owns the card.
    fn finish(&self) {
        let access = self.access.lock().unwrap().take();
        drop(access);
    }

    /// A file for logging in to one of the hops. Called on the SSH file worker, never on the
    /// control thread.
    fn open_file(&self, jump: bool, path: &std::path::Path) -> std::io::Result<std::fs::File> {
        if !self.valid() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        let permit = {
            let access = self.access.lock().unwrap();
            let hop = access.as_ref().and_then(|a| match jump {
                true => a.jump.as_ref(),
                false => Some(&a.host),
            });
            hop.cloned().ok_or(std::io::ErrorKind::PermissionDenied)?
        };
        let file = permit.open(path)?;
        if !self.valid() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Ok(file)
    }

    fn recheck<'a>(&'a self, host: &'a ConfigHop, jump: Option<&'a ConfigHop>) -> Pending<'a, ()> {
        Box::pin(async move {
            if !self.valid() {
                return Err("conflict");
            }
            let (snapshot, directory) = scan(self.profile.clone(), vec![], None).await?;
            verify_paths(snapshot.roots, host, jump).await?;
            if !self.valid() || directory.revision != self.revision {
                return Err("conflict");
            }
            Ok(())
        })
    }
}

pub(super) struct Source {
    profile: Option<PathBuf>,
    listing: Mutex<Listing>,
    #[cfg(test)]
    pub(super) watches: std::sync::Mutex<Option<(Weak<Changes>, Weak<Approved>)>>,
}

#[derive(Default)]
struct Listing {
    files: usize,
    watcher: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Some(task) = self.listing.get_mut().watcher.take() {
            task.abort()
        }
    }
}

/// The files of the host and of its jump host.
async fn verify_paths(
    roots: Roots,
    host: &ConfigHop,
    jump: Option<&ConfigHop>,
) -> Result<(Arc<Approved>, Option<Arc<Approved>>, [Vec<String>; 2])> {
    static SLOTS: Semaphore = Semaphore::const_new(READS);
    let files = |hop: &ConfigHop| (hop.identities.clone(), hop.known_hosts.clone());
    let (host, jump) = (files(host), jump.map(files));
    reading(&SLOTS, move || {
        let mut missing = [Vec::new(), Vec::new()];
        let check = |(keys, known): (Identities, KnownHosts), absent: &mut Vec<String>| {
            roots.credentials(&keys, &known, absent)
        };
        let host = check(host, &mut missing[0])?;
        let jump = jump.map(|hop| check(hop, &mut missing[1])).transpose()?;
        Ok((host, jump, missing))
    })
    .await
}

/// How many reads of a kind run at a time. Tests run side by side in one process.
pub(super) const READS: usize = if cfg!(test) { 64 } else { 4 };
/// The slots for the user's own configuration.
pub(super) static CONFIGURATION: Semaphore = Semaphore::const_new(READS);

/// Reads files away from the control thread, for as long as a disk may take. A read that does not
/// come back keeps its slot, so files that can be anywhere have slots of their own.
pub(super) async fn reading<T: Send + 'static>(
    slots: &'static Semaphore,
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let slot = slots.try_acquire().map_err(|_| "busy")?;
    let job = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        work()
    });
    tokio::time::timeout(Duration::from_secs(5), job)
        .await
        .map_err(|_| "busy")?
        .map_err(|_| "read")?
}

async fn scan(
    profile: Option<PathBuf>,
    mut saved: Vec<Stored<RestoreHost>>,
    observe: Option<tokio::sync::oneshot::Sender<Arc<Changes>>>,
) -> Result<(Snapshot, SshConfigDirectory)> {
    let (mut snapshot, directory, needs_client) = reading(&CONFIGURATION, move || {
        let snapshot = match observe {
            Some(tx) => Snapshot::for_listing(profile, |changes| {
                let _ = tx.send(changes);
            })?,
            None => Snapshot::read(profile, |_| {})?,
        };
        // The incomplete route cannot identify an equivalent saved host.
        if snapshot.system_failure.is_some() {
            saved.clear();
        }
        // A record this client cannot use cannot stand in for a configuration card.
        saved.retain(|h| source::represents(&h.record));
        let directory = moke_domain::ssh_config_snapshot(
            &snapshot.files,
            &snapshot.context,
            snapshot.roots.system.to_str().ok_or("unsupported")?,
            &saved,
            Some(&snapshot.matches),
        )
        .map_err(|_| "too_large")?;
        let needs_client = snapshot.system_failure.is_none()
            && directory
                .groups
                .iter()
                .flat_map(|(_, rows)| rows)
                .chain(&directory.code_hosts)
                .chain(directory.represented.iter().map(|(_, row)| row))
                .any(|row| match row.usage {
                    SshConfigUse::Local(_) => true,
                    SshConfigUse::Evaluated => settings(&snapshot.roots, row).is_err(),
                    SshConfigUse::Blocked(_) => false,
                });
        Ok((snapshot, directory, needs_client))
    })
    .await?;
    if needs_client {
        let roots = snapshot.roots.clone();
        snapshot.ssh = reading(&CONFIGURATION, move || Ok(system_ssh::discover(&roots))).await?;
    }
    if !snapshot.changes.valid() {
        return Err("busy");
    }
    Ok((snapshot, directory))
}

impl Source {
    pub(super) fn profile(&self) -> Option<PathBuf> {
        self.profile.clone()
    }
    pub(super) fn isolated(&self) -> bool {
        self.profile.is_some()
    }
    pub(super) fn new(profile: Option<PathBuf>) -> Self {
        Self {
            profile,
            listing: Mutex::new(Listing::default()),
            #[cfg(test)]
            watches: Default::default(),
        }
    }
}

impl source::Source for Source {
    fn list<'a>(
        &'a self,
        saved: Vec<Stored<RestoreHost>>,
        out: &'a mut Value,
        catalog: source::Listing<'a>,
    ) -> Pending<'a, ()> {
        Box::pin(async move {
            let mut listing = self.listing.lock().await;
            // An editor may replace a file in two steps. Keep the previous display
            // while repeating the entire read once, never an authorization.
            let (tx, mut observed) = tokio::sync::oneshot::channel();
            let mut read = scan(self.profile.clone(), saved.clone(), Some(tx)).await;
            let retry = match &read {
                Err("busy" | "read") => true,
                Ok((snapshot, _)) => {
                    snapshot.files.len() + snapshot.context.system.len() < listing.files
                }
                _ => false,
            };
            if retry {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let (tx, rx) = tokio::sync::oneshot::channel();
                observed = rx;
                read = scan(self.profile.clone(), saved, Some(tx)).await;
            }
            if let Some(old) = listing.watcher.take() {
                old.abort()
            }
            let sender = catalog.changes();
            let changes = observed.try_recv().ok();
            listing.watcher = Some(tokio::spawn(async move {
                let Some(changes) = changes else { return };
                while changes.valid() {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
                sender.send_modify(|n| *n = n.wrapping_add(1));
            }));
            let (snapshot, directory) = read?;
            listing.files = snapshot.files.len() + snapshot.context.system.len();
            let mut groups = Groups::new();
            let mut items = vec![];
            let mut behind = vec![];
            for (id, row) in &directory.represented {
                if let Some(host) = out["hosts"]
                    .as_array_mut()
                    .and_then(|v| v.iter_mut().find(|h| h["id"] == *id))
                {
                    host["aliases"] = json!(row.names);
                }
                // Sessions opened from the entry before are still known by it, also after a restart.
                behind.push(describe(
                    &snapshot,
                    &directory.revision,
                    row,
                    &SshConfigSource::Main,
                    true,
                    &mut groups,
                )?);
            }
            out["represented"] = behind.len().into();
            out["representedEntries"] = behind.into();
            for (group, rows) in &directory.groups {
                for row in rows {
                    items.push(describe(
                        &snapshot,
                        &directory.revision,
                        row,
                        group,
                        false,
                        &mut groups,
                    )?)
                }
            }
            for row in &directory.code_hosts {
                items.push(describe(
                    &snapshot,
                    &directory.revision,
                    row,
                    &SshConfigSource::Main,
                    true,
                    &mut groups,
                )?)
            }
            if out["hosts"].as_array().is_some_and(|saved| {
                saved
                    .iter()
                    .any(|v| v["id"].as_str().is_some_and(|id| groups.contains_key(id)))
            }) {
                return Err("conflict");
            }
            if snapshot.system_failure.is_some() {
                groups.clear();
                if items.is_empty() {
                    out["configError"] = "read".into();
                }
            }
            if snapshot.ssh.is_none() && snapshot.system_failure.is_none() {
                for card in items.iter_mut().filter(|c| c["mode"] == "local") {
                    card["localSshNotice"] =
                        system_ssh::explain(card, catalog.chinese(), false).into();
                }
            }
            out["config"] = Value::Array(items);
            out["missingIncludes"] = directory.missing_includes.into();
            out["skipped"] = directory
                .skipped
                .iter()
                .map(|item| item.lines.len())
                .sum::<usize>()
                .into();
            let routes = snapshot.system_failure.is_none().then(|| {
                let entries = out["config"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|card| (card, None));
                let imported = out["representedEntries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .zip(&directory.represented)
                    .map(|(card, (saved, _))| (card, Some(saved.clone())));
                entries
                    .chain(imported)
                    .filter_map(|(card, represented_by)| {
                        Some((
                            card["id"].as_str()?.to_owned(),
                            source::EntryRoute::from_card(card, represented_by).ok()?,
                        ))
                    })
                    .collect()
            });
            catalog.publish(groups, routes);
            Ok(())
        })
    }

    fn resolve<'a>(
        &'a self,
        saved: Vec<Stored<RestoreHost>>,
        reference: &'a Value,
    ) -> Pending<'a, Resolved> {
        Box::pin(async move {
            let id = reference["id"].as_str().ok_or("invalid")?;
            if saved.iter().any(|h| h.record.id == id) {
                return Err("conflict");
            }
            let (snapshot, directory) = scan(self.profile.clone(), saved, None).await?;
            let (card, row) = select_card(&snapshot, &directory, reference)?;
            let target = way(id, row);
            if card["localSsh"] == true {
                let client = system_ssh::login(snapshot, &card)?;
                return Ok((card, target, client));
            }
            let (host, jump) = settings(&snapshot.roots, row).map_err(|_| "unsupported")?;
            let (host_files, jump_files, missing) =
                verify_paths(snapshot.roots, &host, jump.as_ref()).await?;
            let access = Access {
                changes: snapshot.changes,
                host: host_files,
                jump: jump_files,
            };
            if !access.valid() {
                return Err("conflict");
            }
            #[cfg(test)]
            {
                *self.watches.lock().unwrap() = Some((
                    Arc::downgrade(&access.changes),
                    Arc::downgrade(&access.host),
                ));
            }
            let permission = Permission {
                profile: self.profile.clone(),
                revision: directory.revision,
                missing,
                access: std::sync::Mutex::new(Some(access)),
            };
            Ok((card, target, ConfigLogin::new(host, jump, permission)))
        })
    }
}

// Never use the caller's displayed options, executable, path or alias.
fn select_card<'a>(
    snapshot: &Snapshot,
    directory: &'a SshConfigDirectory,
    reference: &Value,
) -> Result<(Value, &'a ConfiguredHost)> {
    let id = reference["id"].as_str().ok_or("invalid")?;
    let rows = directory
        .groups
        .iter()
        .flat_map(|(group, rows)| rows.iter().map(move |row| (row, group, false)))
        .chain(
            directory
                .code_hosts
                .iter()
                .chain(directory.represented.iter().map(|(_, row)| row))
                .map(|row| (row, &SshConfigSource::Main, true)),
        );
    let mut matched = rows.filter(|(row, _, _)| identity(row) == id);
    let (row, group, hidden) = matched.next().ok_or("conflict")?;
    if matched.next().is_some() {
        return Err("conflict");
    }
    let card = describe(
        snapshot,
        &directory.revision,
        row,
        group,
        hidden,
        &mut Groups::new(),
    )?;
    source::EntryRoute::from_card(&card, None)?.check(reference)?;
    Ok((card, row))
}

fn hash(value: Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string()))
}
fn identity(row: &ConfiguredHost) -> String {
    let token = hash(json!([
        if row.file.starts_with('/') {
            row.file.clone()
        } else {
            row.file.replace('\\', "/").to_ascii_lowercase()
        },
        row.names[0]
    ]));
    format!("config-{token}")
}

/// Where an entry leads, and the jump host on the way. The same name can be another place for
/// another entry, so a jump host is only known by the entry that uses it.
fn way(id: &str, row: &ConfiguredHost) -> EffectiveTarget {
    let route = |id: String, peer: &SshConfigPeer, jump_id: String| RouteHost {
        id,
        endpoint: RouteEndpoint {
            address: peer.place.address.clone(),
            port: peer.place.port,
            username: peer.place.username.clone(),
        },
        telnet: false,
        use_mosh: false,
        auth: RouteAuth::Password,
        jump_id,
        network_id: String::new(),
    };
    let jump = row.via.first().map(|(_, peer)| {
        let id = format!("{id}-jump");
        route(id, peer, String::new())
    });
    let jump_id = jump.as_ref().map_or_else(String::new, |j| j.id.clone());
    EffectiveTarget {
        host: route(id.into(), &row.target, jump_id),
        jump,
        network: None,
    }
}

/// What each hop goes by, or the jump host and the setting that cannot be carried out here.
fn settings<'a>(
    roots: &Roots,
    row: &'a ConfiguredHost,
) -> std::result::Result<(ConfigHop, Option<ConfigHop>), (&'a str, &'static str)> {
    let host = config_hop(roots, &row.target).map_err(|key| ("", key))?;
    let jump = match row.via.as_slice() {
        [] => None,
        [(name, peer)] => Some(config_hop(roots, peer).map_err(|key| (name.as_str(), key))?),
        _ => return Err(("", "JumpChain")),
    };
    Ok((host, jump))
}

fn describe(
    snapshot: &Snapshot,
    revision: &str,
    row: &ConfiguredHost,
    group: &SshConfigSource,
    hidden: bool,
    groups: &mut Groups,
) -> Result<Value> {
    let id = identity(row);
    let name = &row.names[0];
    let target = way(&id, row);
    let jump = target.jump.zip(row.via.first());
    if let Some((jump, (name, _))) = &jump {
        groups.insert(jump.id.clone(), (name.clone(), jump.clone()));
    }
    let entry = (name.clone(), target.host);
    if groups.insert(id.clone(), entry).is_some() {
        return Err("conflict");
    }
    let p = &row.target.place;
    let peer = |node: &SshConfigPeer| {
        json!([
            node.place.address,
            node.place.port,
            node.place.username,
            node.options
        ])
    };
    let hops = row.via.iter().map(|(_, p)| peer(p)).collect::<Vec<_>>();
    // A display-only route must stay distinct even if the system file
    // disappears before a client tries to resolve an old reference.
    let route = match &snapshot.system_failure {
        Some(path) => hash(json!(["systemConfigUnreadable", id, path])),
        None => hash(json!([peer(&row.target), hops])),
    };
    let revision = hash(json!([revision, id, route]));
    let reason = |p: &moke_domain::SshConfigProblem| match &p.reason {
        SshConfigReason::Setting { name } | SshConfigReason::Line { name, .. } => name.clone(),
        SshConfigReason::JumpChain { .. } => "JumpChain".into(),
        SshConfigReason::JumpLoop => "JumpLoop".into(),
        SshConfigReason::Refused { .. } => "RefuseConnection".into(),
    };
    let (mode, why, at) = match &row.usage {
        _ if snapshot.system_failure.is_some() => ("local", "systemConfigUnreadable".into(), ""),
        SshConfigUse::Blocked(p) => ("blocked", reason(p), p.jump.as_str()),
        SshConfigUse::Local(p) => ("local", reason(p), p.jump.as_str()),
        SshConfigUse::Evaluated => match settings(&snapshot.roots, row) {
            Ok(_) => ("native", String::new(), ""),
            Err((jump, key)) => ("local", key.to_owned(), jump),
        },
    };
    let system = matches!(group, SshConfigSource::System);
    let file = snapshot.roots.display(&row.file);
    // Its heading is the path of its file, whatever else is listed. The apps name the system's.
    let heading = if system { "" } else { file.as_str() };
    let mut card = json!({"source":"config","id":id,"revision":revision,"name":name,"group":heading,
        "address":p.address,"port":p.port,"user":p.username,
        "file":file,"line":row.line,"aliases":row.names[1..],
        "mode":mode,"reason":why,"unused":row.unused,"route":route,
        "system":system,"hidden":hidden});
    if let Some(path) = &snapshot.system_failure {
        card["reasonFile"] = path.as_str().into();
    } else if mode == "local" && snapshot.ssh.is_some() {
        card["localSsh"] = true.into();
    }
    if !at.is_empty() {
        card["reasonJump"] = at.into();
    }
    if let Some((jump, (name, _))) = jump.filter(|_| mode == "native") {
        let place = jump.endpoint;
        card["jumpHostId"] = jump.id.clone().into();
        card["jump"] = json!({"id":jump.id,"name":name,"address":place.address,
            "port":place.port,"user":place.username});
    }
    Ok(card)
}

fn config_hop(roots: &Roots, peer: &SshConfigPeer) -> Result<ConfigHop> {
    let options = &peer.options;
    let option = |key| {
        options
            .get(key)
            .and_then(|values| values.first())
            .map(String::as_str)
    };
    let file = |name: &str, system: bool, key| {
        let name = moke_domain::ssh_config_path(name, roots.home.to_str().ok_or(key)?);
        let path = match name.strip_prefix("~/") {
            Some(rest) => roots.home.join(rest),
            None => PathBuf::from(name),
        };
        roots.candidate(&path, system).map_err(|_| key)?;
        Ok(path)
    };
    let mut identities = Identities::standard(&roots.home.join(".ssh"));
    identities.agent = match option("IdentityAgent") {
        None if roots.isolated => Agent::Disabled,
        Some("none") => Agent::Disabled,
        None | Some("SSH_AUTH_SOCK") if !roots.isolated => Agent::System,
        _ => return Err("IdentityAgent"),
    };
    identities.identities_only =
        option("IdentitiesOnly").is_some_and(|v| v.eq_ignore_ascii_case("yes"));
    if let Some(keys) = options.get("IdentityFile") {
        // A lone "none" suppresses the defaults. Other explicit entries
        // still accumulate in order, including across matching Host blocks.
        identities.files = Some(
            keys.iter()
                .filter(|v| v.as_str() != "none")
                .map(|v| file(v, false, "IdentityFile"))
                .collect::<Result<Vec<_>>>()?,
        );
    }
    let strict = match option("StrictHostKeyChecking")
        .unwrap_or("ask")
        .to_ascii_lowercase()
        .as_str()
    {
        "ask" => "ask",
        "yes" => "yes",
        "no" => "no",
        "accept-new" => "accept-new",
        _ => return Err("StrictHostKeyChecking"),
    };
    let mut hosts = KnownHosts {
        alias: option("HostKeyAlias").map(str::to_owned),
        files: vec![],
    };
    let mut remember = true;
    let mut user_host_files = Vec::new();
    for (key, system, dir, base) in [
        (
            "UserKnownHostsFile",
            false,
            roots.home.join(".ssh"),
            "known_hosts",
        ),
        (
            "GlobalKnownHostsFile",
            true,
            roots.system.clone(),
            "ssh_known_hosts",
        ),
    ] {
        if let Some(paths) = options.get(key) {
            for path in paths {
                if matches!(path.as_str(), "/dev/null" | "none")
                    || cfg!(windows) && path.eq_ignore_ascii_case("nul")
                {
                    if !system {
                        remember = false;
                    }
                } else {
                    hosts.files.push(file(path, system, key)?);
                }
            }
        } else {
            hosts.files.push(dir.join(base));
            hosts.files.push(dir.join(format!("{base}2")));
        }
        if !system {
            user_host_files = hosts
                .files
                .iter()
                .map(|p| roots.display(&p.to_string_lossy()))
                .collect();
        }
    }
    Ok(ConfigHop {
        identities,
        known_hosts: hosts,
        user_host_files,
        strict,
        remember,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use moke_domain::ssh_config_directory;

    fn roots() -> Roots {
        let home = PathBuf::from(if cfg!(windows) {
            r"C:\Isolated"
        } else {
            "/isolated"
        });
        Roots {
            system: home.join("etc/ssh"),
            home,
            isolated: true,
        }
    }

    #[test]
    fn none_suppresses_default_key_files_and_keeps_explicit_ones() {
        let roots = roots();
        let files = [SshConfigFile {
            name: roots.home.join(".ssh/config").to_str().unwrap().into(),
            content: b"Host a*\n IdentityFile ~/.ssh/k\nHost a\n IdentityFile none\n IdentityFile ~/.ssh/l\nHost b\n IdentityFile none\n".to_vec(),
        }];
        let dir = ssh_config_directory(
            &files,
            &SshConfigContext {
                home: roots.home.to_str().unwrap().into(),
                username: "test".into(),
                ..Default::default()
            },
            roots.system.to_str().unwrap(),
            &[],
        )
        .unwrap();
        let files = |name: &str| {
            let row = dir.groups[0].1.iter().find(|r| r.names[0] == name).unwrap();
            config_hop(&roots, &row.target).unwrap().identities.files
        };
        assert_eq!(
            files("a"),
            Some(vec![roots.home.join(".ssh/k"), roots.home.join(".ssh/l")])
        );
        assert_eq!(files("b"), Some(vec![]));
    }

    #[test]
    fn the_card_names_the_source_but_carries_no_login_options() {
        let roots = roots();
        let home = roots.home.clone();
        let files=vec![SshConfigFile{name:home.join(".ssh/config").to_str().unwrap().into(), content:
            b"Host build alias\n HostName box\n IdentityFile ~/.ssh/private-one\n IdentityFile ~/.ssh/private-two\n StrictHostKeyChecking yes\nHost other\n ProxyCommand arbitrary\n".to_vec()}];
        let snapshot = Snapshot {
            roots,
            system_failure: None,
            ssh: None,
            files,
            context: SshConfigContext {
                home: home.to_str().unwrap().into(),
                username: "test".into(),
                ..Default::default()
            },
            changes: Default::default(),
            matches: Default::default(),
        };
        let dir = ssh_config_directory(
            &snapshot.files,
            &snapshot.context,
            snapshot.roots.system.to_str().unwrap(),
            &[],
        )
        .unwrap();
        let (group, rows) = &dir.groups[0];
        let mut groups = Groups::new();
        let describe = |i: usize, groups: &mut Groups| {
            describe(&snapshot, &dir.revision, &rows[i], group, false, groups).unwrap()
        };
        let card = describe(0, &mut groups);
        assert_eq!(card["mode"], "native");
        assert_eq!(card["aliases"], json!(["alias"]));
        assert_eq!(card["file"], "~/.ssh/config");
        assert!(!card.to_string().contains("private-one"));
        let local = describe(1, &mut groups);
        assert_eq!(local["mode"], "local");
        assert!(!local.to_string().contains("arbitrary"));
        let settings = config_hop(&snapshot.roots, &rows[0].target).unwrap();
        assert_eq!(settings.strict, "yes");
        assert!(matches!(settings.identities.agent, Agent::Disabled));
        assert_eq!(
            settings.identities.files.unwrap(),
            [home.join(".ssh/private-one"), home.join(".ssh/private-two")]
        );
        let known = &settings.known_hosts.files;
        assert!(known.iter().all(|p| p.starts_with(&home)));
    }
}
