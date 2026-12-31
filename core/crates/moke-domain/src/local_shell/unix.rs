// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use std::{collections::BTreeMap, ffi::OsString, path::Path};

/// Quoting only. Never expand variables, commands or globs.
pub fn unix_arguments(raw: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if Some(ch) == quote {
            quote = None;
        } else if ch == '\\' && quote != Some('\'') {
            let next = chars.next()?;
            if quote == Some('"') && !matches!(next, '"' | '$' | '\\' | '`' | '\n') {
                word.push('\\');
            }
            if next != '\n' {
                word.push(next);
                started = true;
            }
        } else if quote.is_none() && matches!(ch, '"' | '\'') {
            quote = Some(ch);
            started = true;
        } else if quote.is_none() && ch.is_ascii_whitespace() {
            if started {
                args.push(std::mem::take(&mut word));
                started = false;
            }
        } else {
            started = true;
            word.push(ch);
        }
    }
    if started {
        args.push(word);
    }
    quote.is_none().then_some(args)
}

pub fn unix_environment(
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
    shell: &Path,
    directory: &Path,
    version: &str,
    missing_lang: Option<&str>,
) -> BTreeMap<OsString, OsString> {
    let mut env: BTreeMap<_, _> = inherited.into_iter().collect();
    let packaged = ["APPIMAGE", "APPDIR", "SNAP"]
        .iter()
        .any(|k| env.contains_key(std::ffi::OsStr::new(k)));
    if packaged {
        env.remove(std::ffi::OsStr::new("LD_LIBRARY_PATH"));
        if let Some(value) = env
            .remove(std::ffi::OsStr::new("LD_LIBRARY_PATH_ORIG"))
            .filter(|value| !value.is_empty())
        {
            env.insert("LD_LIBRARY_PATH".into(), value);
        }
    }
    env.retain(|k, _| {
        let k = k.to_string_lossy();
        !matches!(
            k.as_ref(),
            "TMUX"
                | "TMUX_PANE"
                | "STY"
                | "VTE_VERSION"
                | "TERMINFO"
                | "TERMINFO_DIRS"
                | "TERM_SESSION_ID"
                | "DESKTOP_STARTUP_ID"
                | "XDG_ACTIVATION_TOKEN"
                | "APPIMAGE"
                | "APPDIR"
                | "ARGV0"
                | "OWD"
        ) && ![
            "MOKE_",
            "KITTY_",
            "GHOSTTY_",
            "ITERM_",
            "KONSOLE_",
            "ALACRITTY_",
            "SNAP",
        ]
        .iter()
        .any(|prefix| k.starts_with(prefix))
    });
    if let Some(lang) = missing_lang {
        env.entry("LANG".into()).or_insert_with(|| lang.into());
    }
    env.insert("SHELL".into(), shell.into());
    env.insert("PWD".into(), directory.into());
    for (key, value) in [
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        ("TERM_PROGRAM", "Moke"),
        ("TERM_PROGRAM_VERSION", version),
    ] {
        env.insert(key.into(), value.into());
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_preserves_empty_and_literal_arguments() {
        assert_eq!(
            unix_arguments(r#"a\ b '' '中文' "x\"y" '$(x)' "$a\z""#).unwrap(),
            ["a b", "", "中文", "x\"y", "$(x)", "$a\\z"]
        );
        assert_eq!(unix_arguments("'unfinished"), None);
        assert_eq!(unix_arguments("unfinished\\"), None);
    }

    #[test]
    fn child_keeps_the_user_locale_and_unwrapped_library_path() {
        let env = unix_environment(
            [
                ("LANG", "original"),
                ("TMUX", "old"),
                ("KITTY_PID", "42"),
                ("TERMINFO_DIRS", "stale"),
                ("MOKE_TEST_HOME", "/old"),
                ("APPIMAGE", "app"),
                ("LD_LIBRARY_PATH", "wrapped"),
                ("LD_LIBRARY_PATH_ORIG", "user"),
            ]
            .map(|(k, v)| (k.into(), v.into())),
            Path::new("/bin/sh"),
            Path::new("/dir"),
            "1",
            Some("fallback"),
        );
        let get = |key: &str| env.get(std::ffi::OsStr::new(key)).and_then(|v| v.to_str());
        assert_eq!(get("LANG"), Some("original"));
        assert_eq!(get("TMUX"), None);
        assert_eq!(get("KITTY_PID"), None);
        assert_eq!(get("TERMINFO_DIRS"), None);
        assert_eq!(get("MOKE_TEST_HOME"), None);
        assert_eq!(get("LD_LIBRARY_PATH"), Some("user"));
        let empty = unix_environment(
            [
                ("APPIMAGE".into(), "app".into()),
                ("LD_LIBRARY_PATH_ORIG".into(), "".into()),
            ],
            Path::new("/bin/sh"),
            Path::new("/dir"),
            "1",
            None,
        );
        assert!(!empty.contains_key(std::ffi::OsStr::new("LD_LIBRARY_PATH")));
    }
}
