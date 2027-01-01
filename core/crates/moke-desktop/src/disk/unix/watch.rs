// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::sync::Arc;

pub(super) fn arm(folder: &File) -> Result<File> {
    crate::config::Changes::directory_events(folder).map_err(|_| Error::Unsupported)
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

pub(super) fn wait(queue: File, work: &Work) -> Result<()> {
    let queue = Arc::new(queue);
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
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error.into());
        }
    }
}
