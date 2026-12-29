// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Collect only the configuration files named by the two roots. All file
//! work runs outside the window thread and the storage executor.
mod access;
use super::{folder, profile, token, wide};
use crate::config::{Roots, Snapshot};
use crate::remote::Result;
use moke_domain::{SshConfigContext, SshConfigFile, ssh_config_component, ssh_config_includes};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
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

// Match the parser budget. Also bound directory expansion, including empty files.
const LIMIT: usize = 1 << 20;
const DEPTH: usize = 16;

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
    fn new(target: Option<PathBuf>) -> Result<(Self, String)> {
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

    /// Check the actual paths on the blocking worker only when a card is
    /// opened. No key or host record is read to list a card.
    pub fn check_credentials(
        &self,
        keys: &moke_ssh::local::Identities,
        known: &moke_ssh::known_hosts::KnownHosts,
    ) -> Result<Arc<Approved>> {
        let mut scan = Scan::default();
        let keys = keys.files.as_ref().unwrap_or(&keys.defaults);
        if keys.len() + known.files.len() > 256 {
            return Err("too_large");
        }
        for path in keys {
            let root = self.candidate(path, false)?;
            let public = path.extension().is_some_and(|ext| ext == "pub");
            scan.check_path(
                path,
                root,
                if public { Role::Public } else { Role::Private },
            )?;
            let suffix = |base: &Path, tail: &str| {
                let mut name = base.as_os_str().to_owned();
                name.push(tail);
                PathBuf::from(name)
            };
            if !public {
                scan.check_path(&suffix(path, ".pub"), root, Role::Public)?
            }
            let base = if public {
                path.with_extension("")
            } else {
                path.clone()
            };
            scan.check_path(&suffix(&base, "-cert.pub"), root, Role::Certificate)?;
        }
        for path in &known.files {
            let root = self.candidate(path, matches_root(path, &self.system))?;
            scan.check_path(path, root, Role::Host)?;
        }
        Ok(Arc::new(Approved {
            paths: scan.approved,
            changes: scan.changes,
        }))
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

/// A signalled handle stays signalled. The old generation can never become valid again.
#[derive(Default)]
pub(crate) struct Changes(HashMap<(PathBuf, u32), isize>);
impl Changes {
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
        // SAFETY: a terminated local directory name. The returned notification
        // is owned here until the last snapshot is dropped.
        let handle =
            unsafe { FindFirstChangeNotificationW(wide(path.as_os_str()).as_ptr(), 0, flags) };
        if handle == INVALID_HANDLE_VALUE {
            return Err("read");
        }
        self.0.insert(key, handle as isize);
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Host,
    Private,
    Public,
    Certificate,
}

#[derive(Default)]
struct Scan {
    roles: HashMap<String, Role>,
    ids: HashMap<(u32, u32, u32), Role>,
    folders: HashMap<PathBuf, File>,
    changes: Changes,
    seen: HashSet<PathBuf>,
    approved: HashMap<PathBuf, PathBuf>,
    bytes: usize,
    visited: usize,
}

fn io_error(err: io::Error) -> &'static str {
    if err.kind() == io::ErrorKind::PermissionDenied {
        "permission"
    } else {
        "read"
    }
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
    fn normalize(&mut self, path: &Path, root: &Path) -> Result<PathBuf> {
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

    fn check_path(&mut self, path: &Path, root: &Path, role: Role) -> Result<()> {
        self.approved.insert(path.to_owned(), root.to_owned());
        let path = self.normalize(path, root)?;
        let name = text(&path)?.replace('\\', "/").to_uppercase();
        if self.roles.insert(name, role).is_some_and(|old| old != role) {
            return Err("permission");
        }
        let parent = path.parent().ok_or("unsupported")?;
        if !self.folder(parent)? {
            return Ok(());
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
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_error(e)),
        }
    }
    fn expand(&mut self, pattern: &Path) -> Result<Vec<PathBuf>> {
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
                result.extend(self.expand(&item.path().join(&suffix))?)
            }
        }
        result.sort_by_cached_key(|p| p.as_os_str().to_ascii_lowercase());
        Ok(result)
    }

    fn file(
        &mut self,
        roots: &Roots,
        path: PathBuf,
        system: bool,
        depth: usize,
        files: &mut Vec<SshConfigFile>,
    ) -> Result<()> {
        let path = self.normalize(&path, roots.candidate(&path, system)?)?;
        if depth > DEPTH || !self.seen.insert(path.clone()) {
            return Ok(());
        }
        if self.seen.len() > 512 {
            return Err("too_large");
        }
        let parent = path.parent().ok_or("unsupported")?;
        if !self.folder(parent)? {
            return Ok(());
        }
        self.changes.watch(parent)?;
        let mut f = match read_checked(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other.map_err(io_error)?,
        };
        let mut bytes = Vec::new();
        f.by_ref()
            .take((LIMIT - self.bytes + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        self.bytes += bytes.len();
        if self.bytes > LIMIT {
            return Err("too_large");
        }
        let patterns = ssh_config_includes(
            &bytes,
            text(&roots.home)?,
            system.then_some(text(&roots.system)?),
        );
        files.push(SshConfigFile {
            name: text(&path)?.to_owned(),
            content: bytes,
        });
        for pattern in patterns {
            let pattern = Path::new(&pattern);
            let pattern = self.normalize(pattern, roots.candidate(pattern, system)?)?;
            for candidate in self.expand(&pattern)? {
                self.file(roots, candidate, system, depth + 1, files)?;
            }
        }
        Ok(())
    }
}

impl Snapshot {
    pub fn read(target: Option<PathBuf>, observe: impl FnOnce(Arc<Changes>)) -> Result<Self> {
        let (roots, username) = Roots::new(target)?;
        let mut scan = Scan::default();
        let mut context = SshConfigContext {
            home: text(&roots.home)?.to_owned(),
            local_user: username.clone(),
            username,
            system: vec![],
        };
        let mut files = vec![];
        let result = scan
            .file(&roots, roots.home.join(".ssh/config"), false, 1, &mut files)
            .and_then(|()| {
                scan.file(
                    &roots,
                    roots.system.join("ssh_config"),
                    true,
                    1,
                    &mut context.system,
                )
            });
        let changes = Arc::new(scan.changes);
        if !changes.0.is_empty() {
            // Keep watching a denied, but otherwise identifiable, source. A
            // replacement or a permission change may make the next read work.
            observe(changes.clone());
        }
        result?;
        if !changes.valid() {
            return Err("busy");
        }
        Ok(Self {
            roots,
            files,
            context,
            changes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moke_ssh::{known_hosts::KnownHosts, local::Identities};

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
        assert!(!snapshot.changes.valid());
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
