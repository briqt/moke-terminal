// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::session::Result;
use moke_desktop::{
    local_shell::{Preferences, ShellId, Start},
    windows::{self, Launch},
};

pub fn default_program() -> Result<Launch> {
    let mut prefs = Preferences::default();
    let catalog = windows::probe(&prefs)
        .map_err(|_| "start")?
        .merge(&mut prefs);
    let id = catalog.automatic.as_ref().ok_or("start")?;
    let shell = catalog.available(id).ok_or("start")?;
    let name = match id {
        ShellId::PowerShell => "PowerShell",
        ShellId::WindowsPowerShell => "Windows PowerShell",
        ShellId::Cmd => "Command Prompt",
        _ => return Err("start"),
    };
    let launch = windows::prepare(
        shell,
        Start::Window,
        false,
        env!("CARGO_PKG_VERSION").into(),
        name.into(),
    )
    .map_err(|_| "start")?;
    #[cfg(debug_assertions)]
    if let Some(base) = std::env::var_os("MOKE_TEST_HOME") {
        let mut test = launch;
        let directory = std::path::PathBuf::from(&base);
        if !directory.is_absolute() || !directory.is_dir() {
            return Err("start");
        }
        let program = &mut test.options.program;
        program.directory = Some(directory);
        if !matches!(id, ShellId::Cmd) {
            program.args.insert(0, "-NoProfile".into());
        }
        for key in [
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
            "HOME",
        ] {
            program.environment.push((key.into(), base.clone()));
        }
        return Ok(test);
    }
    Ok(launch)
}

pub fn reported_directory(uri: &str, token: &str) -> Option<String> {
    let (prefix, body) = uri.split_once(';')?;
    if prefix != token || token.is_empty() {
        return None;
    }
    let encoded = body.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < encoded.len() {
        if encoded[i] == b'%' {
            let digits = std::str::from_utf8(encoded.get(i + 1..i + 3)?).ok()?;
            result.push(u8::from_str_radix(digits, 16).ok()?);
            i += 3;
        } else {
            result.push(encoded[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(result).ok()?;
    use std::path::{Component, Path, Prefix};
    let mut parts = Path::new(&path).components();
    if !matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_))) ||
        parts.next()!=Some(Component::RootDir) || path.chars().any(|c|c.is_control() ||
            matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')) {return None}
    Some(path)
}
