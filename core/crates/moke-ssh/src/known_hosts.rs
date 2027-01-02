// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only host key lookup. A matching key never short-circuits a later revocation.

use crate::{HostKeyInfo, SshError, Target};
use aws_lc_rs::hmac;
use ssh_key::encoding::base64::{Base64, Encoding};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::PathBuf,
};

#[derive(Clone, Default)]
pub struct KnownHosts {
    pub files: Vec<PathBuf>,
    /// Replaces the entire lookup name, even on a nonstandard port.
    pub alias: Option<String>,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostStatus {
    #[default]
    Unknown,
    Changed,
    Matches,
    Revoked,
}

/// Position in the ordered list of files that was checked, never a path supplied by a peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RecordLocation {
    pub file: usize,
    /// Physical line number, starting at one.
    pub line: usize,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lookup {
    pub conflict: Option<RecordLocation>,
    pub status: HostStatus,
    /// A matching CA directive cannot establish trust here.
    pub unsupported_ca: bool,
}

// 64 MiB fits over 100,000 typical host records, while bounding the
// work of scanning a single file even when it grows during the read.
const MAX_FILE: u64 = 64 * 1024 * 1024;

fn null_device(path: &std::path::Path) -> bool {
    path.as_os_str() == "/dev/null"
        || cfg!(windows)
            && path.to_str().is_some_and(|s| {
                s.eq_ignore_ascii_case("nul") || s.eq_ignore_ascii_case(r"\\.\NUL")
            })
}

impl KnownHosts {
    fn name(&self, target: &Target) -> String {
        if let Some(alias) = self.alias.as_ref().filter(|s| !s.is_empty()) {
            return alias.to_ascii_lowercase();
        }
        let host = crate::dial::unbracketed(&target.host).to_ascii_lowercase();
        match target.port {
            22 => host,
            port => format!("[{host}]:{port}"),
        }
    }

    /// Performs blocking file I/O. Missing files contribute no entries.
    pub fn read(&self, target: &Target) -> Result<Records, SshError> {
        self.read_while(target, || false)
    }

    pub(crate) fn read_while(
        &self,
        target: &Target,
        cancelled: impl Fn() -> bool,
    ) -> Result<Records, SshError> {
        self.read_with(target, None, cancelled)
    }

    pub(crate) fn read_with(
        &self,
        target: &Target,
        open: Option<&crate::local::OpenFile>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Records, SshError> {
        let name = self.name(target);
        let mut result = Records::default();
        for (file_index, path) in self.files.iter().enumerate() {
            if cancelled() {
                return Err(SshError::Cancelled);
            }
            if null_device(path) {
                continue;
            }
            let opened = if let Some(open) = open {
                open(path)
            } else {
                // Do not open devices or wait for a writer on a named pipe.
                match path.metadata() {
                    Ok(meta) if meta.is_file() => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    _ => return Err(SshError::protocol("cannot read known_hosts")),
                }
                File::open(path)
            };
            let file = match opened {
                Ok(file) if file.metadata()?.is_file() => file,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                _ => return Err(SshError::protocol("cannot read known_hosts")),
            };
            if file.metadata()?.len() > MAX_FILE {
                return Err(SshError::protocol("known_hosts file too large"));
            }
            let mut remaining = MAX_FILE;
            let mut reader = BufReader::new(file);
            let mut line = Vec::new();
            let mut number = 0;
            loop {
                if cancelled() {
                    return Err(SshError::Cancelled);
                }
                line.clear();
                const MAX_LINE: u64 = 1024 * 1024;
                let n = reader
                    .by_ref()
                    .take(MAX_LINE.min(remaining) + 1)
                    .read_until(b'\n', &mut line)?;
                if n == 0 {
                    break;
                }
                remaining = remaining
                    .checked_sub(n as u64)
                    .ok_or_else(|| SshError::protocol("known_hosts file too large"))?;
                if n as u64 > MAX_LINE {
                    return Err(SshError::protocol("known_hosts line too long"));
                }
                number += 1;
                result.record_at(
                    &name,
                    &String::from_utf8_lossy(&line),
                    RecordLocation {
                        file: file_index,
                        line: number,
                    },
                );
            }
        }
        Ok(result)
    }
}

/// Only entries for the selected name survive the file scan.
#[derive(Default)]
pub struct Records {
    ordinary: std::collections::HashMap<[u8; 32], (String, RecordLocation)>,
    revoked: std::collections::HashSet<[u8; 32]>,
    unsupported_ca: bool,
}

impl Records {
    pub fn lookup(&self, key: &HostKeyInfo, signer: Option<[u8; 32]>) -> Lookup {
        let status = if self.revoked.contains(&key.sha256)
            || signer.is_some_and(|ca| self.revoked.contains(&ca))
        {
            HostStatus::Revoked
        } else if self.ordinary.contains_key(&key.sha256) {
            HostStatus::Matches
        } else if self.ordinary.is_empty() {
            HostStatus::Unknown
        } else {
            HostStatus::Changed
        };
        // Only after checking all files: a later match or revocation wins.
        // Prefer the earliest key of the presented type over other algorithms.
        let conflict = if status == HostStatus::Changed && !self.unsupported_ca {
            self.ordinary
                .values()
                .min_by_key(|(kind, at)| (kind != &key.key_type, *at))
                .map(|(_, at)| *at)
        } else {
            None
        };
        Lookup {
            status,
            conflict,
            unsupported_ca: self.unsupported_ca,
        }
    }

