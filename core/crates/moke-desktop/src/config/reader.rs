// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Platform readers authorize handles and enumerate paths. This module owns
//! traversal, budgets and the set of credentials a login may open.
use super::{Approved, Changes, Roots, Scan, Snapshot};
use crate::remote::Result;
use moke_domain::{SshConfigContext, SshConfigFile, SshConfigMatches, ssh_config_includes};
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

const LIMIT: usize = 1 << 20;
const DEPTH: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Host,
    Private,
    Public,
    Certificate,
}

pub(crate) fn io_error(err: io::Error) -> &'static str {
    if err.kind() == io::ErrorKind::PermissionDenied {
        "permission"
    } else {
        "read"
    }
}

impl Roots {
    /// Check the actual paths on the blocking worker only when a card is
    /// opened. No key or host record is read to list a card.
    #[cfg(test)]
    pub fn check_credentials(
        &self,
        keys: &moke_ssh::local::Identities,
        known: &moke_ssh::known_hosts::KnownHosts,
    ) -> Result<Arc<Approved>> {
        self.credentials(keys, known, &mut Vec::new())
    }

    pub fn credentials(
        &self,
        keys: &moke_ssh::local::Identities,
        known: &moke_ssh::known_hosts::KnownHosts,
        missing: &mut Vec<String>,
    ) -> Result<Arc<Approved>> {
        let explicit = keys.files.is_some();
        let mut scan = Scan::default();
        let keys = keys.files.as_ref().unwrap_or(&keys.defaults);
        if keys.len() + known.files.len() > 256 {
            return Err("too_large");
        }
        for path in keys {
            let root = self.candidate(path, false)?;
            let public = path.extension().is_some_and(|ext| ext == "pub");
            let present = scan.check_path(
                path,
                root,
                if public { Role::Public } else { Role::Private },
            )?;
            // Only the named identity counts. Default keys, public companions,
            // certificates and known-hosts files are optional.
            if explicit && !public && !present {
                let name = self.display(text(path)?);
                if !missing.contains(&name) {
                    missing.push(name);
                }
            }
            let suffix = |base: &Path, tail: &str| {
                let mut name = base.as_os_str().to_owned();
                name.push(tail);
                PathBuf::from(name)
            };
            if !public {
                scan.check_path(&suffix(path, ".pub"), root, Role::Public)?;
            }
            let base = if public {
                path.with_extension("")
            } else {
                path.clone()
            };
            scan.check_path(&suffix(&base, "-cert.pub"), root, Role::Certificate)?;
        }
        for path in &known.files {
            let root = self.candidate(path, self.is_system(path))?;
            scan.check_path(path, root, Role::Host)?;
        }
        Ok(Arc::new(scan.approve()))
    }
}

fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or("unsupported")
}

#[derive(Default)]
struct Reader {
    scan: Scan,
    bytes: usize,
    entries: usize,
    seen: HashMap<(bool, PathBuf), usize>,
    reading: PathBuf,
}

