// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Collect only the configuration files named by the two roots. All file
//! work runs outside the window thread and the storage executor.
mod access;
use super::{folder, profile, token, wide};
#[cfg(test)]
use crate::config::Snapshot;
use crate::config::{
    Roots,
    reader::{Role, io_error},
};
use crate::remote::Result;
use moke_domain::ssh_config_component;
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::{Mutex, PoisonError, mpsc},
};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, WAIT_TIMEOUT},
    Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible},
    Storage::FileSystem::*,
    System::{
        SystemInformation::{ComputerNameNetBIOS, GetComputerNameExW},
        Threading::WaitForSingleObject,
    },
    UI::Shell::FOLDERID_ProgramData,
};

/// An isolated run can opt into a process-specific test pipe. Never
/// discover a personal agent or fall back to another provider here.
pub(crate) fn isolated_agent() -> moke_ssh::Agent {
    #[cfg(debug_assertions)]
    {
        let pipe = PathBuf::from(format!(r"\\.\pipe\moke-test-ssh-{}", std::process::id()));
        if std::env::var_os("SSH_AUTH_SOCK").as_deref() == Some(pipe.as_os_str()) {
            return moke_ssh::Agent::Path(pipe);
        }
    }
    moke_ssh::Agent::Disabled
}

fn account() -> Result<String> {
    let mut name = [0u16; 512];
    let mut host = [0u16; 256];
    let mut n = name.len() as u32;
    let mut h = host.len() as u32;
    // SAFETY: both buffers have exactly the lengths supplied in code units.
    unsafe {
        if !GetUserNameExW(NameSamCompatible, name.as_mut_ptr(), &mut n)
            || GetComputerNameExW(ComputerNameNetBIOS, host.as_mut_ptr(), &mut h) == 0
        {
            return Err("read");
        }
    }
    let name = String::from_utf16(&name[..n as usize]).map_err(|_| "read")?;
    let host = String::from_utf16(&host[..h as usize]).map_err(|_| "read")?;
    match name.split_once('\\') {
        Some((domain, user)) if domain.eq_ignore_ascii_case(&host) => Ok(user.into()),
        _ if !name.is_empty() => Ok(name),
        _ => Err("read"),
    }
}

fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or("unsupported")
}

fn matches_root(path: &Path, root: &Path) -> bool {
    let mut parts = path.components();
    root.components().all(|part| {
        parts
            .next()
            .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(part.as_os_str()))
    }) && parts.next().is_some()
}

impl Roots {
    pub(crate) fn new(target: Option<PathBuf>) -> Result<(Self, String)> {
        let (home, system, user, isolated) = match target {
            Some(root) => (
                root.clone(),
                root.join("ProgramData/ssh"),
                "test".to_owned(),
                true,
            ),
            None => (
                profile().map_err(|_| "read")?,
                folder(&FOLDERID_ProgramData)
                    .map_err(|_| "read")?
                    .join("ssh"),
                account()?,
                false,
            ),
        };
        for path in [&home, &system] {
            let Some(Component::Prefix(prefix)) = path.components().next() else {
                return Err("unsupported");
            };
            let Prefix::Disk(drive) = prefix.kind() else {
                return Err("unsupported");
            };
            let mut name = [0u16; 1024];
            // Query the local drive mapping before touching any directory.
            let tag = wide(format!("{}:", char::from(drive)).as_ref());
            // SAFETY: both buffers are live and the drive name is terminated.
            let n = unsafe { QueryDosDeviceW(tag.as_ptr(), name.as_mut_ptr(), name.len() as u32) };
            if n == 0
                || !String::from_utf16_lossy(&name[..n as usize])
                    .starts_with(r"\Device\HarddiskVolume")
            {
                return Err("unsupported");
            }
        }
        Ok((
            Self {
                home,
                system,
                isolated,
            },
            user,
        ))
    }
    pub fn display(&self, path: &str) -> String {
        let p = Path::new(path);
        match p.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
            Err(_) => path.replace('\\', "/"),
        }
    }
    /// Lexical filter for listing cards without filesystem access. Scan
    /// verifies the actual directories before using a different spelling.
    pub fn candidate(&self, path: &Path, system: bool) -> Result<&Path> {
        let root = if system { &self.system } else { &self.home };
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
            || !path.is_absolute()
            || !matches_root(path, root)
            || path.components().count() > 64
        {
            return Err("unsupported");
        }
        for part in path.components() {
            match part {
                Component::Normal(s) => {
                    let name = s.to_str().ok_or("unsupported")?;
                    let stem = name
                        .split('.')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_uppercase();
                    if name.contains(':')
                        || name.ends_with([' ', '.'])
                        || matches!(
                            stem.as_str(),
                            "NUL" | "CON" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
                        )
                        || (stem.len() == 4
                            && (stem.starts_with("COM") || stem.starts_with("LPT"))
                            && stem.as_bytes()[3].is_ascii_digit())
                    {
                        return Err("unsupported");
                    }
                }
                Component::ParentDir => return Err("unsupported"),
                _ => (),
            }
        }
        Ok(root)
    }

    pub(crate) fn is_system(&self, path: &Path) -> bool {
        matches_root(path, &self.system)
    }
}