    pub(crate) fn prefer(&self, list: &mut russh::Preferred) {
        if self.ordinary.is_empty() {
            return;
        }
        let known = |alg: &ssh_key::Algorithm| {
            self.ordinary.values().any(|(kind, _)| {
                kind == alg.as_str()
                    || kind == "ssh-rsa" && matches!(alg, ssh_key::Algorithm::Rsa { .. })
            })
        };
        list.key.to_mut().sort_by_key(|alg| !known(alg));
        // The library sends every certificate before every plain key. Do
        // not let a different certificate type outrank a recorded key.
        list.host_key_certificates = list
            .host_key_certificates
            .iter()
            .filter(|a| known(a))
            .cloned()
            .collect::<Vec<_>>()
            .into();
    }

    #[cfg(test)]
    fn record(&mut self, name: &str, line: &str) {
        self.record_at(name, line, RecordLocation { file: 0, line: 1 });
    }

    fn record_at(&mut self, name: &str, line: &str, at: RecordLocation) {
        let mut fields = line.split_ascii_whitespace();
        let Some(first) = fields.next() else { return };
        let (marker, hosts) = match first {
            "@revoked" | "@cert-authority" => (first, fields.next().unwrap_or_default()),
            _ if first.starts_with(['#', '@']) => return,
            _ => ("", first),
        };
        if !matches_name(hosts, name) {
            return;
        }
        if marker == "@cert-authority" {
            self.unsupported_ca = true;
            return;
        }
        let (Some(kind), Some(data)) = (fields.next(), fields.next()) else {
            return;
        };
        let Ok(found) = HostKeyInfo::from_openssh(&format!("{kind} {data}")) else {
            return;
        };
        if marker == "@revoked" {
            self.revoked.insert(found.sha256);
        } else {
            self.ordinary
                .entry(found.sha256)
                .or_insert((found.key_type, at));
        }
    }
}

fn matches_name(hosts: &str, name: &str) -> bool {
    if let Some(hash) = hosts.strip_prefix("|1|") {
        return hashed(hash, name);
    }
    let mut positive = false;
    for entry in hosts.split(',') {
        let pattern = entry.strip_prefix('!').unwrap_or(entry);
        if glob(pattern.as_bytes(), name.as_bytes()) {
            if pattern != entry {
                return false;
            }
            positive = true;
        }
    }
    positive
}

fn hashed(hash: &str, name: &str) -> bool {
    let Some((salt, tag)) = hash.split_once('|') else {
        return false;
    };
    let (Ok(salt), Ok(tag)) = (Base64::decode_vec(salt), Base64::decode_vec(tag)) else {
        return false;
    };
    if salt.len() != 20 {
        return false;
    }
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &salt);
    hmac::verify(&key, name.as_bytes(), &tag).is_ok()
}

// Only '*' and '?' are special. Brackets in a host:port pair are literal.
fn glob(pattern: &[u8], name: &[u8]) -> bool {
    let (mut p, mut n, mut star) = (0, 0, None);
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                p += 1;
                star = Some((p, n));
            }
            Some(c) if *c == b'?' || c.eq_ignore_ascii_case(&name[n]) => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((resume, start)) => {
                    p = resume;
                    n = start + 1;
                    star = Some((p, n));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == b'*')
}

