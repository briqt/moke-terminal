// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether what was read still is what the paths lead to. A signal only tells
//! that something happened. A change of an opened file always ends a snapshot.
//! In a folder on the way it only does when something that was looked up there
//! is not the same any more, for others keep writing beside it. Such a folder
//! is told once until the next look, so no reports pile up while nobody looks.
//! A watch only ends a snapshot. It grants no permission to connect.
use super::paths::{Found, base_metadata, look};
use std::{
    collections::HashMap,
    ffi::{CStr, CString},
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Mutex,
};

enum Kind {
    /// Read or about to be read.
    File,
    /// Passed through or listed.
    Folder {
        /// Every name in it was looked at.
        listed: bool,
        /// What was looked up in it, and what was there.
        found: Vec<(CString, Option<Found>)>,
        /// Who may change what is in it.
        rights: (u32, u32),
        /// Where it was opened, unless it was looked up in another folder.
        path: Option<PathBuf>,
    },
}

fn rights(folder: &File) -> io::Result<(u32, u32)> {
    let meta = folder.metadata()?;
    Ok((meta.mode(), meta.uid()))
}

fn id(meta: &std::fs::Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

struct Source {
    // Keeps the object itself, so that its number cannot come up again.
    file: File,
    kind: Kind,
}

/// What happened to one of the sources.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Event {
    /// Something in a folder came, went or changed its attributes.
    Inside,
    /// The object itself changed, or nobody knows what did.
    Itself,
}

struct Queue {
    queue: File,
    sources: Vec<Source>,
    ids: HashMap<(u64, u64), usize>,
    /// The source of each watch. A folder and a file never share one.
    #[cfg(target_os = "linux")]
    watches: HashMap<i32, usize>,
    changed: bool,
}

#[derive(Default)]
pub(crate) struct Changes(Option<Mutex<Queue>>);

impl Changes {
    /// A single folder, consumed on the first event. The caller keeps the
    /// folder descriptor open until the queue is dropped.
    pub(crate) fn directory_events(folder: &File) -> io::Result<File> {
        let mut queue = Queue::empty()?;
        #[cfg(target_os = "macos")]
        queue.register(folder, true, 0)?;
        #[cfg(target_os = "linux")]
        queue.watch(
            folder,
            libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVE | libc::IN_MODIFY | libc::IN_ONESHOT,
            0,
        )?;
        Ok(queue.queue)
    }

    pub(super) fn file(&mut self, file: &File) -> io::Result<()> {
        self.queue()?.add(file, false).map(|_| ())
    }

    pub(super) fn folder(&mut self, folder: &File) -> io::Result<()> {
        self.queue()?.add(folder, true).map(|_| ())
    }

    /// The folder that a walk starts from.
    pub(super) fn base(&mut self, folder: &File, at: &Path) -> io::Result<()> {
        let queue = self.queue()?;
        let index = queue.add(folder, true)?;
        if let Kind::Folder { path, .. } = &mut queue.sources[index].kind {
            *path = Some(at.to_owned());
        }
        Ok(())
    }

    /// Looks `name` up in a folder, and from then on whether it stays the same.
    pub(super) fn look(&mut self, folder: &File, name: &CStr) -> io::Result<Option<Found>> {
        let queue = self.queue()?;
        let index = queue.add(folder, true)?;
        // Watched before, so that no change falls in between.
        let now = look(folder, name)?;
        let Kind::Folder { found, .. } = &mut queue.sources[index].kind else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        match found.iter().find(|(known, _)| known.as_c_str() == name) {
            Some((_, before)) => queue.changed |= *before != now,
            None => found.push((name.to_owned(), now.clone())),
        }
        Ok(now)
    }

    /// For a folder whose names are all read.
    pub(super) fn listing(&mut self, folder: &File) -> io::Result<()> {
        let queue = self.queue()?;
        let index = queue.add(folder, true)?;
        if let Kind::Folder { listed, .. } = &mut queue.sources[index].kind {
            *listed = true;
        }
        Ok(())
    }

