// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Program, Size, check, resize};
use std::{
    ffi::{CStr, OsStr, OsString},
    fs::File,
    io,
    os::unix::{
        ffi::OsStrExt,
        io::{AsRawFd, FromRawFd},
        process::CommandExt,
    },
    path::PathBuf,
    process::Command,
};

pub struct Account {
    pub name: OsString,
    pub home: PathBuf,
    pub shell: PathBuf,
}

/// Resolve the logged-in account afresh, including directory service updates.
pub fn account() -> io::Result<Account> {
    let record = account_record();
    #[cfg(target_os = "linux")]
    if matches!(&record, Err(e) if e.kind() == io::ErrorKind::NotFound) {
        // Some directory services are only available to the system tool.
        use std::os::unix::ffi::OsStringExt;
        // SAFETY: getuid takes no arguments.
        let uid = unsafe { libc::getuid() }.to_string();
        let output = Command::new("/usr/bin/getent")
            .args(["passwd", &uid])
            .output()?;
        let fields: Vec<_> = output
            .stdout
            .strip_suffix(b"\n")
            .unwrap_or(&output.stdout)
            .split(|b| *b == b':')
            .collect();
        if output.status.success() && fields.len() == 7 && fields[2] == uid.as_bytes() {
            let field = |i: usize| OsString::from_vec(fields[i].to_vec());
            return Ok(Account {
                name: field(0),
                home: field(5).into(),
                shell: field(6).into(),
            });
        }
    }
    record
}

/// Only the account database, without launching a fallback program.
pub fn account_record() -> io::Result<Account> {
    let mut buffer = vec![0; 4096];
    loop {
        let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
        let mut result = std::ptr::null_mut();
        // SAFETY: pointers returned on success refer to the live buffer.
        unsafe {
            let status = libc::getpwuid_r(
                libc::getuid(),
                entry.as_mut_ptr(),
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut result,
            );
            if status == libc::ERANGE && buffer.len() < 1 << 20 {
                buffer.resize(buffer.len() * 2, 0);
                continue;
            }
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status));
            }
            if result.is_null() {
                return Err(io::ErrorKind::NotFound.into());
            }
            let copy = |p: *const libc::c_char| {
                if p.is_null() {
                    return OsString::new();
                }
                OsStr::from_bytes(CStr::from_ptr(p).to_bytes()).to_owned()
            };
            return Ok(Account {
                name: copy((*result).pw_name),
                home: copy((*result).pw_dir).into(),
                shell: copy((*result).pw_shell).into(),
            });
        }
    }
}

// Set close-on-exec as each endpoint opens. A concurrent program launch
// must never inherit a newly allocated terminal, even briefly.
fn pair() -> io::Result<(File, File)> {
    #[cfg(target_os = "linux")]
    use libc::ptsname_r;
    #[cfg(target_os = "macos")]
    unsafe extern "C" {
        fn ptsname_r(fd: i32, name: *mut libc::c_char, size: usize) -> i32;
    }

    const FLAGS: i32 = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: the master remains open through slave lookup, the name buffer
    // is valid for this call and only successful opens transfer ownership.
    unsafe {
        let fd = check(libc::posix_openpt(FLAGS))?;
        let master = File::from_raw_fd(fd);
        check(libc::grantpt(fd))?;
        check(libc::unlockpt(fd))?;
        #[cfg(target_os = "linux")]
        {
            let slave = libc::ioctl(fd, libc::TIOCGPTPEER as _, FLAGS);
            if slave >= 0 {
                return Ok((master, File::from_raw_fd(slave)));
            }
        }
        let mut name = [0; libc::PATH_MAX as usize];
        let status = check(ptsname_r(fd, name.as_mut_ptr(), name.len()))?;
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status));
        }
        let slave = File::from_raw_fd(check(libc::open(name.as_ptr(), FLAGS))?);
        Ok((master, slave))
    }
}

pub(super) fn prepare(program: &Program, size: Size, login: bool) -> io::Result<(File, Command)> {
    let name = program
        .program
        .file_name()
        .filter(|_| program.program.is_absolute())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let (master, slave) = pair()?;
    let (m, s) = (master.as_raw_fd(), slave.as_raw_fd());
    // SAFETY: both files remain owned here. Only modify initialized termios.
    unsafe {
        let flags = check(libc::fcntl(m, libc::F_GETFL))?;
        check(libc::fcntl(m, libc::F_SETFL, flags | libc::O_NONBLOCK))?;
        let mut attrs = std::mem::MaybeUninit::uninit();
        check(libc::tcgetattr(s, attrs.as_mut_ptr()))?;
        let mut attrs = attrs.assume_init();
        attrs.c_iflag |= libc::IUTF8;
        check(libc::tcsetattr(s, libc::TCSANOW, &attrs))?;
    }
    resize(slave.as_raw_fd(), size)?;
    let mut command = Command::new(&program.program);
    if program.clear_environment {
        command.env_clear();
    }
    command
        .args(&program.args)
        .envs(program.environment.iter().map(|(k, v)| (k, v)))
        .stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave);
    if login {
        let mut arg = OsString::from("-");
        arg.push(name);
        command.arg0(arg);
    }
    if let Some(path) = &program.directory {
        command.current_dir(path);
    }
    let shell_limit = super::descriptors::shell_limit()?;
    // Query the signal range in the parent. After fork only use signal-safe calls.
    #[cfg(target_os = "linux")]
    let last_signal = libc::SIGRTMAX();
    #[cfg(target_os = "macos")]
    let last_signal = 31;
    // SAFETY: no shared state or allocation between fork and exec. Mark
    // extra descriptors close-on-exec so the exec error pipe still works.
    unsafe {
        command.pre_exec(move || {
            check(libc::setsid())?;
            check(libc::ioctl(0, libc::TIOCSCTTY as _, 0))?;
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            libc::sigemptyset(&mut action.sa_mask);
            for n in 1..=last_signal {
                // Uncatchable signals and reserved numbers reject sigaction.
                libc::sigaction(n, &action, std::ptr::null_mut());
            }
            check(libc::sigprocmask(
                libc::SIG_SETMASK,
                &action.sa_mask,
                std::ptr::null_mut(),
            ))?;
            // Enumerating descriptors can itself require a free descriptor.
            super::descriptors::protect()?;
            if let Some(limit) = &shell_limit {
                check(libc::setrlimit(libc::RLIMIT_NOFILE, limit))?;
            }
            Ok(())
        });
    }
    Ok((master, command))
}
