// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::ShellId;

/// Quoting rules for the program launched in this terminal. A manual
/// profile's ID and display name carry no information about its syntax.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteShell {
    PowerShell,
    Cmd,
    GitBash,
    Wsl(String),
    Cygwin,
    Posix,
    Fish,
    Nu,
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PathError {
    Invalid,
    UnknownShell,
}

impl ShellId {
    pub fn paste_shell(&self, program: &std::path::Path) -> PasteShell {
        use PasteShell as P;
        match self {
            Self::PowerShell
            | Self::WindowsPowerShell
            | Self::Preview
            | Self::OtherPowerShell(_) => P::PowerShell,
            Self::Cmd => P::Cmd,
            Self::GitBash | Self::Msys2 => P::GitBash,
            Self::Wsl { name, .. } => P::Wsl(name.clone()),
            Self::Cygwin => P::Cygwin,
            Self::Nu => P::Nu,
            Self::Unknown(_) => P::Unknown,
            Self::Manual(_) | Self::Unix(_) => {
                let leaf = program
                    .file_name()
                    .and_then(|p| p.to_str())
                    .unwrap_or_default();
                let leaf = leaf
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                match leaf.strip_suffix(".exe").unwrap_or(&leaf) {
                    "powershell" | "pwsh" => P::PowerShell,
                    "cmd" => P::Cmd,
                    "nu" => P::Nu,
                    "fish" if matches!(self, Self::Unix(_)) => P::Fish,
                    "wsl" => P::Wsl(String::new()),
                    "sh" | "bash" | "dash" | "zsh" | "ksh" | "git-bash" => {
                        if matches!(self, Self::Unix(_)) {
                            P::Posix
                        } else {
                            P::GitBash
                        }
                    }
                    _ => P::Unknown,
                }
            }
        }
    }
}

impl PasteShell {
    fn append_argument(
        &self,
        out: &mut String,
        spelling: &str,
        unix: bool,
    ) -> Result<(), PathError> {
        if !((unix || matches!(self, Self::Posix)) && spelling.contains('\\'))
            && spelling
                .chars()
                .all(|c| c.is_alphanumeric() || "._-:/\\".contains(c))
        {
            out.push_str(spelling);
        } else {
            match self {
                Self::Cmd => {
                    out.push('"');
                    // Keep trailing slashes outside the quotes so the
                    // receiving program cannot consume the closing quote.
                    let body = spelling.trim_end_matches('\\');
                    out.push_str(body);
                    out.push('"');
                    out.push_str(&spelling[body.len()..]);
                }
                Self::GitBash | Self::Wsl(_) | Self::Cygwin | Self::Posix => {
                    out.push('\'');
                    out.push_str(&spelling.replace('\'', "'\\''"));
                    out.push('\'');
                }
                Self::Fish => {
                    out.push('\'');
                    out.push_str(&spelling.replace('\\', "\\\\").replace('\'', "\\'"));
                    out.push('\'');
                }
                Self::Unknown => return Err(PathError::UnknownShell),
                Self::Nu => {
                    out.push('"');
                    out.push_str(&spelling.replace('\\', "\\\\").replace('"', "\\\""));
                    out.push('"');
                }
                Self::PowerShell => {
                    out.push('\'');
                    for c in spelling.chars() {
                        // Smart single quotes are delimiters too.
                        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
                            out.push(c);
                        }
                        out.push(c);
                    }
                    out.push('\'');
                }
            }
        }
        out.push(' ');
        Ok(())
    }

    /// Unix permits both quote characters and backslashes in one component.
    /// Keep them as data, and refuse a batch containing a control or a relative name.
    pub fn unix_paths(&self, paths: &[String]) -> Result<String, PathError> {
        let mut out = String::new();
        for path in paths {
            if !path.starts_with('/')
                || path.contains(['\u{2028}', '\u{2029}'])
                || path.chars().any(char::is_control)
            {
                return Err(PathError::Invalid);
            }
            self.append_argument(&mut out, path, true)?;
        }
        (!out.is_empty()).then_some(out).ok_or(PathError::Invalid)
    }

    /// File arguments for an interactive command line. A trailing space
    /// separates repeated pastes. Never submit or split a partial batch.
    pub fn pasted_paths(&self, paths: &[String]) -> Result<String, PathError> {
        let mut out = String::new();
        for path in paths {
            if path.contains(['"', '\u{2028}', '\u{2029}']) || path.chars().any(char::is_control) {
                return Err(PathError::Invalid);
            }
            let native = path.replace('/', "\\");
            let native = if let Some(unc) = native.strip_prefix(r"\\?\UNC\") {
                format!(r"\\{unc}")
            } else {
                native.strip_prefix(r"\\?\").unwrap_or(&native).to_owned()
            };
            let drive = matches!(
                native.as_bytes(),
                [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..]
            );
            let unc = native
                .strip_prefix(r"\\")
                .and_then(|p| p.split_once('\\'))
                .filter(|(host, rest)| {
                    !matches!(*host, "" | "." | "?") && !rest.is_empty() && !rest.starts_with('\\')
                });
            if !drive && unc.is_none() {
                return Err(PathError::Invalid);
            }

            let spelling = match self {
                Self::GitBash | Self::Wsl(_) | Self::Cygwin if drive => {
                    let prefix = match self {
                        Self::Wsl(_) => "/mnt",
                        Self::Cygwin => "/cygdrive",
                        _ => "",
                    };
                    let letter = native[..1].to_ascii_lowercase();
                    format!("{prefix}/{letter}{}", native[2..].replace('\\', "/"))
                }
                Self::Wsl(name) => {
                    let (host, tail) = unc.ok_or(PathError::Invalid)?;
                    let (distro, path) = tail.split_once('\\').unwrap_or((tail, ""));
                    if (host.eq_ignore_ascii_case("wsl.localhost")
                        || host.eq_ignore_ascii_case("wsl$"))
                        && name.eq_ignore_ascii_case(distro)
                    {
                        format!("/{}", path.replace('\\', "/"))
                    } else {
                        native.replace('\\', "/")
                    }
                }
                Self::GitBash | Self::Cygwin => native.replace('\\', "/"),
                _ => native,
            };
            self.append_argument(&mut out, &spelling, false)?;
        }
        (!out.is_empty()).then_some(out).ok_or(PathError::Invalid)
    }
}