/// Only paths frozen for this login may be used, including public keys and
/// adjacent certificates. Check again on the very handle returned to SSH.
pub(crate) struct Approved {
    paths: HashMap<PathBuf, PathBuf>,
    changes: Changes,
}
impl Approved {
    pub fn valid(&self) -> bool {
        self.changes.valid()
    }
    pub fn open(&self, path: &Path) -> io::Result<File> {
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
        if !self.valid() {
            return Err(denied());
        }
        let root = self.paths.get(path).ok_or_else(denied)?;
        let mut scan = Scan::default();
        let path = scan.normalize(path, root).map_err(|_| denied())?;
        let parent = path.parent().ok_or_else(denied)?;
        if !scan.folder(parent).map_err(|_| denied())? {
            return Err(io::ErrorKind::NotFound.into());
        }
        let file = read_checked(&path)?;
        if !self.valid() {
            return Err(denied());
        }
        Ok(file)
    }
}

fn read_checked(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    ordinary(&file)
        .and_then(|_| access::check(&file, false))
        .map_err(|_| io::Error::from(io::ErrorKind::PermissionDenied))?;
    Ok(file)
}

/// Keep the install directory pinned while checking its launcher. Neither
/// component may redirect discovery or be replaceable by another account.
pub(super) fn check_launcher(directory: &Path, script: &str) -> io::Result<()> {
    let dir = OpenOptions::new()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(directory)?;
    let info = dir.metadata()?;
    if !info.is_dir()
        || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || access::check(&dir, true).is_err()
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    read_checked(&directory.join(script))?;
    Ok(())
}

/// Windows cancels the pending request of a notification when the thread that asked for it ends, and
/// signals the handle as if the directory had changed. Configurations are read on pool threads that
/// end after a few idle seconds, so one thread that lasts as long as the process asks for all of them.
/// It is started again when it did not start or has ended.
#[derive(Default)]
struct Watcher(Mutex<Option<mpsc::Sender<Ask>>>);
type Ask = (Vec<u16>, u32, mpsc::Sender<isize>);

impl Watcher {
    fn first_change(
        &self,
        path: &Path,
        flags: u32,
        start: impl Fn(mpsc::Receiver<Ask>) -> io::Result<()>,
    ) -> Option<isize> {
        // A thread that ends with the request still in its queue never answers.
        for _ in 0..2 {
            let (reply, handle) = mpsc::channel();
            self.send((wide(path.as_os_str()), flags, reply), &start)?;
            if let Ok(handle) = handle.recv() {
                return usable(handle).then_some(handle);
            }
        }
        None
    }

    fn send(
        &self,
        mut ask: Ask,
        start: impl Fn(mpsc::Receiver<Ask>) -> io::Result<()>,
    ) -> Option<()> {
        let mut asks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = asks.take() {
            match running.send(ask) {
                Ok(()) => {
                    *asks = Some(running);
                    return Some(());
                }
                Err(mpsc::SendError(back)) => ask = back,
            }
        }
        let (started, asked) = mpsc::channel();
        start(asked).ok()?;
        started.send(ask).ok()?;
        *asks = Some(started);
        Some(())
    }

    fn serve(
        asked: mpsc::Receiver<Ask>,
        open: impl Fn(&[u16], u32) -> isize,
        close: impl Fn(isize),
    ) {
        for (path, flags, reply) in asked {
            let handle = open(&path, flags);
            // An open notification keeps its directory from being removed or renamed.
            if reply.send(handle).is_err() && usable(handle) {
                close(handle);
            }
        }
    }
}