impl Reader {
    fn file(
        &mut self,
        roots: &Roots,
        path: PathBuf,
        system: bool,
        depth: usize,
        files: &mut Vec<SshConfigFile>,
        matches: &mut BTreeMap<String, Vec<usize>>,
    ) -> Result<Option<usize>> {
        self.reading.clone_from(&path);
        #[cfg(windows)]
        let root = roots.candidate(&path, system)?;
        #[cfg(unix)]
        let root = roots.config_scope(&path, system)?;
        let path = self.scan.normalize(&path, root)?;
        if let Some(index) = self.seen.get(&(system, path.clone())) {
            return Ok(Some(*index));
        }
        if self.seen.len() >= 512 {
            return Err("too_large");
        }
        let Some(file) = self.scan.open_config(&path, root, system && depth == 0)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take((LIMIT - self.bytes + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        self.bytes += bytes.len();
        if self.bytes > LIMIT {
            return Err("too_large");
        }
        if bytes.contains(&0) {
            return Err("unsupported");
        }
        let patterns = ssh_config_includes(
            &bytes,
            text(&roots.home)?,
            system.then_some(text(&roots.system)?),
        );
        let index = files.len();
        files.push(SshConfigFile {
            name: text(&path)?.to_owned(),
            content: bytes,
        });
        self.seen.insert((system, path), index);
        // Count the main file as level one. Do not enumerate or mark a
        // cut-off Include as empty; only cards reaching that line are blocked.
        if depth + 1 == DEPTH {
            return Ok(Some(index));
        }
        for pattern in patterns {
            if matches.contains_key(&pattern) {
                continue;
            }
            self.entries += 1;
            if self.entries > 32768 {
                return Err("too_large");
            }
            let path = Path::new(&pattern);
            self.reading = path.to_owned();
            #[cfg(windows)]
            let root = roots.candidate(path, system)?;
            #[cfg(unix)]
            let root = roots.config_scope(path, system)?;
            let path = self.scan.normalize(path, root)?;
            #[cfg(windows)]
            if !windows_pattern_supported(&path, root)? {
                continue;
            }
            let mut selected = Vec::new();
            for candidate in self.scan.expand(&path, root)? {
                self.entries += 1;
                if self.entries > 32768 {
                    return Err("too_large");
                }
                if let Some(index) =
                    self.file(roots, candidate, system, depth + 1, files, matches)?
                {
                    selected.push(index);
                }
            }
            matches.insert(pattern, selected);
        }
        Ok(Some(index))
    }
}

impl Snapshot {
    pub fn read(target: Option<PathBuf>, observe: impl FnOnce(Arc<Changes>)) -> Result<Self> {
        Self::load(target, observe, false)
    }

    pub fn for_listing(
        target: Option<PathBuf>,
        observe: impl FnOnce(Arc<Changes>),
    ) -> Result<Self> {
        Self::load(target, observe, true)
    }

    fn load(
        target: Option<PathBuf>,
        observe: impl FnOnce(Arc<Changes>),
        listing: bool,
    ) -> Result<Self> {
        let (roots, username) = Roots::new(target)?;
        let mut reader = Reader::default();
        let mut context = SshConfigContext {
            home: text(&roots.home)?.to_owned(),
            local_user: username.clone(),
            username,
            system: vec![],
            expansion: None,
        };
        let mut files = vec![];
        let mut matches = SshConfigMatches::default();
        let mut system_failure = None;
        let result = reader
            .file(
                &roots,
                roots.home.join(".ssh/config"),
                false,
                0,
                &mut files,
                &mut matches.user,
            )
            .and_then(|_| {
                let system = reader.file(
                    &roots,
                    roots.system.join("ssh_config"),
                    true,
                    0,
                    &mut context.system,
                    &mut matches.system,
                );
                match system {
                    // Never mix a partial system policy with the user's rules.
                    // A racing replacement invalidates the whole snapshot.
                    Err(code) if listing && code != "busy" => {
                        context.system.clear();
                        matches.system.clear();
                        system_failure = Some(roots.display(&reader.reading.to_string_lossy()));
                        Ok(None)
                    }
                    result => result,
                }
            });
        let changes = Arc::new(reader.scan.changes);
        if !changes.is_empty() {
            observe(changes.clone());
        }
        result?;
        if !changes.valid() {
            return Err("busy");
        }
        Ok(Self {
            roots,
            system_failure,
            ssh: None,
            files,
            context,
            changes,
            matches,
        })
    }
}

#[cfg(any(test, windows))]
fn windows_pattern_supported(pattern: &Path, root: &Path) -> Result<bool> {
    Ok(!text(pattern.strip_prefix(root).map_err(|_| "unsupported")?)?.contains('['))
}

#[test]
fn windows_root_is_literal_even_when_it_contains_brackets() {
    let root = Path::new("C:/Users/user[1]");
    assert!(windows_pattern_supported(&root.join(".ssh/parts/*.conf"), root).unwrap());
    assert!(!windows_pattern_supported(&root.join(".ssh/parts/[a-z]*.conf"), root).unwrap());
}
