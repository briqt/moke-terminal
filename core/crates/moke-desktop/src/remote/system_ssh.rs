// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The local ssh client owns this login. Its PTY belongs to the configured
//! host, so restoration, grouping and closing use the same identity as SSH.
use super::{ConfigLogin, Result, Value};
use crate::config::{Roots, Snapshot};
use std::{ffi::OsString, path::Path};

pub(super) fn discover(roots: &Roots) -> Option<crate::config::Ssh> {
    // An isolated test must never fall through to the user's client.
    if roots.isolated && !cfg!(any(test, debug_assertions)) {
        return None;
    }
    let home = roots.isolated.then_some(roots.home.as_path());
    #[cfg(windows)]
    return crate::windows::discover::ssh(home);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    return crate::unix::discover::ssh(home);
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = home;
        None
    }
}

pub(super) fn explain(card: &Value, zh: bool, found: bool) -> String {
    // This line is terminal input. Never let a setting or jump name
    // introduce a control sequence.
    let field = |key: &str| {
        card[key]
            .as_str()
            .map(moke_domain::session_row_field)
            .filter(|s| !s.is_empty())
    };
    let reason = field("reason").unwrap_or("SSH");
    let setting = match (reason, zh) {
        ("JumpChain", true) => "多台跳板机",
        ("JumpChain", false) => "multiple jump hosts",
        _ => reason,
    };
    let subject = match (field("reasonJump"), zh) {
        (Some(jump), true) => format!("跳板机 {jump}"),
        (Some(jump), false) => format!("Jump host {jump}"),
        (_, true) => "此主机".into(),
        (_, false) => "This host".into(),
    };
    let separator = if setting.is_ascii() { " " } else { "" };
    match (zh, found) {
        (true, true) => {
            format!("{subject}使用{separator}{setting}，已改用本机 ssh 连接，无法查看文件。")
        }
        (false, true) => {
            format!("{subject} uses {setting}. Connecting with local ssh. Files are unavailable.")
        }
        (true, false) => {
            format!("{subject}使用{separator}{setting}，需要本机 ssh，但未找到 ssh 程序。")
        }
        (false, false) => {
            format!("{subject} uses {setting} and needs the local ssh client, which wasn't found.")
        }
    }
}

/// Only an explicit, separate root overrides the user's configuration.
/// The file where an included Host line was found is never an override.
fn arguments(alias: &str, alternate: Option<&Path>) -> Vec<OsString> {
    let mut args = Vec::new();
    if let Some(root) = alternate {
        args.extend([OsString::from("-F"), root.as_os_str().to_owned()]);
    }
    args.extend([OsString::from("--"), alias.into()]);
    args
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) fn login(snapshot: Snapshot, card: &Value) -> Result<ConfigLogin> {
    let alias = card["name"].as_str().ok_or("conflict")?;
    let program = snapshot.ssh.ok_or("unsupported")?;
    let home = snapshot.roots.home;
    let root = snapshot.files.first().map(|f| Path::new(&f.name));
    let args = arguments(alias, root.filter(|p| *p != home.join(".ssh/config")));
    let changes = snapshot.changes;
    let card = card.clone();
    let start: crate::catalog::config::Client = Box::new(move |zh| {
        if !changes.valid() {
            return Err("conflict");
        }
        let version = crate::app_version();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let launch = crate::unix::Launch::ssh(program, args, home, version, zh)?;
        #[cfg(windows)]
        let launch = crate::windows::shell::ShellOptions {
            program: moke_pty::Program {
                program,
                args,
                directory: Some(home),
                ..Default::default()
            },
            version: version.into(),
            name: "ssh".into(),
        };
        let (_, connector) = launch.link();
        Ok((explain(&card, zh, true), connector))
    });
    Ok(ConfigLogin::Local(std::sync::Mutex::new(Some(start))))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(super) fn login(_: Snapshot, _: &Value) -> Result<ConfigLogin> {
    Err("unsupported")
}

#[test]
fn separate_arguments_even_for_an_option_like_alias_and_spaces_in_the_root() {
    assert_eq!(arguments("-example", None), ["--", "-example"]);
    assert_eq!(
        arguments("host", Some(Path::new("alternate config"))),
        ["-F", "alternate config", "--", "host"]
    );
}
