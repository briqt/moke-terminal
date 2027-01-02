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

/// Keep a fallback environment paired with the executable found through it
/// even if a subsequent request succeeds in querying the login shell.
pub(crate) struct Ssh {
    pub(super) program: PathBuf,
    pub(super) login: Option<super::login_path::Login>,
}

pub(crate) fn ssh(home: Option<&Path>) -> Option<Ssh> {
    if let Some(home) = home {
        let program = home.join("bin/ssh");
        executable(&program)?;
        return Some(Ssh {
            program,
            login: None,
        });
    }
    let login = super::login_path::current();
    Some(Ssh {
        program: ssh_on_path(&login.path)?,
        login: Some(login),
    })
}

fn ssh_on_path(path: &std::ffi::OsStr) -> Option<PathBuf> {
    env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("ssh"))
        .find(|file| executable(file).is_some())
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

#[test]
fn ssh_uses_path_order_and_the_fixture_directory_only_when_isolated() {
    let profile = crate::config::tests::Profile::new();
    let root = profile.ssh.parent().unwrap();
    for dir in ["bin", "one", "two"] {
        fs::create_dir(root.join(dir)).unwrap();
        std::os::unix::fs::symlink("/bin/sh", root.join(dir).join("ssh")).unwrap();
    }
    for (first, second) in [("one", "two"), ("two", "one")] {
        let path = env::join_paths([root.join(first), root.join(second)]).unwrap();
        assert_eq!(ssh_on_path(&path), Some(root.join(first).join("ssh")));
    }
    assert_eq!(ssh(Some(root)).unwrap().program, root.join("bin/ssh"));
    assert!(ssh_on_path(std::ffi::OsStr::new(":relative:.:")).is_none());
}