#[cfg(test)]
mod tests {
    use super::*;
    const ED: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMy1lo7CjNSoWnX+sMU5VckXR4LhG8/uQg2h23X+hNvx";
    const EC: &str = "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBCrghKKV74Cy1DyIOKdx8tszWj9ragK2yxI2ZszfvzpnKbyML0+VZTQTjr+fZjYk2a8Xg4JjMMkNaKFXsiBzKEo=";

    #[test]
    fn patterns_match_the_complete_lookup_name() {
        let mut target = Target {
            host: "Host".into(),
            port: 2222,
            user: String::new(),
        };
        let mut files = KnownHosts::default();
        let name = files.name(&target);
        assert_eq!(name, "[host]:2222");
        let hash = "|1|AAECAwQFBgcICQoLDA0ODxAREhM=|mwVUb/Ss+IB46YfMPRtwfxIeTCM=";
        for (patterns, want) in [
            (hash, true),
            ("|1|bad|bad", false),
            ("other,[H?*t]:22*", true),
            ("host", false),
            ("*,![host]:*", false),
            ("![host]:*,*", false),
            ("!else", false),
            ("*o*?t*2", true),
        ] {
            assert_eq!(matches_name(patterns, &name), want, "{patterns}");
        }
        files.alias = Some("alias".into());
        assert_eq!(files.name(&target), "alias");
        assert!(!matches_name(hash, &files.name(&target)));
        target.port = 22;
        assert_eq!(KnownHosts::default().name(&target), "host");
    }

    #[test]
    fn revocation_overrides_matches_and_ca_is_never_a_pin() {
        let mut records = Records::default();
        let key = HostKeyInfo::from_openssh(ED).unwrap();
        records.record("a", &format!(" @cert-authority\t*\t{ED}"));
        assert_eq!(
            records.lookup(&key, None),
            Lookup {
                status: HostStatus::Unknown,
                unsupported_ca: true,
                conflict: None,
            }
        );
        records.record("a", &format!("a\t{EC}"));
        assert_eq!(records.lookup(&key, None).status, HostStatus::Changed);
        records.record("a", &format!("a  {ED}"));
        records.record("a", &format!("@revoked b {ED}"));
        records.record("a", &format!("@revoked a {EC}"));
        assert_eq!(records.lookup(&key, None).status, HostStatus::Matches);
        assert_eq!(
            records
                .lookup(&key, Some(HostKeyInfo::from_openssh(EC).unwrap().sha256))
                .status,
            HostStatus::Revoked
        );
        records.record("a", &format!("@revoked a {ED}"));
        assert_eq!(records.lookup(&key, None).status, HostStatus::Revoked);
    }

    #[test]
    fn only_ordinary_records_promote_algorithms() {
        let mut records = Records::default();
        let mut list = crate::hostkey::preferred();
        let original = list.clone();
        records.record("a", &format!("@revoked * {ED}"));
        records.record("a", &format!("@cert-authority * {EC}"));
        records.prefer(&mut list);
        assert_eq!(list.key, original.key);
        assert_eq!(list.host_key_certificates, original.host_key_certificates);
        records.record("a", &format!("a {EC}"));
        records.prefer(&mut list);
        assert_eq!(list.key[0].as_str(), "ecdsa-sha2-nistp256");
        assert_eq!(list.key[1], original.key[0]);
        assert_eq!(list.host_key_certificates.as_ref(), &list.key[..1]);
    }

