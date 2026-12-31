// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hosts on the way to another, as `ProxyJump` names them.

use super::parse::{port, words};

/// What ssh is started for. A condition can ask about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Purpose {
    Shell,
    /// `-W`, also for `ProxyJump`: only to open the connection to the next host.
    Relay,
    /// A program on the jump host that opens it.
    Command,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct HopName {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<i32>,
    pub purpose: Purpose,
}

impl HopName {
    pub fn written(&self) -> String {
        let user = self
            .user
            .as_ref()
            .map_or(String::new(), |u| format!("{u}@"));
        let port = self.port.map_or(String::new(), |p| format!(":{p}"));
        let host = &self.host;
        if host.contains(':') && !port.is_empty() {
            format!("{user}[{host}]{port}")
        } else {
            format!("{user}{host}{port}")
        }
    }
}

/// Whether a shell leaves this as it is. ssh has one start the ssh for a jump host.
pub(super) fn plain(word: &str) -> bool {
    word.chars()
        .all(|c| c.is_alphanumeric() || "-_.:/@%+=,".contains(c))
}

/// `[user@]host[:port]` or an ssh URI, separated by commas. None when one of them is neither.
/// Quotes are part of the names, as they are to ssh.
pub(super) fn parse_hops(text: &str) -> Option<Vec<HopName>> {
    text.split(',').map(|s| parse_hop(s.trim())).collect()
}

fn parse_hop(text: &str) -> Option<HopName> {
    let text = match text.strip_prefix("ssh://") {
        // Nobody writes one with escapes, and they look like tokens.
        Some(uri) if uri.contains('%') => return None,
        Some(uri) => uri.strip_suffix('/').unwrap_or(uri),
        None => text,
    };
    let (user, place) = match text.rsplit_once('@') {
        Some((user, place)) => (Some(user.to_owned()), place),
        None => (None, text),
    };
    let (host, number) = if let Some(rest) = place.strip_prefix('[') {
        let (host, rest) = rest.split_once(']')?;
        (
            host,
            rest.strip_prefix(':').or(rest.is_empty().then_some("")),
        )
    } else {
        match place.split_once(':') {
            Some((host, number)) => (host, Some(number)),
            None => (place, Some("")),
        }
    };
    let number = number?;
    let port = if number.is_empty() {
        None
    } else {
        Some(port(number)?)
    };
    let usable = !host.is_empty()
        && !host.starts_with('-')
        && !host.contains(['/', ' ', '\t'])
        && user.as_ref().is_none_or(|u| !u.is_empty());
    usable.then(|| HopName {
        user,
        host: host.to_owned(),
        port,
        purpose: Purpose::Relay,
    })
}

/// The name of a program, without the folder if a system or an installer puts it there. One in
/// another folder can be a script that leads somewhere else.
fn program(word: &str) -> &str {
    const UNIX: [&str; 4] = [
        "/usr/bin/",
        "/bin/",
        "/usr/local/bin/",
        "/opt/homebrew/bin/",
    ];
    const WINDOWS: [&str; 3] = [
        "c:/windows/system32/openssh/",
        "c:/program files/openssh/",
        "c:/program files/git/usr/bin/",
    ];
    if let Some(name) = UNIX.iter().find_map(|folder| word.strip_prefix(folder)) {
        return name;
    }
    let path = word.replace('\\', "/").to_ascii_lowercase();
    let folder = WINDOWS.iter().find(|folder| path.starts_with(*folder));
    folder.map_or(word, |folder| &word[folder.len()..])
}

/// `ssh … X -W %h:%p` and `ssh … X nc %h %p` say the same as `ProxyJump X`. Anything else is a
/// command.
pub(super) fn command_as_jump(command: &str) -> Option<HopName> {
    // To a shell, what follows is a comment, but Windows runs the command without one.
    if command.contains('#') {
        return None;
    }
    let mut args = words(command)?;
    // Where messages go does not matter.
    args.retain(|a| a != "2>/dev/null" && a != "2>&1");
    if let Some(at) = args.windows(2).position(|w| w == ["2>", "/dev/null"]) {
        args.drain(at..at + 2);
    }
    let mut args = args.iter().map(String::as_str).peekable();
    args.next_if_eq(&"exec");
    if !matches!(program(args.next()?), "ssh" | "ssh.exe") {
        return None;
    }
    // Anything else can mean something to the shell that runs it.
    if !args.clone().all(|a| plain(a) || a == "[%h]:%p") {
        return None;
    }
    let (mut host, mut user, mut number, mut forwards) = (None, None, None, false);
    while let Some(arg) = args.peek().copied() {
        match arg {
            "-q" | "-A" | "-a" | "-x" | "-T" | "-v" => {}
            "-W" | "-p" | "-l" => {
                args.next();
                let value = *args.peek()?;
                match arg {
                    "-W" if matches!(value, "%h:%p" | "[%h]:%p") => forwards = true,
                    "-W" => return None,
                    _ if value.contains('%') => return None,
                    // The first one counts, wherever it is.
                    "-p" => number = number.or(Some(port(value)?)),
                    _ => user = user.or(Some(value.to_owned())),
                }
            }
            _ if arg.starts_with('-') => return None,
            _ if host.is_none() => {
                // Unlike in `ProxyJump`, only an address that starts with `ssh://` has a port.
                if arg.contains('%') || (!arg.starts_with("ssh://") && arg.contains(':')) {
                    return None;
                }
                let hop = parse_hop(arg)?;
                (user, number) = (user.or(hop.user), number.or(hop.port));
                host = Some(hop.host);
            }
            _ => break,
        }
        args.next();
    }
    args.next_if_eq(&"exec");
    let rest: Vec<_> = args.collect();
    let relays = match rest.as_slice() {
        [] => forwards,
        [relay, options @ .., "%h", "%p"] => {
            !forwards && matches!(program(relay), "nc" | "ncat" | "netcat") && only_waits(options)
        }
        _ => false,
    };
    Some(HopName {
        user,
        host: host.filter(|_| relays)?,
        port: number,
        purpose: if forwards {
            Purpose::Relay
        } else {
            Purpose::Command
        },
    })
}

