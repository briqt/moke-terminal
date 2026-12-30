// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Authenticate the original bytes before interpreting the file list. A manifest may name
//! other platforms, but cannot choose the download address or the local filename.
use super::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const MANIFEST_LIMIT: usize = 32 * 1024;
const MAX_PACKAGE: u64 = 512 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: String,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SignedPackage {
    pub file: ReleaseFiles,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl SignedPackage {
    pub fn request(&self) -> UpdateRequest {
        requests::request(
            self.file.package_url.clone(),
            None,
            self.size as usize,
            true,
        )
    }
}

pub fn manifest_requests(tag: &str) -> Option<[UpdateRequest; 2]> {
    version::of_tag(tag)?;
    let get = |name, limit| requests::request(files::address(tag, name), None, limit, true);
    Some([
        get("update.json", MANIFEST_LIMIT),
        get("update.json.sig", 128),
    ])
}

fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != 2 * N || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; N];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(bytes)
}

pub fn signed_package(
    manifest: &[u8],
    signature: &str,
    tag: &str,
    current: &str,
    target: PackageTarget,
    verify: impl Fn(&[u8; 32], &[u8], &[u8; 64]) -> bool,
) -> Option<SignedPackage> {
    let signature = hex(signature)?;
    if manifest.len() > MANIFEST_LIMIT || !KEYS.iter().any(|key| verify(key, manifest, &signature))
    {
        return None;
    }
    select(manifest, tag, current, target)
}

fn select(bytes: &[u8], tag: &str, current: &str, target: PackageTarget) -> Option<SignedPackage> {
    let manifest: Manifest = serde_json::from_slice(bytes).ok()?;
    let file = release_files(tag, target)?;
    if tag.strip_prefix('v')? != manifest.version || !is_version_newer(tag, current) {
        return None;
    }
    let mut names = std::collections::HashSet::new();
    let mut selected = None;
    for entry in &manifest.files {
        let sha256 = hex(&entry.sha256)?;
        if !names.insert(&entry.name) || !(1..=MAX_PACKAGE).contains(&entry.size) {
            return None;
        }
        if entry.name == file.package {
            selected = Some(SignedPackage {
                file: file.clone(),
                size: entry.size,
                sha256,
            });
        }
    }
    selected
}

/// Hash exactly the signed length, even when there is no HTTP content length.
pub struct Download {
    remaining: u64,
    expected: [u8; 32],
    hash: Sha256,
}

impl Download {
    pub fn new(package: &SignedPackage) -> Self {
        Self {
            remaining: package.size,
            expected: package.sha256,
            hash: Sha256::new(),
        }
    }
    pub fn accept(&mut self, bytes: &[u8]) -> bool {
        let Some(left) = self.remaining.checked_sub(bytes.len() as u64) else {
            self.remaining = u64::MAX;
            return false;
        };
        self.remaining = left;
        self.hash.update(bytes);
        true
    }
    pub fn complete(self) -> bool {
        self.remaining == 0 && self.expected == <[u8; 32]>::from(self.hash.finalize())
    }
}

// Primary and recovery Ed25519 public keys.
const KEYS: [[u8; 32]; 2] = [
    [
        121, 155, 62, 132, 216, 62, 168, 129, 113, 124, 246, 63, 248, 163, 156, 43, 32, 184, 29,
        123, 91, 168, 163, 141, 35, 184, 227, 36, 92, 76, 45, 128,
    ],
    [
        185, 152, 203, 231, 61, 158, 113, 154, 70, 140, 202, 184, 100, 128, 131, 103, 8, 225, 67,
        168, 35, 125, 143, 75, 227, 139, 102, 51, 230, 73, 210, 1,
    ],
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const TARGET: PackageTarget = PackageTarget {
        platform: Platform::Windows,
        arch: Arch::X64,
        kind: PackageKind::Exe,
    };
    #[test]
    fn bind_the_signature_to_the_exact_body_and_the_package_to_the_running_copy() {
        let tag = "v1.2.0";
        let file = release_files(tag, TARGET).unwrap();
        let entry =
            json!({"name":file.package,"size":3,"sha256":format!("{:x}",Sha256::digest(b"abc"))});
        let data = json!({"version":"1.2.0","files":[entry]});
        let bytes = data.to_string();
        let sig = "ab".repeat(64);
        let verify = |key: &[u8; 32], body: &[u8], s: &[u8; 64]| {
            key == &KEYS[1] && body == bytes.as_bytes() && s == &[0xab; 64]
        };
        let package = signed_package(bytes.as_bytes(), &sig, tag, "1.1.0", TARGET, verify).unwrap();
        assert_eq!(package.file, file);
        assert!(
            signed_package(
                format!("{bytes} ").as_bytes(),
                &sig,
                tag,
                "1.1.0",
                TARGET,
                verify
            )
            .is_none()
        );
        assert!(
            signed_package(
                bytes.as_bytes(),
                &"00".repeat(64),
                tag,
                "1.1.0",
                TARGET,
                verify
            )
            .is_none()
        );
        for (wanted, current) in [("v1.3.0", "1.0.0"), (tag, "1.2.0"), (tag, "2.0.0")] {
            assert!(select(bytes.as_bytes(), wanted, current, TARGET).is_none());
        }
        assert!(
            select(
                bytes.as_bytes(),
                tag,
                "1.0.0",
                PackageTarget {
                    arch: Arch::Arm64,
                    ..TARGET
                }
            )
            .is_none()
        );
        for files in [
            json!([entry, entry]),
            json!([]),
            json!([{"size":0,"name":file.package,"sha256":entry["sha256"]}]),
            json!([{"size":MAX_PACKAGE+1,"name":file.package,"sha256":entry["sha256"]}]),
        ] {
            assert!(
                select(
                    json!({"version":"1.2.0","files":files})
                        .to_string()
                        .as_bytes(),
                    tag,
                    "1.0.0",
                    TARGET
                )
                .is_none()
            );
        }
        for (last, valid) in [("bc", true), ("b", false), ("bd", false), ("bcd", false)] {
            let mut download = Download::new(&package);
            assert!(download.accept(b"a"));
            assert_eq!(download.accept(last.as_bytes()), last.len() <= 2);
            assert_eq!(download.complete(), valid);
        }
    }
}