fn usable(handle: isize) -> bool {
    handle != 0 && handle != INVALID_HANDLE_VALUE as isize
}

fn first_change(path: &Path, flags: u32) -> Option<isize> {
    static WATCHER: Watcher = Watcher(Mutex::new(None));
    WATCHER.first_change(path, flags, |asked| {
        let run = || {
            Watcher::serve(
                asked,
                // SAFETY: a terminated local directory name.
                |path, flags| unsafe {
                    FindFirstChangeNotificationW(path.as_ptr(), 0, flags) as isize
                },
                // SAFETY: a handle that nobody else received.
                |handle| unsafe {
                    FindCloseChangeNotification(handle as _);
                },
            )
        };
        let thread = std::thread::Builder::new().name("config-watch".into());
        thread.spawn(run).map(drop)
    })
}

/// A signalled handle stays signalled. The old generation can never become valid again.
#[derive(Default)]
pub(crate) struct Changes(HashMap<(PathBuf, u32), isize>);
impl Changes {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn watch(&mut self, path: &Path) -> Result<()> {
        self.watch_for(
            path,
            FILE_NOTIFY_CHANGE_DIR_NAME
                | FILE_NOTIFY_CHANGE_FILE_NAME
                | FILE_NOTIFY_CHANGE_LAST_WRITE
                | FILE_NOTIFY_CHANGE_SIZE
                | FILE_NOTIFY_CHANGE_SECURITY,
        )
    }

    // A missing directory can only appear through a name change. Watching
    // writes in the nearest existing ancestor would also invalidate login
    // when an unrelated directory, including the trust store, is updated.
    fn watch_missing(&mut self, path: &Path) -> Result<()> {
        self.watch_for(
            path,
            FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_FILE_NAME,
        )
    }

    fn watch_for(&mut self, path: &Path, flags: u32) -> Result<()> {
        let key = (path.to_owned(), flags);
        if self.0.contains_key(&key) {
            return Ok(());
        }
        if self.0.len() >= 64 {
            return Err("too_large");
        }
        // The returned notification is owned here until the last snapshot is dropped.
        self.0.insert(key, first_change(path, flags).ok_or("read")?);
        Ok(())
    }
    pub fn valid(&self) -> bool {
        // SAFETY: notification handles live as long as self. A zero timeout never waits for disk.
        self.0
            .values()
            .all(|h| unsafe { WaitForSingleObject(*h as _, 0) == WAIT_TIMEOUT })
    }
}
impl Drop for Changes {
    fn drop(&mut self) {
        for h in self.0.values() {
            // SAFETY: only FindFirstChangeNotificationW creates these handles.
            unsafe {
                FindCloseChangeNotification(*h as _);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Scan {
    roles: HashMap<String, Role>,
    ids: HashMap<(u32, u32, u32), Role>,
    folders: HashMap<PathBuf, File>,
    pub(crate) changes: Changes,
    approved: HashMap<PathBuf, PathBuf>,
    visited: usize,
}

fn ordinary(file: &File) -> Result<(u32, u32, u32)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle throughout this synchronous query.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err("read");
    }
    if info.nNumberOfLinks != 1
        || info.dwFileAttributes
            & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE)
            != 0
    {
        return Err("permission");
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

fn directory_id(directory: &File) -> Result<(u64, [u8; 16])> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the directory handle stays open and the buffer matches FileIdInfo.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            directory.as_raw_handle(),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 || info.VolumeSerialNumber == 0 || info.FileId.Identifier == [0; 16] {
        return Err("permission");
    }
    Ok((info.VolumeSerialNumber, info.FileId.Identifier))
}

impl Scan {
    /// Resolve case variants one component at a time, always from the pinned,
    /// approved parent. A case-sensitive sibling must never supply a child.
    pub(crate) fn normalize(&mut self, path: &Path, root: &Path) -> Result<PathBuf> {
        if path.starts_with(root) {
            return Ok(path.to_owned());
        }
        let mut remaining = path.components();
        let mut expected = PathBuf::new();
        for part in root.components() {
            let supplied = remaining.next().ok_or("unsupported")?;
            expected.push(part);
            if part != supplied {
                let variant = expected.with_file_name(supplied);
                if !self.folder(&expected)?
                    || !self.folder(&variant)?
                    || directory_id(&self.folders[&expected])?
                        != directory_id(&self.folders[&variant])?
                {
                    return Err("permission");
                }
            }
        }
        Ok(expected.join(remaining.as_path()))
    }

    /// Pin each ancestor until enumeration and reading finish. Opening a
    /// reparse point itself avoids following a redirect before authorization.
    fn folder(&mut self, path: &Path) -> Result<bool> {
        if self.folders.contains_key(path) {
            return Ok(true);
        }
        if let Some(parent) = path.parent()
            && !self.folder(parent)?
        {
            return Ok(false);
        }
        let mut options = OpenOptions::new();
        options
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
        let f = match options.open(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if let Some(parent) = path.parent() {
                    self.changes.watch_missing(parent)?
                }
                return Ok(false);
            }
            other => other.map_err(io_error)?,
        };
        let info = f.metadata().map_err(io_error)?;
        if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("permission");
        }
        self.folders.insert(path.to_owned(), f);
        Ok(true)
    }