/// Whether the options of `nc` only tell how long to wait: `-w 5`, `-q5`.
fn only_waits(options: &[&str]) -> bool {
    let number = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
    match options {
        [] => true,
        ["-w" | "-q", value, rest @ ..] => number(value) && only_waits(rest),
        [one, rest @ ..] => {
            let value = one.strip_prefix("-w").or(one.strip_prefix("-q"));
            value.is_some_and(number) && only_waits(rest)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hops_are_read_the_way_ssh_reads_them() {
        let one = |s| {
            let hops = parse_hops(s)?;
            let hops = hops
                .iter()
                .map(|h| format!("{:?} {} {:?}", h.user, h.host, h.port));
            Some(hops.collect::<Vec<_>>().join("; "))
        };
        assert_eq!(one("b").unwrap(), "None b None");
        assert_eq!(
            one("me@b:2200, [::1]:22").unwrap(),
            "Some(\"me\") b Some(2200); None ::1 Some(22)"
        );
        assert_eq!(
            one("ssh://me@b:2200/").unwrap(),
            "Some(\"me\") b Some(2200)"
        );
        assert_eq!(
            one("me@corp.example@b").unwrap(),
            "Some(\"me@corp.example\") b None"
        );
        for bad in [
            "", "a,,b", "a,", "::1", "a:xx", "a:0", "-x", "[::1", "@b", "b/", "\"a:22\"",
        ] {
            assert_eq!(one(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_two_forms_of_command_are_a_jump() {
        let jump = |s| command_as_jump(s).map(|h| (h.user.unwrap_or_default(), h.host, h.port));
        let hop = |u: &str, h: &str, p| Some((u.to_owned(), h.to_owned(), p));
        assert_eq!(jump("ssh -W %h:%p b"), hop("", "b", None));
        assert_eq!(
            jump("exec /usr/bin/ssh -p 2200 -l me b -W [%h]:%p"),
            hop("me", "b", Some(2200))
        );
        assert_eq!(
            jump("ssh -q me@b nc -w 5 %h %p 2>/dev/null"),
            hop("me", "b", None)
        );
        assert_eq!(
            jump(r"C:\Windows\System32\OpenSSH\ssh.exe -q -W %h:%p me@b"),
            hop("me", "b", None)
        );
        assert_eq!(
            jump("ssh -l me -W %h:%p ssh://you@b:2200 -p 22"),
            hop("me", "b", Some(2200))
        );
        for same in [
            "ssh.exe -W %h:%p b",
            "/opt/homebrew/bin/ssh -W %h:%p b",
            r#""c:\program files\Git\usr\bin\ssh.exe" -W %h:%p b"#,
            r#""C:/Program Files/OpenSSH/ssh.exe" -W %h:%p b"#,
            "ssh b exec /usr/bin/nc -w5 -q 0 %h %p",
            "ssh b nc %h %p 2> /dev/null",
        ] {
            assert_eq!(jump(same), hop("", "b", None), "{same}");
        }
        for other in [
            // Something before ssh, or another program of that name.
            "knock&&/usr/bin/ssh -W %h:%p b",
            "$DIR/ssh -W %h:%p b",
            "/opt/%h/ssh -W %h:%p b",
            "~/bin/ssh -W %h:%p b",
            "/opt/corp/wrapper/ssh -W %h:%p b",
            "./ssh -W %h:%p b",
            "/usr/bin/../../opt/ssh -W %h:%p b",
            r"C:\Tools\ssh.exe -W %h:%p b",
            "/USR/BIN/ssh -W %h:%p b",
            "ssh b /opt/%h/nc %h %p",
            "ssh b /opt/corp/nc %h %p",
            "ssh b ~/nc %h %p",
            // Only how long to wait is understood.
            "ssh b nc 123 %h %p",
            "ssh b nc '' %h %p",
            "ssh b nc -w %h %p",
            "ssh b nc -q -w 5 %h %p",
            "ssh b nc -w x %h %p",
            "ssh b nc -w 5 6 %h %p",
            "ssh b nc -w5s %h %p",
            "ssh b nc exec %h %p",
            "ssh b nc /dev/null %h %p",
            "ssh -W %h:%p 2>&1",
            // A comment for a shell, but nothing runs one on Windows.
            "ssh -W %h:%p b #2",
            "ssh -W %h:%p b#2",
            "nc -X 5 -x 127.0.0.1:1080 %h %p",
            "ssh b",
            "ssh -W other:22 b",
            "ssh -i ~/.ssh/k -W %h:%p b",
            "ssh b nc -x proxy %h %p",
            "ssh b nc %h 22",
            "ssh -W %h:%p b nc %h %p",
            "ssh -W %h:%p gw-%h",
            "ssh -W %h:%p b:2200",
            "ssh -W %h:%p [b]",
            "ssh -l %r -W %h:%p b",
            "ssh -l $USER -W %h:%p b",
            "ssh -W %h:%p b&true",
            r"ssh -l corp\me -W %h:%p b",
            "ssh -W",
            "",
        ] {
            assert_eq!(jump(other), None, "{other}");
        }
    }
}
