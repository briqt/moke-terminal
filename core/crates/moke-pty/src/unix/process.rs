// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::check;
use std::{
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::process::ExitStatusExt,
    },
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
pub(super) fn monitor(pid: u32) -> io::Result<File> {
    // SAFETY: pidfd_open returns an owned descriptor or -1.
    unsafe {
        Ok(File::from_raw_fd(check(
            libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32,
        )?))
    }
}

#[cfg(target_os = "macos")]
pub(super) fn monitor(pid: u32) -> io::Result<File> {
    // SAFETY: the queue takes a copy of the single registration.
    unsafe {
        let queue = File::from_raw_fd(check(libc::kqueue())?);
        check(libc::fcntl(
            queue.as_raw_fd(),
            libc::F_SETFD,
            libc::FD_CLOEXEC,
        ))?;
        let event = libc::kevent {
            ident: pid as _,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        check(libc::kevent(
            queue.as_raw_fd(),
            &event,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        ))?;
        Ok(queue)
    }
}

pub(super) fn status(exit: ExitStatus) -> u32 {
    exit.code()
        .unwrap_or_else(|| 128 + exit.signal().unwrap_or_default()) as u32
}

#[cfg(target_os = "linux")]
pub(super) fn directory(pid: u32) -> Option<std::path::PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .filter(|p| p.is_absolute())
}

#[cfg(target_os = "macos")]
pub(super) fn directory(pid: u32) -> Option<std::path::PathBuf> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::PathBuf};
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: the kernel writes at most size bytes. Check the full result
    // before reading and require a terminator inside the fixed path array.
    let info = unsafe {
        if libc::proc_pidinfo(
            pid as _,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) != size
        {
            return None;
        }
        info.assume_init()
    };
    let bytes = info
        .pvi_cdir
        .vip_path
        .as_flattened()
        .iter()
        .map(|&b| b as u8)
        .collect::<Vec<_>>();
    let end = bytes.iter().position(|&v| v == 0)?;
    let path = PathBuf::from(OsStr::from_bytes(&bytes[..end]));
    path.is_absolute().then_some(path)
}

pub(super) fn foreground(fd: RawFd) -> i32 {
    // SAFETY: the PTY master belongs to the device worker.
    unsafe { libc::tcgetpgrp(fd) }
}

pub(super) fn hangup(
    mut child: Child,
    master: File,
    monitor: Option<File>,
) -> io::Result<ExitStatus> {
    let group = foreground(master.as_raw_fd());
    let pid = child.id() as i32;
    drop(master);
    if let Some(exit) = child.try_wait()? {
        return Ok(exit);
    }
    // SAFETY: only this worker can reap the child. Never target the host
    // group or a foreground group whose session we cannot verify.
    unsafe {
        if group > 1 && group != pid && libc::getsid(group) == pid {
            libc::kill(-group, libc::SIGHUP);
        }
        libc::kill(pid, libc::SIGHUP);
    }
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(exit) = child.try_wait()? {
            return Ok(exit);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let _ = child.kill();
            return child.wait();
        }
        let mut fd = super::pollfd(monitor.as_ref(), libc::POLLIN);
        let timeout = left.as_millis().max(1) as i32;
        // SAFETY: one live pollfd, or -1 on systems without an exit event.
        unsafe {
            libc::poll(
                &mut fd,
                1,
                if fd.fd < 0 { timeout.min(20) } else { timeout },
            )
        };
    }
}
