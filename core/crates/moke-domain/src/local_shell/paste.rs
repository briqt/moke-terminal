// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::ShellId;

impl ShellId {
    /// File arguments for an interactive command line. A trailing space
    /// separates repeated pastes. Never submit or split a partial batch.
    pub fn pasted_paths(&self, paths: &[String]) -> Option<String> {
        let mut out = String::new();
        for path in paths {
            if path.contains(['"', '\u{2028}', '\u{2029}']) || path.chars().any(char::is_control) {
                return None;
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
                return None;
            }

            let spelling = match self {
                Self::GitBash | Self::Msys2 | Self::Wsl { .. } | Self::Cygwin if drive => {
                    let prefix = match self {
                        Self::Wsl { .. } => "/mnt",
                        Self::Cygwin => "/cygdrive",
                        _ => "",
                    };
                    let letter = native[..1].to_ascii_lowercase();
                    format!("{prefix}/{letter}{}", native[2..].replace('\\', "/"))
                }
                Self::Wsl { name, .. } => {
                    let (host, tail) = unc?;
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
                Self::GitBash | Self::Msys2 | Self::Cygwin => native.replace('\\', "/"),
                _ => native,
            };
            if spelling
                .chars()
                .all(|c| c.is_alphanumeric() || "._-:/\\".contains(c))
            {
                out.push_str(&spelling);
            } else {
                match self {
                    Self::Cmd => {
                        out.push('"');
                        out.push_str(&spelling);
                        out.push('"');
                    }
                    Self::GitBash | Self::Msys2 | Self::Wsl { .. } | Self::Cygwin => {
                        out.push('\'');
                        out.push_str(&spelling.replace('\'', "'\\''"));
                        out.push('\'');
                    }
                    _ => {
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
        }
        (!out.is_empty()).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::ShellId::*;
    #[test]
    fn shell_file_arguments_quote_the_entire_batch_without_a_return() {
        let wsl = Wsl {
            name: "Distro".into(),
            guid: "1".into(),
            extra: Default::default(),
        };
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
            assert_eq!(shell.pasted_paths(&paths).as_deref(), Some(expected));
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
                        .is_none()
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