    pub(crate) fn check_path(&mut self, path: &Path, root: &Path, role: Role) -> Result<bool> {
        self.approved.insert(path.to_owned(), root.to_owned());
        let path = self.normalize(path, root)?;
        let name = text(&path)?.replace('\\', "/").to_uppercase();
        if self.roles.insert(name, role).is_some_and(|old| old != role) {
            return Err("permission");
        }
        let parent = path.parent().ok_or("unsupported")?;
        if !self.folder(parent)? {
            return Ok(false);
        }
        self.changes.watch(parent)?;
        match OpenOptions::new()
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
        {
            Ok(file) => {
                let id = ordinary(&file)?;
                if self.ids.insert(id, role).is_some_and(|old| old != role) {
                    return Err("permission");
                }
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io_error(e)),
        }
    }
    pub(crate) fn expand(&mut self, pattern: &Path, _root: &Path) -> Result<Vec<PathBuf>> {
        let Some((index, _)) = pattern
            .components()
            .enumerate()
            .find(|(_, p)| p.as_os_str().to_string_lossy().contains(['*', '?']))
        else {
            return Ok(vec![pattern.to_owned()]);
        };
        let dir: PathBuf = pattern.components().take(index).collect();
        if !self.folder(&dir)? {
            return Ok(vec![]);
        }
        self.changes.watch(&dir)?;
        let name = pattern.components().nth(index).ok_or("unsupported")?;
        let name = name.as_os_str().to_str().ok_or("unsupported")?;
        let suffix: PathBuf = pattern.components().skip(index + 1).collect();
        let mut result = vec![];
        for item in fs::read_dir(&dir).map_err(io_error)? {
            self.visited += 1;
            if self.visited > 32768 {
                return Err("too_large");
            }
            let item = item.map_err(io_error)?;
            let Some(candidate) = item.file_name().to_str().map(str::to_owned) else {
                return Err("unsupported");
            };
            if !ssh_config_component(name, &candidate) {
                continue;
            }
            let ty = item.file_type().map_err(io_error)?;
            if ty.is_symlink() {
                return Err("permission");
            }
            if suffix.as_os_str().is_empty() {
                if ty.is_file() {
                    result.push(item.path())
                }
            } else if ty.is_dir() {
                result.extend(self.expand(&item.path().join(&suffix), _root)?)
            }
        }
        result.sort_by_cached_key(|p| p.as_os_str().to_ascii_lowercase());
        Ok(result)
    }

    pub(crate) fn open_config(
        &mut self,
        path: &Path,
        _root: &Path,
        _system_main: bool,
    ) -> Result<Option<File>> {
        let parent = path.parent().ok_or("unsupported")?;
        if !self.folder(parent)? {
            return Ok(None);
        }
        self.changes.watch(parent)?;
        match read_checked(path) {
            Ok(file) => Ok(Some(file)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(e)),
        }
    }

