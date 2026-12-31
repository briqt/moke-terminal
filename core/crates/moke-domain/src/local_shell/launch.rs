// Copyright (C) 2026 郑州墨客智能科技有限公司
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

    /// What the entry runs, short enough for one line of a list: the name of
    /// the program with the arguments that tell it apart. Empty for a program
    /// that was not found.
    pub fn command(&self) -> String {
        let Some(program) = &self.program else {
            return String::new();
        };
        let program = program.to_string_lossy();
        let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
        match (&self.id, &self.raw_arguments) {
            // Its launcher runs in a command prompt.
            (ShellId::Msys2, _) => "msys2_shell.cmd".into(),
            (ShellId::Wsl { name: system, .. }, _) => format!("{name} -d {system}"),
            (_, Some(arguments)) if !arguments.trim().is_empty() => {
                format!("{name} {}", arguments.trim())
            }
            _ => name.into(),
        }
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
pub const DIRECTORY_TOKEN: &str = "MOKE_DIRECTORY_TOKEN";
const PROMPT: &str = concat!(
    "try { $global:__mokeToken=$env:MOKE_DIRECTORY_TOKEN; $env:MOKE_DIRECTORY_TOKEN=$null; ",
    "$global:__mokePrompt=$function:prompt; if($global:__mokePrompt){ function global:prompt { ",
    "$r=& $global:__mokePrompt; $r=@($r); ",
    "if($r.Count -eq 0 -or !$r[0]){return 'PS> '}; $r=[string]$r[0]; ",
    "try { $l=$executionContext.SessionState.Path.CurrentLocation; ",
    "if($global:__mokeToken -and $l.Provider.Name -eq 'FileSystem'){ ",
    "$r+=[string][char]27+']7;'+$global:__mokeToken+';'+[uri]::EscapeDataString($l.ProviderPath)+[char]7 } ",
    "} catch {}; $r } } } catch {}"
);
