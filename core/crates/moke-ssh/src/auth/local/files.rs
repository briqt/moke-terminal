// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#[cfg(windows)]
mod windows;
use crate::{
    keys::{self, KeyError},
    local::FileProblem as Problem,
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

fn read(path: &Path, private: bool) -> Result<Zeroizing<Vec<u8>>, Problem> {
    if !path.metadata().map_err(classify)?.is_file() {
        return Err(Problem::Unreadable);
    }
    let mut file = File::open(path).map_err(classify)?;
    let meta = file.metadata().map_err(classify)?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return Err(Problem::Invalid);
    }
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(Problem::Permission);
        }
    }
    #[cfg(windows)]
    if private && !windows::private(&file) {
        return Err(Problem::Permission);
    }
    // Allocate once so that growth cannot leave copies of key bytes behind.
    let mut bytes = Zeroizing::new(vec![0; meta.len() as usize]);
    file.read_exact(&mut bytes).map_err(classify)?;
    Ok(bytes)
}

fn text(bytes: &[u8]) -> Result<&str, Problem> {
    std::str::from_utf8(bytes)
        .map(str::trim)
        .map_err(|_| Problem::Invalid)
}

fn public(path: &Path) -> Result<PublicKey, Problem> {
    PublicKey::from_openssh(text(&read(path, false)?)?).map_err(|_| Problem::Invalid)
}

pub(super) fn certificate(path: &Path) -> Result<Certificate, Problem> {
    let cert =
        Certificate::from_openssh(text(&read(path, false)?)?).map_err(|_| Problem::Invalid)?;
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

pub(super) fn load(path: &Path) -> Result<FileKey, Problem> {
    if path.extension().is_some_and(|ext| ext == "pub") {
        return Ok(FileKey {
            public: Some(public(path)?),
            material: Material::Public(Problem::NoAgentKey),
        });
    }
    let bytes = match read(path, true) {
        Ok(bytes) => bytes,
        Err(e) => {
            if let Ok(key) = public(&companion(path, ".pub")) {
                return Ok(FileKey {
                    public: Some(key),
                    material: Material::Public(e),
                });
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
            let public = keys::openssh::public_key(text(&bytes)?)
                .or_else(|| public(&companion(path, ".pub")).ok());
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
}