    fn queue(&mut self) -> io::Result<&mut Queue> {
        if self.0.is_none() {
            self.0 = Some(Mutex::new(Queue::empty()?));
        }
        let queue = self.0.as_mut().unwrap();
        Ok(queue.get_mut().unwrap_or_else(|e| e.into_inner()))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// Once it is not, it never is again. Costs a poll as long as nothing
    /// happened, and else one look at each name that was looked up in the
    /// folders that something happened in, however much it was.
    pub(crate) fn valid(&self) -> bool {
        self.0
            .as_ref()
            .is_none_or(|queue| queue.lock().unwrap_or_else(|e| e.into_inner()).valid())
    }
}

#[cfg(all(test, target_os = "linux"))]
impl Changes {
    /// The bytes of the reports that nobody has read yet.
    pub(crate) fn waiting(&self) -> usize {
        let queue = self.0.as_ref().unwrap().lock().unwrap();
        let mut bytes: libc::c_int = 0;
        // SAFETY: writes one integer.
        let result = unsafe { libc::ioctl(queue.queue.as_raw_fd(), libc::FIONREAD, &mut bytes) };
        assert_eq!(result, 0);
        bytes as usize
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
            ids: HashMap::new(),
            #[cfg(target_os = "linux")]
            watches: HashMap::new(),
            changed: false,
        })
    }

    fn add(&mut self, file: &File, folder: bool) -> io::Result<usize> {
        let id = id(&file.metadata()?);
        if let Some(&index) = self.ids.get(&id) {
            return Ok(index);
        }
        if self.sources.len() >= 1024 {
            return Err(io::ErrorKind::OutOfMemory.into());
        }
        let index = self.sources.len();
        let file = file.try_clone()?;
        self.register(&file, folder, index)?;
        let kind = if folder {
            Kind::Folder {
                listed: false,
                found: Vec::new(),
                rights: rights(&file)?,
                path: None,
            }
        } else {
            Kind::File
        };
        self.sources.push(Source { file, kind });
        self.ids.insert(id, index);
        Ok(index)
    }

    fn valid(&mut self) -> bool {
        if !self.changed {
            self.changed = self.differs();
        }
        !self.changed
    }

    /// Without a clear answer it does.
    fn differs(&mut self) -> bool {
        let Ok(events) = self.events() else {
            return true;
        };
        events
            .into_iter()
            .any(|(index, event)| event == Event::Itself || !self.unchanged(index).unwrap_or(false))
    }

    /// Whether a folder that something happened in still has what was found there.
    fn unchanged(&mut self, index: usize) -> io::Result<bool> {
        #[cfg(target_os = "linux")]
        self.again(index)?;
        let source = &self.sources[index];
        let Kind::Folder {
            listed: false,
            found,
            rights: before,
            path,
        } = &source.kind
        else {
            return Ok(false);
        };
        if rights(&source.file)? != *before {
            return Ok(false);
        }
        if let Some(path) = path
            && id(&base_metadata(path)?) != id(&source.file.metadata()?)
        {
            return Ok(false);
        }
        for (name, before) in found {
            if look(&source.file, name)? != *before {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// From before the look, so that no change falls in between.
    #[cfg(target_os = "linux")]
    fn again(&mut self, index: usize) -> io::Result<()> {
        let file = self.sources[index].file.try_clone()?;
        self.register(&file, true, index)
    }

    #[cfg(target_os = "linux")]
    fn register(&mut self, file: &File, folder: bool, index: usize) -> io::Result<()> {
        let mask = if folder {
            libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVE | libc::IN_ONESHOT
        } else {
            libc::IN_MODIFY
        };
        self.watch(file, mask, index)
    }

    #[cfg(target_os = "linux")]
    fn watch(&mut self, file: &File, mask: u32, index: usize) -> io::Result<()> {
        let path = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let mask = mask | libc::IN_ATTRIB | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
        // SAFETY: the path is terminated and the descriptor stays open as long as the queue.
        let watch = unsafe { libc::inotify_add_watch(self.queue.as_raw_fd(), path.as_ptr(), mask) };
        if watch < 0 {
            return Err(io::Error::last_os_error());
        }
        self.watches.insert(watch, index);
        Ok(())
    }

    /// Everything since the last time, once for each source.
    #[cfg(target_os = "linux")]
    fn events(&mut self) -> io::Result<HashMap<usize, Event>> {
        const HEAD: usize = size_of::<libc::inotify_event>();
        let mut events = HashMap::new();
        let mut buffer = [0u8; 16 * 1024];
        loop {
            // SAFETY: reads at most the size of the buffer from the owned queue.
            let n = unsafe {
                libc::read(
                    self.queue.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                )
            };
            if n < 0 {
                let error = io::Error::last_os_error();
                match error.kind() {
                    io::ErrorKind::WouldBlock => return Ok(events),
                    io::ErrorKind::Interrupted => continue,
                    _ => return Err(error),
                }
            }
            let mut rest = &buffer[..n as usize];
            while !rest.is_empty() {
                let head = rest.get(..HEAD).ok_or(io::ErrorKind::InvalidData)?;
                // SAFETY: the kernel wrote a whole header there, of plain numbers. The buffer
                // need not be aligned for it.
                let head: libc::inotify_event =
                    unsafe { std::ptr::read_unaligned(head.as_ptr().cast()) };
                rest = rest
                    .get(HEAD + head.len as usize..)
                    .ok_or(io::ErrorKind::InvalidData)?;
                let gone = head.mask & libc::IN_IGNORED != 0;
                let index = if gone {
                    self.watches.remove(&head.wd)
                } else {
                    self.watches.get(&head.wd).copied()
                };
                // Unknown when the queue ran over.
                let index = index.ok_or(io::ErrorKind::InvalidData)?;
                // Only what happens inside comes with a name. A watch that is used up is told
                // after what used it up. If it was set again in between, it is gone all the same.
                let event = if gone || head.len != 0 {
                    Event::Inside
                } else {
                    Event::Itself
                };
                let known = events.entry(index).or_insert(event);
                *known = event.max(*known);
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn register(&mut self, file: &File, _folder: bool, index: usize) -> io::Result<()> {
        let event = libc::kevent {
            ident: file.as_raw_fd() as _,
            filter: libc::EVFILT_VNODE,
            // Told once however often it happens, until the next look.
            flags: libc::EV_ADD | libc::EV_CLEAR,
            fflags: libc::NOTE_DELETE
                | libc::NOTE_WRITE
                | libc::NOTE_EXTEND
                | libc::NOTE_ATTRIB
                | libc::NOTE_LINK
                | libc::NOTE_RENAME
                | libc::NOTE_REVOKE,
            data: 0,
            udata: index as *mut libc::c_void,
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
        Ok(())
    }

    /// Everything since the last time, once for each source.
    #[cfg(target_os = "macos")]
    fn events(&mut self) -> io::Result<HashMap<usize, Event>> {
        // Entries written to a folder, and folders in it.
        const INSIDE: u32 = libc::NOTE_WRITE | libc::NOTE_EXTEND | libc::NOTE_LINK;
        let now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let mut events = HashMap::new();
        // One call tells each source once at most, so there is room for all of them.
        let mut buffer = Vec::<libc::kevent>::with_capacity(self.sources.len());
        // SAFETY: writes at most as many events as there is room for, without waiting, and says
        // how many.
        unsafe {
            let n = libc::kevent(
                self.queue.as_raw_fd(),
                std::ptr::null(),
                0,
                buffer.as_mut_ptr(),
                self.sources.len() as i32,
                &now,
            );
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            buffer.set_len(n as usize);
        }
        for event in buffer {
            if event.flags & libc::EV_ERROR != 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let what = if event.fflags & !INSIDE == 0 {
                Event::Inside
            } else {
                Event::Itself
            };
            events.insert(event.udata as usize, what);
        }
        Ok(events)
    }
}