    #[test]
    fn lookup_uses_the_normalized_alias_or_ipv6_address() {
        let dir = crate::test_dir::TestDir::new();
        let hash = "|1|AAECAwQFBgcICQoLDA0ODxAREhM=|tocVFPhaJnCH71D5lLQw+vHapTU=";
        let short = "|1|AAECAwQFBgcICQoLDA0ODxAREg==|fNyfE4ElBSycIPe5bhXEhw2OiKc=";
        assert!(!matches_name(short, "myalias"));
        assert!(matches_name(&format!("*,!{hash}"), "myalias"));
        assert!(!matches_name(&format!("other,{hash}"), "myalias"));
        assert!(!matches_name(&format!("{hash},*"), "myalias"));
        let key = HostKeyInfo::from_openssh(ED).unwrap();
        let mut target = Target {
            host: "[::1]".into(),
            port: 2222,
            user: String::new(),
        };
        let mut files = KnownHosts {
            alias: Some("MyAlias".into()),
            files: vec![dir.write(
                "known",
                format!("# header\r\nbad\r\n{hash}\t{EC}\r\n::1 {ED}\r\n[::1]:2222 {ED}\r\n"),
            )],
        };
        let status = |f: &KnownHosts, t: &Target| f.read(t).unwrap().lookup(&key, None).status;
        assert_eq!(status(&files, &target), HostStatus::Changed);
        assert_eq!(
            files.read(&target).unwrap().lookup(&key, None).conflict,
            Some(RecordLocation { file: 0, line: 3 })
        );
        files.files.push(dir.write(
            "revoked",
            format!("@revoked {hash} {ED}\n@revoked [::1]:2222 {ED}"),
        ));
        assert_eq!(status(&files, &target), HostStatus::Revoked);
        assert_eq!(
            files.read(&target).unwrap().lookup(&key, None).conflict,
            None
        );
        files.alias = Some(String::new());
        assert_eq!(status(&files, &target), HostStatus::Revoked);
        target.port = 22;
        assert_eq!(status(&files, &target), HostStatus::Matches);
    }

    #[test]
    fn a_conflict_identifies_the_first_relevant_record_and_a_later_match_clears_it() {
        let dir = crate::test_dir::TestDir::new();
        let mut files = KnownHosts {
            files: vec![
                dir.0.join("absent"),
                dir.write("one", format!("alias {EC}\n")),
                dir.write(
                    "two",
                    format!("# header\n\nelse {ED}\nalias {ED}\nalias {ED}\n"),
                ),
            ],
            alias: Some("alias".into()),
        };
        let target = Target {
            host: "host".into(),
            port: 22,
            user: "user".into(),
        };
        let mut key = HostKeyInfo::from_openssh(ED).unwrap();
        key.sha256 = [0; 32];
        let records = files.read(&target).unwrap();
        assert_eq!(
            records.lookup(&key, None).conflict,
            Some(RecordLocation { file: 2, line: 4 })
        );
        files.files.remove(1);
        let key = HostKeyInfo::from_openssh(EC).unwrap();
        assert!(
            files
                .read(&target)
                .unwrap()
                .lookup(&key, None)
                .conflict
                .is_some()
        );
        files
            .files
            .push(dir.write("three", format!("alias {EC}\n")));
        let accepted = files.read(&target).unwrap().lookup(&key, None);
        assert_eq!(accepted.status, HostStatus::Matches);
        assert_eq!(accepted.conflict, None);
    }

    #[test]
    fn reads_are_bounded_and_can_stop_mid_file() {
        let dir = crate::test_dir::TestDir::new();
        let target = Target {
            host: "host".into(),
            port: 22,
            user: String::new(),
        };
        let read = |path| KnownHosts {
            files: vec![path],
            alias: None,
        };
        assert!(read(dir.0.clone()).read(&target).is_err());
        assert!(
            read(dir.write("line", vec![b'x'; 1024 * 1024 + 1]))
                .read(&target)
                .is_err()
        );
        let large = dir.0.join("large");
        File::create(&large).unwrap().set_len(MAX_FILE + 1).unwrap();
        assert!(
            matches!(read(large).read(&target),Err(SshError::Protocol{reason}) if reason.contains("file too large"))
        );
        let calls = std::cell::Cell::new(0);
        let file = read(dir.write("cancel", b"one\ntwo\nthree\n"));
        let result = file.read_while(&target, || {
            calls.set(calls.get() + 1);
            calls.get() == 3
        });
        assert!(matches!(result, Err(SshError::Cancelled)));
        assert!(read("/dev/null".into()).read(&target).is_ok());
        #[cfg(windows)]
        for name in ["NUL", "nul", r"\\.\NUL"] {
            assert!(read(name.into()).read(&target).is_ok());
        }
    }
}