    pub(crate) fn approve(self) -> Approved {
        Approved {
            paths: self.approved,
            changes: self.changes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moke_ssh::{known_hosts::KnownHosts, local::Identities};
    use std::io::Read;
    use std::sync::Arc;

    #[test]
    fn only_files_in_the_selected_tree_can_supply_a_login() {
        let roots = Roots {
            home: r"C:\Test".into(),
            system: r"C:\Test\ProgramData\ssh".into(),
            isolated: true,
        };
        for name in [
            r"\\other\config",
            r"D:\Test\config",
            r"C:\Test\..\other",
            r"C:\Test\key:stream",
            r"C:\Test\CON.txt",
            r"C:\Test2\key",
            r"C:\TEST",
        ] {
            assert_eq!(roots.candidate(Path::new(name), false), Err("unsupported"));
        }
    }

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Temp {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(crate::new_id().unwrap());
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    /// The signal arrives on the thread that asked for it, a moment after the change.
    fn reported(changes: &Changes) {
        let start = std::time::Instant::now();
        while changes.valid() {
            assert!(start.elapsed().as_secs() < 5, "change not reported");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_missing_system_folder_does_not_watch_unrelated_application_writes() {
        let temp = Temp::new();
        let _store = super::super::storage::Storage::open_profile(&temp.0).unwrap();
        let home = temp.0.join(".moke");
        let ssh = home.join(".ssh");
        let app = home.join(".moke");
        fs::create_dir(&app).unwrap();
        fs::create_dir(&ssh).unwrap();
        fs::write(ssh.join("config"), b"Host box\n IdentityFile none\n").unwrap();
        let snapshot = Snapshot::read(Some(home.clone()), |_| {}).unwrap();
        fs::write(app.join("temporary"), b"synthetic").unwrap();
        fs::rename(app.join("temporary"), app.join("trust.bin")).unwrap();
        assert!(snapshot.changes.valid());
        fs::create_dir(home.join("ProgramData")).unwrap();
        reported(&snapshot.changes);
    }
    // A thread that answers each request with the next number, and lists what it takes back.
    fn numbered(asked: mpsc::Receiver<Ask>, closed: Arc<Mutex<Vec<isize>>>) -> io::Result<()> {
        let next = std::cell::Cell::new(0);
        let open = move |_: &[u16], _| {
            next.set(next.get() + 1);
            next.get()
        };
        let run = move || Watcher::serve(asked, open, |h| closed.lock().unwrap().push(h));
        std::thread::Builder::new().spawn(run).map(drop)
    }

    #[test]
    fn a_watch_thread_that_did_not_start_or_ended_is_started_again() {
        let watcher = Watcher::default();
        let none = Arc::new(Mutex::new(vec![]));
        let ask = |start: &dyn Fn(mpsc::Receiver<Ask>) -> io::Result<()>| {
            watcher.first_change(Path::new("C:/"), 1, start)
        };
        let fails = |_| Err(io::ErrorKind::OutOfMemory.into());
        assert_eq!(ask(&fails), None);
        assert_eq!(ask(&|asked| numbered(asked, none.clone())), Some(1));
        // Still the same thread.
        assert_eq!(ask(&fails), Some(2));

        let watcher = Watcher::default();
        let ends = |asked: mpsc::Receiver<Ask>| {
            drop(asked);
            Ok(())
        };
        assert_eq!(watcher.first_change(Path::new("C:/"), 1, ends), None);
        let starts = |asked| numbered(asked, none.clone());
        assert_eq!(watcher.first_change(Path::new("C:/"), 1, starts), Some(1));

        // Each thread answers once. The next request may still reach its queue.
        let watcher = Watcher::default();
        let once = |asked: mpsc::Receiver<Ask>| {
            let run = move || {
                let (_, _, reply) = asked.recv().unwrap();
                reply.send(5).unwrap();
            };
            std::thread::Builder::new().spawn(run).map(drop)
        };
        for _ in 0..20 {
            assert_eq!(watcher.first_change(Path::new("C:/"), 1, once), Some(5));
        }
    }

    #[test]
    fn a_watch_nobody_waits_for_is_closed_and_a_failed_one_is_not_used() {
        let closed = Mutex::new(vec![]);
        let (asks, asked) = mpsc::channel::<Ask>();
        let answers = [7, 0, INVALID_HANDLE_VALUE as isize];
        for _ in answers {
            // The caller is gone before the answer.
            asks.send((vec![0], 1, mpsc::channel().0)).unwrap();
        }
        drop(asks);
        let next = std::cell::Cell::new(0);
        let open = |_: &[u16], _| {
            next.set(next.get() + 1);
            answers[next.get() - 1]
        };
        Watcher::serve(asked, open, |h| closed.lock().unwrap().push(h));
        assert_eq!(*closed.lock().unwrap(), [7]);
        for failed in [0, INVALID_HANDLE_VALUE as isize] {
            let start = |asked| {
                let run = move || Watcher::serve(asked, |_, _| failed, |_| ());
                std::thread::Builder::new().spawn(run).map(drop)
            };
            let watcher = Watcher::default();
            assert_eq!(watcher.first_change(Path::new("C:/"), 1, start), None);
        }
    }

    #[test]
    fn a_watch_outlives_the_thread_that_read_the_configuration() {
        let temp = Temp::new();
        let _store = super::super::storage::Storage::open_profile(&temp.0).unwrap();
        let home = temp.0.join(".moke");
        let ssh = home.join(".ssh");
        fs::create_dir(&ssh).unwrap();
        fs::write(ssh.join("config"), b"Host box\n IdentityFile none\n").unwrap();
        // Joining waits until Windows has cancelled what the thread left pending.
        let read = std::thread::spawn(move || Snapshot::read(Some(home), |_| {}).unwrap());
        let snapshot = read.join().unwrap();
        assert!(snapshot.changes.valid());
        fs::write(ssh.join("config"), b"Host box\n").unwrap();
        reported(&snapshot.changes);
    }
    #[test]
    fn absolute_paths_can_vary_the_case_of_existing_profile_folders() {
        let temp = Temp::new();
        let _store = super::super::storage::Storage::open_profile(&temp.0).unwrap();
        let home = temp.0.join(".moke");
        let other_case = temp.0.join(".MOKE");
        let ssh = home.join(".ssh");
        let system = home.join("ProgramData/ssh");
        fs::create_dir_all(&ssh).unwrap();
        fs::create_dir_all(&system).unwrap();
        fs::write(ssh.join("box.conf"), b"Host box\n HostName node\n").unwrap();
        let pattern = other_case.join(".ssh/*.conf");
        fs::write(
            ssh.join("config"),
            format!(
                "Include \"{}\"\n",
                pattern.display().to_string().replace('\\', "/")
            ),
        )
        .unwrap();
        fs::write(ssh.join("identity"), b"synthetic").unwrap();
        fs::write(system.join("known"), b"record").unwrap();
        let snapshot = Snapshot::read(Some(home), |_| {}).unwrap();
        assert_eq!(snapshot.files.len(), 2);
        let mut scan = Scan::default();
        assert_eq!(
            scan.normalize(&system.join("known"), &ssh),
            Err("permission")
        );
        let ids = Identities {
            files: Some(vec![other_case.join(".ssh/identity")]),
            ..Default::default()
        };
        let known = KnownHosts {
            files: vec![other_case.join("PROGRAMDATA/SSH/known")],
            alias: None,
        };
        let permit = snapshot.roots.check_credentials(&ids, &known).unwrap();
        for path in [ids.files.unwrap()[0].clone(), known.files[0].clone()] {
            permit.open(&path).unwrap();
        }
    }

    #[test]
    fn credentials_have_one_purpose_and_only_checked_handles_supply_their_bytes() {
        let temp = Temp::new();
        // The storage helper creates a fresh directory with a private inherited ACL.
        let store = super::super::storage::Storage::open_profile(&temp.0).unwrap();
        let (roots, _) = Roots::new(Some(temp.0.join(".moke"))).unwrap();
        let key = roots.home.join("identity");
        let recorded = roots.home.join("recorded");
        fs::write(&key, b"synthetic").unwrap();
        fs::write(&recorded, b"record").unwrap();
        let ids = Identities {
            files: Some(vec![key.clone()]),
            ..Default::default()
        };
        let mut known = KnownHosts {
            files: vec![roots.home.join("IDENTITY.pub")],
            alias: None,
        };
        assert!(matches!(
            roots.check_credentials(&ids, &known),
            Err("permission")
        ));
        known.files = vec![recorded.clone()];
        let permit = roots.check_credentials(&ids, &known).unwrap();
        let mut bytes = Vec::new();
        permit
            .open(&recorded)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, b"record");
        assert_eq!(
            permit.open(&roots.home.join("other")).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        drop(permit);
        drop(store);
    }
}
