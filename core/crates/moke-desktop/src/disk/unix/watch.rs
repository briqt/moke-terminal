// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::sync::Arc;

pub(super) struct Monitor {
    queue: File,
    // A normal read handle would prevent the user ejecting this volume.
    #[cfg(target_os = "macos")]
    _events: File,
}

pub(super) fn arm(dir: &Directory) -> Result<Monitor> {
    #[cfg(target_os = "macos")]
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_EVTONLY)
        .open(&dir.path)?;
    #[cfg(target_os = "linux")]
    let file = folder(&dir.path)?;
    stat(&file, None)?.verify(dir.id)?;
    let queue = crate::config::Changes::directory_events(&file).map_err(|_| Error::Unsupported)?;
    Ok(Monitor {
        queue,
        #[cfg(target_os = "macos")]
        _events: file,
    })
}

#[cfg(target_os = "linux")]
fn event(queue: &File) -> Result<()> {
    use std::io::Read;
    let mut data = [0u8; 4096];
    let mut queue = queue;
    let n = queue.read(&mut data)?;
    if n < size_of::<libc::inotify_event>() {
        return Err(Error::Io);
    }
    // SAFETY: the kernel supplied one full header, possibly unaligned.
    let event = unsafe { std::ptr::read_unaligned(data.as_ptr().cast::<libc::inotify_event>()) };
    if event.mask & (libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_UNMOUNT) != 0 {
        return Err(Error::Missing);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn event(queue: &File) -> Result<()> {
    let mut item = std::mem::MaybeUninit::<libc::kevent>::uninit();
    let now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: read at most one pending notification and no new changes.
    let flags = unsafe {
        let n = libc::kevent(
            queue.as_raw_fd(),
            std::ptr::null(),
            0,
            item.as_mut_ptr(),
            1,
            &now,
        );
        if n != 1 {
            return Err(Error::Io);
        }
        item.assume_init().fflags
    };
    if flags & (libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_REVOKE) != 0 {
        return Err(Error::Missing);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn signal(queue: &File, trigger: bool) -> io::Result<()> {
    let event = libc::kevent {
        ident: 0,
        filter: libc::EVFILT_USER,
        flags: if trigger {
            0
        } else {
            libc::EV_ADD | libc::EV_CLEAR
        },
        fflags: if trigger { libc::NOTE_TRIGGER } else { 0 },
        data: 0,
        udata: std::ptr::null_mut(),
    };
    // SAFETY: only submits one change, without waiting for events.
    if unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            &event,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn wait(monitor: Monitor, work: &Work) -> Result<()> {
    let queue = Arc::new(monitor.queue);
    #[cfg(target_os = "linux")]
    let cancel = {
        // SAFETY: eventfd returns a new owned descriptor on success.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error().into());
        }
        // SAFETY: the new descriptor is exclusively owned here.
        let event: Arc<File> = Arc::new(unsafe { std::os::fd::FromRawFd::from_raw_fd(fd) });
        let sender: Arc<File> = event.clone();
        work.on_cancel(move || {
            // SAFETY: one native u64 is written to a live nonblocking eventfd.
            unsafe {
                libc::eventfd_write(sender.as_raw_fd(), 1);
            }
        })?;
        event
    };
    #[cfg(target_os = "macos")]
    {
        signal(&queue, false)?;
        let sender = queue.clone();
        work.on_cancel(move || {
            let _ = signal(&sender, true);
        })?;
    }
    let watch = |f: &File| libc::pollfd {
        fd: f.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut fds = [
        watch(&queue),
        #[cfg(target_os = "linux")]
        watch(&cancel),
    ];
    loop {
        // SAFETY: the queue and any cancellation descriptor outlive poll.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) };
        work.check()?;
        if n > 0 {
            return event(&queue);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error.into());
        }
    }
}
