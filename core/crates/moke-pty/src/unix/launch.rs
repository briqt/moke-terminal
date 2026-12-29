// Copyright (C) 2026 briqt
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
    let record = lookup();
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

fn lookup() -> io::Result<Account> {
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

// The current soft limit may have been lowered after a descriptor opened.
#[cfg(target_os = "macos")]
fn descriptor_limit() -> io::Result<i32> {
    let mut mib = [libc::CTL_KERN, libc::KERN_MAXFILESPERPROC];
    let mut limit = 0i32;
    let mut len = std::mem::size_of_val(&limit);
    // SAFETY: read a single integer from the kernel, with no new value.
    unsafe {
        check(libc::sysctl(
            mib.as_mut_ptr(),
            2,
            std::ptr::addr_of_mut!(limit).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ))?;
    }
    Ok(limit)
}

#[cfg(target_os = "linux")]
fn descriptor_limit() -> io::Result<i32> {
    // Only used on kernels without close_range(CLOEXEC).
    let mut limit = std::mem::MaybeUninit::uninit();
    // SAFETY: a successful getrlimit initializes the supplied structure.
    let hard = unsafe {
        check(libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()))?;
        limit.assume_init().rlim_max
    };
    i32::try_from(hard).map_err(|_| io::ErrorKind::InvalidData.into())
}

pub(super) fn prepare(program: &Program, size: Size, login: bool) -> io::Result<(File, Command)> {
    let name = program
        .program
        .file_name()
        .filter(|_| program.program.is_absolute())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let (mut m, mut s) = (-1, -1);
    // SAFETY: openpty initializes two owned descriptors on success. No
    // name buffer is needed. Configure the slave before the first exec.
    let (master, slave) = unsafe {
        check(libc::openpty(
            &mut m,
            &mut s,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ))?;
        (File::from_raw_fd(m), File::from_raw_fd(s))
    };
    // SAFETY: both files remain owned here. Only modify initialized termios.
    unsafe {
        for fd in [m, s] {
            check(libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC))?;
        }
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
    // Compute limits in the parent. After fork only use signal-safe calls.
    #[cfg(target_os = "linux")]
    let last_signal = libc::SIGRTMAX();
    #[cfg(target_os = "macos")]
    let last_signal = 31;
    let limit = descriptor_limit()?;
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
            #[cfg(target_os = "linux")]
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) == 0
            {
                return Ok(());
            }
            for fd in 3..limit {
                if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() != Some(libc::EBADF) {
                        return Err(error);
                    }
                }
            }
            Ok(())
        });
    }
    Ok((master, command))
}
