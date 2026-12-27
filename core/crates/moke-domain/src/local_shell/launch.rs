// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Shell, ShellId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Unix,
}

/// Only a local session can supply a current directory.
#[derive(Clone, Copy, Debug)]
pub enum Start<'a> {
    Window,
    Tab {
        current: Option<&'a str>,
        at_home: bool,
    },
    Split(Option<&'a str>),
    External(&'a str),
}

pub fn wsl_unc(path: &str) -> Option<(&str, &str)> {
    let path = path.strip_prefix(r"\\")?;
    let (host, rest) = path.split_once('\\')?;
    if !host.eq_ignore_ascii_case("wsl$") && !host.eq_ignore_ascii_case("wsl.localhost") {
        return None;
    }
    let (name, tail) = rest.split_once('\\').unwrap_or((rest, ""));
    (!name.is_empty()).then_some((name, tail))
}

impl Shell {
    pub fn supports_clean_start(&self) -> bool {
        use ShellId::*;
        matches!(
            self.id,
            PowerShell | Preview | OtherPowerShell(_) | WindowsPowerShell | GitBash | Cygwin
        ) || matches!(&self.id,Unix(path) if matches!(path.rsplit('/').next(),Some("bash"|"zsh"|"fish"|"pwsh")))
    }

    /// The caller checks this path off the UI thread. A failed or timed out
    /// check has the same result as None (the shell's own home).
    pub fn directory_candidate(&self, platform: Platform, start: Start<'_>) -> Option<String> {
        let custom = self.directory.as_deref().filter(|s| !s.is_empty());
        let path = match start {
            Start::Window => custom,
            Start::Tab { at_home, current } => custom.or(if at_home { None } else { current }),
            Start::Split(current) => current,
            Start::External(path) => Some(path),
        }?;
        if platform == Platform::Unix {
            return path.starts_with('/').then(|| path.to_owned());
        }
        let unc = path.starts_with(r"\\") || path.starts_with("//");
        if unc && matches!(self.id, ShellId::Cmd | ShellId::Msys2) {
            return None;
        }
        if let ShellId::Wsl { name, .. } = &self.id {
            if unc && wsl_unc(path).is_none() {
                return None;
            }
            if path.starts_with('/') {
                return Some(format!(r"\\wsl$\{name}{}", path.replace('/', r"\")));
            }
            if let Some((other, _)) = wsl_unc(path)
                && other.to_lowercase() != name.to_lowercase()
            {
                return None;
            }
        }
        let drive = matches!(
            path.as_bytes(),
            [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\' | b'/', ..]
        );
        (drive || path.starts_with(r"\\")).then(|| path.to_owned())
    }

    /// Structured arguments for discovered Windows shells. Manual arguments
    /// are a raw command-line suffix and never pass through this function.
    pub fn windows_args(&self, checked: Option<&str>, clean: bool) -> Vec<String> {
        use ShellId::*;
        let args = match &self.id {
            PowerShell | Preview | OtherPowerShell(_) | WindowsPowerShell if clean => {
                vec!["-NoProfile"]
            }
            PowerShell | Preview | OtherPowerShell(_) | WindowsPowerShell => {
                vec!["-NoExit", "-Command", PROMPT]
            }
            GitBash | Cygwin if clean => vec!["--noprofile", "--norc", "-i"],
            GitBash | Cygwin => vec!["--login", "-i"],
            Wsl { name, .. } => {
                let path = checked.unwrap_or("~");
                let cd = match wsl_unc(path) {
                    Some((other, tail)) if other.to_lowercase() == name.to_lowercase() => {
                        format!("/{}", tail.replace('\\', "/"))
                    }
                    None if !path.starts_with(r"\\") && !path.starts_with("//") => path.to_owned(),
                    _ => "~".into(),
                };
                return vec!["-d".into(), name.clone(), "--cd".into(), cd];
            }
            Msys2 => vec![
                "/d",
                "/c",
                r"C:\msys64\msys2_shell.cmd",
                "-defterm",
                "-here",
                "-no-start",
                "-ucrt64",
            ],
            Cmd | Nu | Unix(_) | Manual(_) | Unknown(_) => vec![],
        };
        args.into_iter().map(str::to_owned).collect()
    }
}

// The original prompt must see $? before any other command runs. In strict
// mode an empty pipeline has no element zero. Return a single string.
const PROMPT: &str = concat!(
    "$global:__moke=$function:prompt; function global:prompt { ",
    "$r=& $global:__moke; $r=@($r); ",
    "if($r.Count){$r=[string]$r[0]}else{$r=''}; ",
    "try { $l=$executionContext.SessionState.Path.CurrentLocation; ",
    "if($l.Provider.Name -eq 'FileSystem'){ ",
    "$r+=[string][char]27+']9;9;'+[char]34+$l.ProviderPath+[char]34+[char]27+[char]92 } ",
    "} catch {}; $r }"
);