#[cfg(test)]
mod tests {
    use super::PasteShell::*;

    #[test]
    fn unix_arguments_remain_literal() {
        let paths = ["/tmp/中文".into(), r#"/a b/$x'"\"#.into()];
        assert_eq!(
            Posix.unix_paths(&paths).unwrap(),
            r#"/tmp/中文 '/a b/$x'\''"\' "#
        );
        assert_eq!(
            Fish.unix_paths(&paths).unwrap(),
            r#"/tmp/中文 '/a b/$x\'"\\' "#
        );
        assert!(Posix.unix_paths(&["/a".into(), "/a\nb".into()]).is_err());
        assert!(Posix.unix_paths(&["relative".into()]).is_err());
    }
    #[test]
    fn shell_file_arguments_quote_the_entire_batch_without_a_return() {
        let wsl = Wsl("Distro".into());
        let paths = [
            r"D:\中文\$x (O'Brien)&1.png".into(),
            r"C:\two.txt".into(),
            r"\\server\share\a b".into(),
        ];
        for (shell, expected) in [
            (
                PowerShell,
                r"'D:\中文\$x (O''Brien)&1.png' C:\two.txt '\\server\share\a b' ",
            ),
            (
                Cmd,
                r#""D:\中文\$x (O'Brien)&1.png" C:\two.txt "\\server\share\a b" "#,
            ),
            (
                wsl.clone(),
                r"'/mnt/d/中文/$x (O'\''Brien)&1.png' /mnt/c/two.txt '//server/share/a b' ",
            ),
            (
                GitBash,
                r"'/d/中文/$x (O'\''Brien)&1.png' /c/two.txt '//server/share/a b' ",
            ),
        ] {
            assert_eq!(shell.pasted_paths(&paths).as_deref(), Ok(expected));
            for invalid in [
                "",
                "outside",
                "C:\\line\rnext",
                "C:\\file\"&bad",
                "C:\\a\x1bb",
            ] {
                assert!(
                    shell
                        .pasted_paths(&[paths[0].clone(), invalid.into()])
                        .is_err()
                );
            }
        }
        for host in ["wsl.localhost", "wsl$"] {
            assert_eq!(
                wsl.pasted_paths(&[format!(r"\\{host}\Distro\home\中文")])
                    .unwrap(),
                "/home/中文 "
            );
        }
    }
}

#[test]
fn quoted_cmd_directory_does_not_escape_the_next_argument() {
    let paths = [
        r"C:\a b\\".into(),
        r"C:\two.txt".into(),
        r"C:\%VAR%!X!".into(),
    ];
    assert_eq!(
        PasteShell::Cmd.pasted_paths(&paths).unwrap(),
        r#""C:\a b"\\ C:\two.txt "C:\%VAR%!X!" "#
    );
}

#[test]
fn manual_program_chooses_quoting_and_unknown_shell_refuses_a_partial_batch() {
    let paths = [r"C:\one".into(), r"C:\a&b's $1".into()];
    let manual = ShellId::Manual("id".into());
    let quoted = |id: ShellId, exe: &str| id.paste_shell(exe.as_ref()).pasted_paths(&paths);
    assert_eq!(
        quoted(manual.clone(), r"C:\Tools\CMD.EXE").unwrap(),
        r#"C:\one "C:\a&b's $1" "#
    );
    assert_eq!(
        quoted(manual.clone(), "pwsh").unwrap(),
        r"C:\one 'C:\a&b''s $1' "
    );
    assert_eq!(
        quoted(manual.clone(), "bash.exe").unwrap(),
        r"/c/one '/c/a&b'\''s $1' "
    );
    assert_eq!(
        quoted(ShellId::Nu, "nu").unwrap(),
        r#"C:\one "C:\\a&b's $1" "#
    );
    assert_eq!(
        quoted(ShellId::Unix("/bin/sh".into()), "sh").unwrap(),
        r"'C:\one' 'C:\a&b'\''s $1' "
    );
    assert_eq!(
        quoted(manual.clone(), "other.exe"),
        Err(PathError::UnknownShell)
    );
    assert_eq!(
        manual
            .paste_shell("other".as_ref())
            .pasted_paths(&paths[..1])
            .unwrap(),
        r"C:\one "
    );
}
