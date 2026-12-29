// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Observe the directories traversed and the opened files themselves.
//! A watch only invalidates a snapshot. It grants no permission to connect.
use std::{
    collections::HashSet,
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd},
    os::unix::fs::MetadataExt,
};

struct Queue {
    queue: File,
    // Keep the original objects alive even if their names are replaced.
    sources: Vec<File>,
    ids: HashSet<(u64, u64)>,
}

#[derive(Default)]
pub(crate) struct Changes(Option<Queue>);

impl Changes {
    pub(super) fn watch(&mut self, file: &File) -> io::Result<()> {
        if self.0.is_none() {
            self.0 = Some(Queue::empty()?);
        }
        let queue = self.0.as_mut().unwrap();
        let meta = file.metadata()?;
        if !queue.ids.insert((meta.dev(), meta.ino())) {
            return Ok(());
        }
        if queue.ids.len() > 1024 {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        queue.register(file.try_clone()?)
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }
    pub(crate) fn valid(&self) -> bool {
        self.0.as_ref().is_none_or(Queue::valid)
    }
}

impl Queue {
    fn empty() -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        // SAFETY: returns an owned event queue or -1.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        #[cfg(target_os = "macos")]
        // SAFETY: returns an owned event queue or -1.
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fresh, exclusively owned queue descriptor.
        let queue = unsafe { File::from_raw_fd(fd) };
        #[cfg(target_os = "macos")]
        // SAFETY: set close-on-exec on the owned queue.
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            queue,
            sources: Vec::new(),
            ids: HashSet::new(),
        })
    }

    #[cfg(target_os = "linux")]
    fn register(&mut self, file: File) -> io::Result<()> {
        let path = std::ffi::CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let mask = libc::IN_MODIFY
            | libc::IN_ATTRIB
            | libc::IN_CREATE
            | libc::IN_DELETE
            | libc::IN_DELETE_SELF
            | libc::IN_MOVE
            | libc::IN_MOVE_SELF;
        // SAFETY: the descriptor stays open until after the watch is removed.
        if unsafe { libc::inotify_add_watch(self.queue.as_raw_fd(), path.as_ptr(), mask) } < 0 {
            return Err(io::Error::last_os_error());
        }
        self.sources.push(file);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn register(&mut self, file: File) -> io::Result<()> {
        let event = libc::kevent {
            ident: file.as_raw_fd() as _,
            filter: libc::EVFILT_VNODE,
            flags: libc::EV_ADD | libc::EV_ONESHOT,
            fflags: libc::NOTE_DELETE
                | libc::NOTE_WRITE
                | libc::NOTE_EXTEND
                | libc::NOTE_ATTRIB
                | libc::NOTE_LINK
                | libc::NOTE_RENAME
                | libc::NOTE_REVOKE,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: kevent copies the registration and returns no events here.
        if unsafe {
            libc::kevent(
                self.queue.as_raw_fd(),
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
        self.sources.push(file);
        Ok(())
    }

    /// Never consume notifications. Any change, overflow or queue error
    /// invalidates the entire snapshot; a new read needs a new watch.
    fn valid(&self) -> bool {
        let mut fd = libc::pollfd {
            fd: self.queue.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: zero-time poll of one live queue.
        unsafe { libc::poll(&mut fd, 1, 0) == 0 }
    }
}
