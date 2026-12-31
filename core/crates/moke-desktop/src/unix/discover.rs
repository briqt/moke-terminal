// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::local_shell::{Catalog, Preferences, merge, unix_candidates};
use moke_pty::Account;
use std::{
    env,
    ffi::CString,
    fs, io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

fn executable(path: &Path) -> Option<(String, u128)> {
    if !path.is_absolute() {
        return None;
    }
    let metadata = path.metadata().ok()?;
    let name = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: name is a terminated path for the duration of the access check.
    if !metadata.is_file() || unsafe { libc::access(name.as_ptr(), libc::X_OK) } != 0 {
        return None;
    }
    Some((
        path.to_str()?.to_owned(),
        (metadata.dev() as u128) << 64 | metadata.ino() as u128,
    ))
}

pub(super) fn profile() -> io::Result<Account> {
    let mut account = moke_pty::account().unwrap_or_else(|_| Account {
        home: PathBuf::new(),
        shell: PathBuf::new(),
        name: Default::default(),
    });
    if !account.home.is_absolute() {
        account.home = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(io::ErrorKind::InvalidData)?;
    }
    account.shell = [
        account.shell,
        env::var_os("SHELL").unwrap_or_default().into(),
        "/bin/sh".into(),
    ]
    .into_iter()
    .find(|p| executable(p).is_some())
    .ok_or(io::ErrorKind::NotFound)?;
    Ok(account)
}

pub fn discover(prefs: &mut Preferences) -> io::Result<Catalog> {
    let account = profile()?;
    let login = executable(&account.shell).ok_or(io::ErrorKind::NotFound)?;
    let mut others: Vec<_> = fs::read_to_string("/etc/shells")
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|name| name.starts_with('/'))
        .map(PathBuf::from)
        .collect();
    let mut dirs = vec![
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        "/opt/local/bin".into(),
        "/run/current-system/sw/bin".into(),
        "/nix/var/nix/profiles/default/bin".into(),
        account.home.join(".nix-profile/bin"),
        account.home.join(".cargo/bin"),
    ];
    if let Some(cargo) = env::var_os("CARGO_HOME") {
        dirs.push(PathBuf::from(cargo).join("bin"));
    }
    for dir in dirs {
        for name in [
            "bash", "zsh", "fish", "nu", "pwsh", "elvish", "xonsh", "tcsh", "ksh",
        ] {
            others.push(dir.join(name));
        }
    }
    let found = unix_candidates([login], others.iter().filter_map(|path| executable(path)));
    Ok(merge(prefs, found, |program| {
        if program.contains('/') {
            let path = PathBuf::from(program);
            return executable(&path).map(|_| path);
        }
        env::split_paths(&env::var_os("PATH")?)
            .map(|dir| dir.join(program))
            .find(|p| executable(p).is_some())
    }))
}

pub(super) fn locale(tag: &str) -> Option<String> {
    if !cfg!(target_os = "macos") || env::var_os("LANG").is_some() {
        return None;
    }
    let tag = tag.replace('-', "_");
    let name = format!("{tag}.UTF-8");
    if tag.chars().all(|c| c.is_ascii_alphabetic() || c == '_')
        && Path::new("/usr/share/locale").join(&name).is_dir()
    {
        Some(name)
    } else {
        Some("en_US.UTF-8".into())
    }
}

pub(super) fn directory_exists(path: &Path) -> bool {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let Ok(slot) = SLOTS.try_acquire() else {
        return false;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let path = path.to_owned();
    std::thread::Builder::new()
        .spawn(move || {
            let _slot = slot;
            let accessible = path.is_dir()
                && CString::new(path.as_os_str().as_bytes()).is_ok_and(|name| {
                    // SAFETY: the path is terminated and live throughout the access check.
                    unsafe { libc::access(name.as_ptr(), libc::X_OK) == 0 }
                });
            let _ = tx.send(accessible);
        })
        .is_ok()
        && rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap_or(false)
}
