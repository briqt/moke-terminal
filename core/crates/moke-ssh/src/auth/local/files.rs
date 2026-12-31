// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#[cfg(windows)]
mod windows;
use crate::{
    keys::{self, KeyError},
    local::{FileProblem as Problem, OpenFile},
};
use ssh_key::{Certificate, PrivateKey, PublicKey, certificate::CertType};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub(super) enum Material {
    Public(Problem),
    Encrypted(Zeroizing<Vec<u8>>),
    Ready(Box<PrivateKey>),
}

pub(super) struct FileKey {
    pub public: Option<PublicKey>,
    pub material: Material,
}

fn classify(error: io::Error) -> Problem {
    match error.kind() {
        io::ErrorKind::NotFound => Problem::Missing,
        io::ErrorKind::PermissionDenied => Problem::Permission,
        _ => Problem::Unreadable,
    }
}

/// None skips an approved but shared private key without reading any bytes.
fn read(
    path: &Path,
    private: bool,
    open: Option<&OpenFile>,
) -> Result<Option<Zeroizing<Vec<u8>>>, Problem> {
    let mut file = if let Some(open) = open {
        open(path)
    } else {
        if !path.metadata().map_err(classify)?.is_file() {
            return Err(Problem::Unreadable);
        }
        File::open(path)
    }
    .map_err(classify)?;
    let meta = file.metadata().map_err(classify)?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return Err(Problem::Invalid);
    }
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode();
        if open.is_some() && mode & 0o044 != 0 && mode & 0o022 == 0 {
            return Ok(None);
        }
        if mode & 0o077 != 0 {
            return Err(Problem::Permission);
        }
    }
    #[cfg(windows)]
    if private && !windows::private(&file).map_err(|_| Problem::Permission)? {
        return if open.is_some() {
            Ok(None)
        } else {
            Err(Problem::Permission)
        };
    }
    // Allocate once so that growth cannot leave copies of key bytes behind.
    let mut bytes = Zeroizing::new(vec![0; meta.len() as usize]);
    file.read_exact(&mut bytes).map_err(classify)?;
    Ok(Some(bytes))
}

fn read_public(path: &Path, open: Option<&OpenFile>) -> Result<Zeroizing<Vec<u8>>, Problem> {
    read(path, false, open)?.ok_or(Problem::Permission)
}

fn text(bytes: &[u8]) -> Result<&str, Problem> {
    std::str::from_utf8(bytes)
        .map(str::trim)
        .map_err(|_| Problem::Invalid)
}

fn public(path: &Path, open: Option<&OpenFile>) -> Result<PublicKey, Problem> {
    PublicKey::from_openssh(text(&read_public(path, open)?)?).map_err(|_| Problem::Invalid)
}

pub(super) fn certificate(path: &Path, open: Option<&OpenFile>) -> Result<Certificate, Problem> {
    let cert = Certificate::from_openssh(text(&read_public(path, open)?)?)
        .map_err(|_| Problem::Invalid)?;
    if cert.cert_type() != CertType::User {
        return Err(Problem::Invalid);
    }
    Ok(cert)
}

fn companion(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

pub(super) fn adjacent(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|ext| ext == "pub") {
        companion(&path.with_extension(""), "-cert.pub")
    } else {
        companion(path, "-cert.pub")
    }
}

pub(super) fn decode(bytes: &[u8], passphrase: Option<&str>) -> Result<PrivateKey, Problem> {
    let key = keys::load_private_key(text(bytes)?, passphrase).map_err(|e| match e {
        KeyError::Empty | KeyError::Invalid => Problem::Invalid,
        KeyError::WrongPassphrase => Problem::WrongPassphrase,
        KeyError::PassphraseRequired => Problem::PassphraseRequired,
    })?;
    Ok(key)
}

fn companion_key(path: &Path, open: Option<&OpenFile>) -> Result<Option<PublicKey>, Problem> {
    match public(&companion(path, ".pub"), open) {
        Ok(key) => Ok(Some(key)),
        Err(e @ (Problem::Permission | Problem::Unreadable)) if open.is_some() => Err(e),
        Err(_) => Ok(None),
    }
}

pub(super) fn load(path: &Path, open: Option<&OpenFile>) -> Result<Option<FileKey>, Problem> {
    if path.extension().is_some_and(|ext| ext == "pub") {
        return Ok(Some(FileKey {
            public: Some(public(path, open)?),
            material: Material::Public(Problem::NoAgentKey),
        }));
    }
    let bytes = match read(path, true, open) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(e) if open.is_some() && e != Problem::Missing => return Err(e),
        Err(e) => {
            if let Some(key) = companion_key(path, open)? {
                return Ok(Some(FileKey {
                    public: Some(key),
                    material: Material::Public(e),
                }));
            }
            return Err(e);
        }
    };
    match decode(&bytes, None) {
        Ok(key) => Ok(FileKey {
            public: Some(key.public_key().clone()),
            material: if key.algorithm().as_str().starts_with("sk-") {
                Material::Public(Problem::Unsupported)
            } else {
                Material::Ready(Box::new(key))
            },
        }),
        Err(Problem::PassphraseRequired) => {
            let public = match keys::openssh::public_key(text(&bytes)?) {
                Some(key) => Some(key),
                None => companion_key(path, open)?,
            };
            let hardware = public
                .as_ref()
                .is_some_and(|key| key.algorithm().as_str().starts_with("sk-"));
            Ok(FileKey {
                public,
                material: if hardware {
                    Material::Public(Problem::Unsupported)
                } else {
                    Material::Encrypted(bytes)
                },
            })
        }
        Err(e) => Err(e),
    }
    .map(Some)
}
