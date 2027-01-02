// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A graphical launch can lack both the user's command path and the
//! agent socket. Query just those two values on the configuration worker.
use std::{
    env,
    ffi::{OsStr, OsString},
    io::Read,
    os::{
        fd::OwnedFd,
        unix::{ffi::OsStringExt, net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(super) struct Login {
    pub shell: PathBuf,
    pub path: OsString,
    agent: Option<OsString>,
}

impl Login {
    pub fn apply(self, env: &mut Vec<(OsString, OsString)>) {
        env.retain(|(key, _)| key != "PATH" && key != "SSH_AUTH_SOCK");
        env.push(("PATH".into(), self.path));
        if let Some(socket) = self.agent {
            env.push(("SSH_AUTH_SOCK".into(), socket));
        }
    }
}

pub(super) fn current() -> Login {
    static CACHE: Mutex<Option<Login>> = Mutex::new(None);
    let inherited = env::var_os("PATH").unwrap_or_default();
    let account = moke_pty::account_record().ok();
    if let Some(a) = &account
        && a.shell.is_absolute()
        && a.home.is_absolute()
        && let Some(login) = lookup(&CACHE, &a.shell, &a.home, &inherited)
    {
        return login;
    }
    Login {
        shell: account.map(|a| a.shell).unwrap_or_else(|| "/bin/sh".into()),
        path: fallback(&inherited),
        agent: env::var_os("SSH_AUTH_SOCK"),
    }
}

fn lookup(
    cache: &Mutex<Option<Login>>,
    shell: &Path,
    home: &Path,
    inherited: &OsStr,
) -> Option<Login> {
    // Concurrent lookups share the probe. Reserve time for the fallback
    // and the executable lookup within the five-second worker deadline.
    let start = Instant::now();
    let mut saved = cache.lock().unwrap();
    if saved.is_none() {
        for (mode, millis) in [("-ilc", 3200), ("-lc", 4800)] {
            let until = start + Duration::from_millis(millis);
            if Instant::now() < until
                && let Some(login) = probe(shell, home, inherited, mode, until)
            {
                *saved = Some(login);
                break;
            }
        }
    }
    saved.clone()
}

fn fallback(inherited: &OsStr) -> OsString {
    let mut dirs: Vec<_> = env::split_paths(inherited)
        .filter(|dir| dir.is_absolute())
        .collect();
    for dir in ["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        if !dirs.iter().any(|p| p == Path::new(dir)) {
            dirs.push(dir.into());
        }
    }
    env::join_paths(dirs).unwrap_or_else(|_| "/usr/bin:/bin".into())
}

fn parse(shell: &Path, bytes: &[u8]) -> Option<Login> {
    let mut fields = bytes.split(|b| *b == 0).skip(1);
    let line = |field: &[u8]| {
        let raw = field.strip_suffix(b"\n")?;
        (!raw.is_empty() && !raw.iter().any(u8::is_ascii_control))
            .then(|| OsString::from_vec(raw.to_owned()))
    };
    let path = line(fields.next()?)?;
    let agent = line(fields.next()?);
    fields.next()?;
    let path = env::join_paths(env::split_paths(&path).filter(|dir| dir.is_absolute())).ok()?;
    (!path.is_empty()).then(|| Login {
        shell: shell.into(),
        path,
        agent,
    })
}

fn probe(
    shell: &Path,
    home: &Path,
    inherited: &OsStr,
    mode: &str,
    deadline: Instant,
) -> Option<Login> {
    // The command is fixed and receives no host fields. NULs delimit
    // output even if a login script writes a greeting without a newline.
    const COMMAND: &str = concat!(
        r"/usr/bin/printf '\000'; /usr/bin/printenv PATH; ",
        r"/usr/bin/printf '\000'; /usr/bin/printenv SSH_AUTH_SOCK; ",
        r"/usr/bin/printf '\000'"
    );
    let (mut input, output) = UnixStream::pair().ok()?;
    let mut cmd = Command::new(shell);
    cmd.args([mode, COMMAND])
        .env("PATH", inherited)
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(OwnedFd::from(output))
        .stderr(Stdio::null());
    // SAFETY: only async-signal-safe operations between fork and exec.
    // No controlling terminal should be claimed by an interactive probe.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().ok()?;
    drop(cmd);
    let mut bytes = Vec::new();
    let mut markers = 0;
    let mut buffer = [0; 4096];
    while bytes.len() < 65536 && Instant::now() < deadline {
        if input
            .set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))
            .is_err()
        {
            break;
        }
        let left = (65536 - bytes.len()).min(buffer.len());
        let Ok(n) = input.read(&mut buffer[..left]) else {
            break;
        };
        markers += buffer[..n].iter().filter(|&&b| b == 0).count();
        bytes.extend_from_slice(&buffer[..n]);
        if n == 0 || markers >= 3 {
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => return parse(shell, &bytes),
                    Ok(Some(_)) => return None,
                    Ok(None) => std::thread::park_timeout(Duration::from_millis(2)),
                    Err(_) => break,
                }
            }
            break;
        }
    }
    // SAFETY: this unreaped child leads its own process group. A startup
    // script can have started another process that still holds stdout.
    if unsafe { libc::kill(-i32::try_from(child.id()).ok()?, libc::SIGKILL) } != 0 {
        let _ = child.kill();
    }
    let _ = child.wait();
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn script(home: &Path, body: &str) -> PathBuf {
        let shell = home.join("login");
        fs::write(&shell, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
        shell
    }

    #[test]
    fn a_graphical_launch_keeps_only_the_login_path_and_socket_after_a_greeting() {
        let profile = crate::config::tests::Profile::new();
        let home = &profile.ssh;
        let shell = script(
            home,
            r#"test "$1" = -ilc || exit 1
printf 'welcome\nno newline'
export PATH=":relative:/opt/tools with spaces::$PATH"
export SSH_AUTH_SOCK="/run/test socket"
export EXTRA=discard
exec /bin/sh -c "$2""#,
        );
        let initial = OsStr::new("/usr/bin:/bin");
        let cache = Mutex::new(None);
        let login = lookup(&cache, &shell, home, initial).unwrap();
        fs::remove_file(&shell).unwrap();
        let cached = lookup(&cache, &shell, home, initial).unwrap();
        assert_eq!(login.path, cached.path);
        let mut child = vec![
            ("PATH".into(), initial.to_owned()),
            ("SSH_AUTH_SOCK".into(), "old".into()),
        ];
        login.apply(&mut child);
        assert_eq!(
            child,
            [
                (
                    OsString::from("PATH"),
                    OsString::from("/opt/tools with spaces:/usr/bin:/bin")
                ),
                (
                    OsString::from("SSH_AUTH_SOCK"),
                    OsString::from("/run/test socket")
                ),
            ]
        );
    }

    #[test]
    fn failed_probes_are_retried_and_a_noninteractive_login_can_succeed() {
        let profile = crate::config::tests::Profile::new();
        let home = &profile.ssh;
        let initial = OsStr::new("/usr/bin:/bin");
        let cache = Mutex::new(None);
        let shell = script(home, "exit 1");
        assert!(lookup(&cache, &shell, home, initial).is_none());
        script(
            home,
            r#"test "$1" = -lc || exit 1
unset SSH_AUTH_SOCK
exec /bin/sh -c "$2""#,
        );
        let login = lookup(&cache, &shell, home, initial).unwrap();
        assert_eq!(login.path, initial);
        assert!(login.agent.is_none());
    }

    #[test]
    fn a_stalled_login_has_a_deadline_and_keeps_existing_directories_first() {
        let profile = crate::config::tests::Profile::new();
        let shell = script(&profile.ssh, "exec /bin/sleep 20");
        let initial = OsStr::new("/opt/bin");
        let start = Instant::now();
        assert!(
            probe(
                &shell,
                &profile.ssh,
                initial,
                "-ilc",
                start + Duration::from_millis(100)
            )
            .is_none()
        );
        assert!(start.elapsed() < Duration::from_secs(5));
        let dirs = env::split_paths(&fallback(initial)).collect::<Vec<_>>();
        assert_eq!(dirs[0], Path::new("/opt/bin"));
        assert!(dirs.contains(&PathBuf::from("/usr/bin")));
    }
}
