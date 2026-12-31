// Copyright (C) 2026 郑州墨客智能科技有限公司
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

/// The name of a process group is that of its first process. In a pipeline that one may have
/// ended before the others, which are children of the shell as well.
pub(super) fn name(group: i32, shell: u32) -> Option<String> {
    program(group).or_else(|| members(group, shell).into_iter().find_map(program))
}

#[cfg(target_os = "linux")]
fn program(pid: i32) -> Option<String> {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = name.trim_end_matches('\n');
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(target_os = "linux")]
fn members(group: i32, shell: u32) -> Vec<i32> {
    let children = std::fs::read_to_string(format!("/proc/{shell}/task/{shell}/children"));
    let children = children.unwrap_or_default();
    let pids = children.split_whitespace().filter_map(|pid| pid.parse().ok());
    // SAFETY: only asks for the group of a process, which may have ended.
    pids.filter(|pid| unsafe { libc::getpgid(*pid) } == group).collect()
}

#[cfg(target_os = "macos")]
fn program(pid: i32) -> Option<String> {
    let mut name = [0u8; 64];
    // SAFETY: the kernel writes at most as many bytes as there are.
    let n = unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) };
    let name = name.get(..usize::try_from(n).ok()?)?;
    (!name.is_empty()).then(|| String::from_utf8_lossy(name).into_owned())
}

#[cfg(target_os = "macos")]
fn members(group: i32, _: u32) -> Vec<i32> {
    let mut pids = [0i32; 32];
    let size = size_of_val(&pids) as libc::c_int;
    // SAFETY: the kernel writes at most size bytes and says how many processes that are.
    let n = unsafe { libc::proc_listpgrppids(group, pids.as_mut_ptr().cast(), size) };
    let n = usize::try_from(n).unwrap_or_default().min(pids.len());
    pids[..n].iter().copied().filter(|pid| *pid > 0).collect()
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
