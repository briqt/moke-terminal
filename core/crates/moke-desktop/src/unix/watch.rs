// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Watch an explicitly opened private directory and the files read in it.
//! A watch only invalidates a snapshot. It grants no permission to connect.
use std::{
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd},
};

pub struct ConfigWatch {
    queue: File,
    // Keep the original objects alive even if their names are replaced.
    sources: Vec<File>,
}

#[cfg(test)]
impl Default for ConfigWatch {
    fn default() -> Self {
        Self::empty().unwrap()
    }
}

impl ConfigWatch {
    pub fn new(directory: File) -> io::Result<Self> {
        super::storage::check(&directory, true)?;
        let mut watch = Self::empty()?;
        watch.register(directory)?;
        Ok(watch)
    }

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
        })
    }

    /// Register the very descriptor that will supply the snapshot, before
    /// reading it. Watch the parent first to cover atomic replacement.
    pub fn add_file(&mut self, file: &File) -> io::Result<()> {
        super::storage::check(file, false)?;
        self.register(file.try_clone()?)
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
    pub fn valid(&self) -> bool {
        if self.sources.is_empty() {
            return false;
        }
        let mut fd = libc::pollfd {
            fd: self.queue.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: zero-time poll of one live queue.
        unsafe { libc::poll(&mut fd, 1, 0) == 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt},
        time::{Duration, Instant},
    };

    #[test]
    fn replacement_and_in_place_edits_invalidate_the_snapshot() {
        let dir = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("config");
        File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        for replace in [false, true] {
            let mut watch = ConfigWatch::new(File::open(&dir).unwrap()).unwrap();
            watch.add_file(&File::open(&path).unwrap()).unwrap();
            assert!(watch.valid());
            if replace {
                fs::rename(&path, dir.join("moved")).unwrap();
            } else {
                fs::write(&path, b"new").unwrap();
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while watch.valid() {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert!(!watch.valid());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
