// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Only the platform can provide an unlocked key. No fallback key is
//! generated or stored next to the ciphertext.
#[path = "../blocks.rs"]
mod blocks;
mod network;
pub(crate) use network::Access;
pub use network::ProfileData;

use super::directory::FileLock;
use crate::control::Store;
use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use blocks::{Blocks, Round};
use moke_kernel::store::{StoreBytes, StoreReply};
use std::{
    collections::HashMap,
    ffi::{CStr, CString},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::ffi::OsStrExt,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd},
    },
    path::Path,
    sync::{Mutex, OnceLock},
};
use zeroize::Zeroizing;

type Unlock = dyn Fn(bool) -> io::Result<Zeroizing<[u8; 32]>> + Send + Sync;

pub struct Storage {
    path: std::path::PathBuf,
    directory: File,
    profile: File,
    name: CString,
    key: OnceLock<Zeroizing<[u8; 32]>>,
    unlock: Box<Unlock>,
    round: Mutex<Round>,
    #[cfg(test)]
    waiting: Option<tokio::sync::mpsc::UnboundedSender<std::thread::ThreadId>>,
}

pub(crate) fn at(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    // SAFETY: name is terminated and relative to the live directory.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0o600 as libc::c_int,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(super) fn check(file: &File, directory: bool) -> io::Result<()> {
    let meta = file.metadata()?;
    // SAFETY: geteuid takes no arguments.
    if meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o077 != 0
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file() || meta.nlink() != 1
        }
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(target_os = "macos")]
    reject_acl(file)?;
    Ok(())
}

// Extended grants can bypass traditional mode bits.
#[cfg(target_os = "macos")]
fn reject_acl(file: &File) -> io::Result<()> {
    use std::ffi::c_void;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: i32, kind: i32) -> *mut c_void;
        fn acl_free(acl: *mut c_void) -> i32;
    }
    // SAFETY: free only a returned ACL. On an open descriptor with no
    // FILESEC_ACL property, the extended ACL query fails with ENOENT.
    unsafe {
        let acl = acl_get_fd_np(file.as_raw_fd(), 0x100); // ACL_TYPE_EXTENDED
        if !acl.is_null() {
            acl_free(acl);
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ENOENT) {
            return Err(error);
        }
    }
    Ok(())
}

const MAX: u64 = 64 << 20;

impl Storage {
    /// The platform chooses an absolute data directory. Only the last
    /// component may be missing. Never repair an existing directory.
    pub fn open_directory(path: &Path, key: Zeroizing<[u8; 32]>) -> io::Result<Self> {
        Self::with_key(path, move |_| Ok(key.clone()))
    }

    /// Called only while opening existing data or sealing a write. Creation
    /// is authorized only inside the cross-process lock on a new store.
    pub fn with_key(
        path: &Path,
        unlock: impl Fn(bool) -> io::Result<Zeroizing<[u8; 32]>> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        if !path.is_absolute()
            || path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let home = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let name = CString::new(
            path.file_name()
                .ok_or(io::ErrorKind::InvalidInput)?
                .as_bytes(),
        )?;
        let profile = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(home)?;
        let meta = profile.metadata()?;
        // SAFETY: geteuid takes no arguments. mkdirat uses a fixed leaf.
        unsafe {
            if meta.uid() != libc::geteuid() || meta.mode() & 0o022 != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            if libc::mkdirat(profile.as_raw_fd(), name.as_ptr(), 0o700) < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::AlreadyExists {
                    return Err(error);
                }
            }
        }
        let directory = at(&profile, &name, libc::O_RDONLY | libc::O_DIRECTORY)?;
        check(&directory, true)?;
        Ok(Self {
            path: path.to_owned(),
            profile,
            directory,
            name,
            key: OnceLock::new(),
            unlock: Box::new(unlock),
            round: Mutex::default(),
            #[cfg(test)]
            waiting: None,
        })
    }

    pub fn into_store(self) -> Store {
        Box::new(move |call, claim| self.dispatch(call, claim))
    }

    fn validate(&self) -> io::Result<()> {
        let current = at(
            &self.profile,
            &self.name,
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?
        .metadata()?;
        let held = self.directory.metadata()?;
        if (held.dev(), held.ino()) != (current.dev(), current.ino()) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        check(&self.directory, true)
    }

    fn transform(&self, name: &str, data: &[u8], seal: bool) -> io::Result<Vec<u8>> {
        let cipher = if let Some(key) = self.key.get() {
            Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| io::ErrorKind::InvalidInput)?
        } else {
            // A missing block is not proof of a new profile. In particular a
            // lost key for saved hosts must not create a second trust key.
            let proof = if seal {
                let mut existing = None;
                for name in blocks::FILES
                    .map(|(_, n)| n)
                    .into_iter()
                    .filter(|n| *n != blocks::SYNC)
                    .chain([network::NODE, "folder-transfers.bin", blocks::SYNC])
                {
                    if let Some(bytes) = self.read(name)? {
                        existing = Some((name, bytes));
                        break;
                    }
                }
                existing
            } else {
                None
            };
            let key = (self.unlock)(seal && proof.is_none())?;
            let cipher =
                Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| io::ErrorKind::InvalidInput)?;
            // An explicit reconfiguration already saved the unreadable
            // original. Still require the existing vault key. Any other
            // profile block takes precedence as proof of that key.
            if let Some((old, bytes)) = proof
                && !(name == blocks::SYNC && old == blocks::SYNC)
            {
                let _proof = Zeroizing::new(Self::decrypt(&cipher, old, &bytes)?);
            }
            // Do not cache a candidate key until it proves it can open the
            // first block, or until a writer has established a fresh profile.
            if seal {
                let _ = self.key.set(key);
            } else {
                return Self::decrypt(&cipher, name, data).inspect(|_| {
                    let _ = self.key.set(key);
                });
            }
            cipher
        };
        let aad = name.as_bytes();
        if seal {
            let mut nonce = [0u8; 12];
            getrandom::getrandom(&mut nonce).map_err(|_| io::ErrorKind::Other)?;
            let body = cipher
                .encrypt(Nonce::from_slice(&nonce), Payload { msg: data, aad })
                .map_err(|_| io::ErrorKind::Other)?;
            Ok([nonce.as_slice(), &body].concat())
        } else {
            Self::decrypt(&cipher, name, data)
        }
    }
    fn decrypt(cipher: &Aes256Gcm, name: &str, data: &[u8]) -> io::Result<Vec<u8>> {
        let aad = name.as_bytes();
        let (nonce, body) = data
            .split_at_checked(12)
            .ok_or(io::ErrorKind::InvalidData)?;
        cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad })
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }

    fn lock(&self) -> io::Result<FileLock> {
        self.validate()?;
        let lock = at(&self.directory, c"store.lock", libc::O_RDWR | libc::O_CREAT)?;
        check(&lock, false)?;
        // Only a genuine I/O failure may become a cached commit failure.
        // The desktop dispatches the entire storage call on a blocking worker.
        #[cfg(test)]
        if let Some(tx) = &self.waiting {
            assert!(matches!(
                lock.try_lock(),
                Err(std::fs::TryLockError::WouldBlock)
            ));
            let _ = tx.send(std::thread::current().id());
        }
        lock.lock()?;
        let lock = FileLock(lock);
        self.validate()?;
        Ok(lock)
    }

    /// Stays locked until it is dropped, for data that one process at a time
    /// may use. `WouldBlock` while another one does.
    fn try_lock(&self, name: &str) -> io::Result<FileLock> {
        self.validate()?;
        let name = CString::new(name)?;
        let lock = at(&self.directory, &name, libc::O_RDWR | libc::O_CREAT)?;
        check(&lock, false)?;
        lock.try_lock()?;
        Ok(FileLock(lock))
    }

    /// Under the store lock.
    fn remove(&self, name: &str) -> io::Result<()> {
        let name = CString::new(name)?;
        // SAFETY: the name is a fixed leaf of the held directory.
        if unsafe { libc::unlinkat(self.directory.as_raw_fd(), name.as_ptr(), 0) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::NotFound {
                return Err(error);
            }
        }
        self.directory.sync_all()
    }

    fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        self.validate()?;
        let name = CString::new(name)?;
        let file = match at(&self.directory, &name, libc::O_RDONLY) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        check(&file, false)?;
        let mut data = vec![];

        file.take(MAX + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.validate()?;
        Ok(Some(data))
    }

    fn write(
        &self,
        name: &str,
        bytes: &[u8],
        authorize: impl FnOnce() -> bool,
    ) -> io::Result<bool> {
        if bytes.len() as u64 > MAX {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        replace(&self.directory, name, bytes, || {
            self.validate()?;
            Ok(authorize())
        })
    }
}

/// Stage a private file, check close, then claim the replacement under
/// the caller's lock. All names used here are relative to the held directory.
pub(super) fn replace(
    directory: &File,
    name: &str,
    bytes: &[u8],
    authorize: impl FnOnce() -> io::Result<bool>,
) -> io::Result<bool> {
    if name.is_empty() || name.contains('/') || matches!(name, "." | "..") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let leaf = CString::new(name)?;
    let tmp = CString::new(crate::new_id().map_err(|_| io::ErrorKind::Other)?)?;
    let mut file = at(
        directory,
        &tmp,
        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
    )?;
    let dir = directory.as_raw_fd();
    let result = (|| {
        check(&file, false)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        moke_kernel::files::local::close(file.into())?;
        if !authorize()? {
            return Ok(false);
        }
        // SAFETY: both names are fixed leaves of the same held directory.
        if unsafe { libc::renameat(dir, tmp.as_ptr(), dir, leaf.as_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
        directory.sync_all()?;
        Ok(true)
    })();
    if !matches!(result, Ok(true)) {
        // SAFETY: the exclusive create succeeded. Remove only our staging leaf.
        unsafe {
            libc::unlinkat(dir, tmp.as_ptr(), 0);
        }
    }
    result
}

/// Keeps what is saved until the application quits, where there is no place for a key. The rules
/// are those of the files, only the trust that they give does not last.
pub fn temporary() -> Store {
    let (memory, round) = (Memory::default(), Mutex::default());
    Box::new(move |call, claim| memory.serve(&round, call, claim))
}

#[derive(Default)]
struct Memory(Mutex<HashMap<String, (u64, StoreBytes)>>);

impl Blocks for Memory {
    fn snapshot(&self, name: &str) -> StoreReply {
        let Ok(blocks) = self.0.lock() else {
            return StoreReply::Io;
        };
        match blocks.get(name) {
            Some((version, bytes)) => StoreReply::Present {
                version: *version,
                bytes: bytes.clone(),
            },
            None => StoreReply::Missing { version: 0 },
        }
    }
    fn commit(
        &self,
        name: &str,
        expected: u64,
        data: &[u8],
        dependency: Option<(&str, u64)>,
        claim: Option<impl FnOnce() -> bool>,
    ) -> StoreReply {
        let Ok(mut blocks) = self.0.lock() else {
            return StoreReply::Io;
        };
        let current = |name: &str| blocks.get(name).map_or(0, |block| block.0);
        if current(name) != expected || dependency.is_some_and(|(name, seen)| current(name) != seen)
        {
            return StoreReply::Conflict;
        }
        if claim.is_some_and(|claim| !claim()) {
            return StoreReply::Refused;
        }
        let next = (expected + 1, data.to_vec().into());
        blocks.insert(name.to_owned(), next);
        StoreReply::Durable {
            version: expected + 1,
        }
    }
    fn remove_sync(&self, name: &str, expected: u64) -> StoreReply {
        let Ok(mut blocks) = self.0.lock() else {
            return StoreReply::Io;
        };
        if blocks.get(name).map_or(0, |b| b.0) != expected {
            return StoreReply::Conflict;
        }
        blocks.remove(name);
        StoreReply::Durable { version: 0 }
    }
    fn own(&self) -> Result<Box<dyn Send>, StoreReply> {
        Ok(Box::new(()))
    }
    /// Everything here was written by this process, and goes with it.
    fn set_aside(&self, _: &str, version: u64) -> StoreReply {
        StoreReply::Durable { version }
    }
    fn clear(&self, name: &str, _: bool) -> StoreReply {
        let Ok(mut blocks) = self.0.lock() else {
            return StoreReply::Io;
        };
        blocks.remove(name);
        StoreReply::Durable { version: 0 }
    }
}

#[cfg(test)]
mod contention;

#[cfg(test)]
mod tests {
    use super::*;
    use moke_kernel::store::{Block, StoreCall, StoreReply::*};
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
        path::PathBuf,
    };

    pub(super) struct Profile(pub(super) PathBuf);
    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn transfer(run: u64, commit: u64, op: moke_kernel::store::TransferBlock) -> StoreCall {
        StoreCall::Transfers {
            round: 1,
            run,
            commit,
            op,
        }
    }

    #[test]
    fn transfer_writes_require_the_read_version_and_a_live_run() {
        use moke_kernel::store::TransferBlock::*;
        let mut store = temporary();
        let mut send = |run, commit, op| store(transfer(run, commit, op), &|_| false);
        let write = |seq: u64| Write {
            seq,
            bytes: format!("[{seq}]").into_bytes().into(),
        };
        assert!(matches!(send(1, 1, write(1)), Refused));
        assert!(matches!(send(1, 0, Read), Missing { version: 0 }));
        assert!(matches!(send(1, 2, write(1)), Durable { version: 1 }));
        assert!(matches!(send(1, 2, write(1)), Durable { version: 1 }));
        assert!(matches!(send(1, 3, write(2)), Durable { version: 2 }));
        assert!(matches!(send(1, 4, write(1)), Refused));
        assert!(matches!(send(2, 0, Read), Refused));
        assert!(matches!(send(1, 0, Seal), Sealed));
        assert!(matches!(send(2, 0, Read), Present { version: 2, .. }));
        assert!(matches!(send(1, 5, write(3)), Refused));
        assert!(matches!(send(2, 6, write(1)), Durable { version: 3 }));
        assert!(matches!(
            store(
                StoreCall::Resolve {
                    round: 1,
                    commit: 7,
                    name: Block::Transfers
                },
                &|_| false
            ),
            NotApplied
        ));
        assert!(matches!(
            store(transfer(2, 7, write(2)), &|_| false),
            Refused
        ));
    }

    #[test]
    fn damaged_transfer_records_do_not_unlock_or_overwrite_other_blocks() {
        use moke_kernel::store::TransferBlock;
        let root = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let _profile = Profile(root.clone());
        let dir = root.join("profile");
        let open = || {
            Storage::open_directory(&dir, Zeroizing::new([4; 32]))
                .unwrap()
                .into_store()
        };
        let mut first = open();
        let read = || transfer(1, 0, TransferBlock::Read);
        let write = |commit| {
            transfer(
                1,
                commit,
                TransferBlock::Write {
                    seq: commit,
                    bytes: b"private download".to_vec().into(),
                },
            )
        };
        assert!(matches!(first(read(), &|_| false), Missing { .. }));
        assert!(matches!(first(write(1), &|_| false), Durable { .. }));
        drop(first);
        let path = dir.join("transfers.bin");
        let original = fs::read(&path).unwrap();
        assert!(!original.windows(16).any(|w| w == b"private download"));
        let mut wrong = Storage::open_directory(&dir, Zeroizing::new([5; 32]))
            .unwrap()
            .into_store();
        assert!(matches!(wrong(read(), &|_| false), Refused));
        assert!(matches!(wrong(write(3), &|_| false), Refused));
        assert_eq!(original, fs::read(&path).unwrap());
        drop(wrong);
        let mut damaged = original;
        damaged[0] ^= 1;
        fs::write(&path, &damaged).unwrap();
        let mut reopened = open();
        assert!(matches!(reopened(read(), &|_| false), Refused));
        assert!(matches!(reopened(write(4), &|_| false), Refused));
        for name in [Block::Keys, Block::Hosts] {
            let call = StoreCall::Write {
                name,
                round: 1,
                commit: 5,
                expected: 0,
                waiter: None,
                bytes: Some(b"[]".to_vec().into()),
            };
            assert!(matches!(reopened(call, &|_| false), Durable { .. }));
            let mut legacy = open();
            assert!(
                matches!(legacy(StoreCall::Read{name,round:1},&|_|false),Present{bytes,..} if bytes.as_ref()==b"[]")
            );
        }
        assert_eq!(fs::read(path).unwrap(), damaged);
    }

    #[test]
    fn only_a_first_write_in_an_empty_profile_can_request_a_new_key() {
        let root = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let _profile = Profile(root.clone());
        let dir = root.join("application");
        let mut first = Storage::with_key(&dir, |create| {
            assert!(create);
            Ok(Zeroizing::new([1; 32]))
        })
        .unwrap()
        .into_store();
        let write = |name| StoreCall::Write {
            name,
            round: 1,
            commit: 1,
            expected: 0,
            waiter: None,
            bytes: Some(b"[]".to_vec().into()),
        };
        assert!(matches!(
            first(
                StoreCall::Read {
                    name: Block::Hosts,
                    round: 1
                },
                &|_| false
            ),
            Missing { .. }
        ));
        assert!(matches!(
            first(write(Block::Hosts), &|_| false),
            Durable { .. }
        ));
        let before = fs::read(dir.join("hosts.bin")).unwrap();
        for denied in [true, false] {
            let mut other = Storage::with_key(&dir, move |create| {
                assert!(!create);
                if denied {
                    Err(io::ErrorKind::PermissionDenied.into())
                } else {
                    Ok(Zeroizing::new([2; 32]))
                }
            })
            .unwrap()
            .into_store();
            assert!(matches!(other(write(Block::Trust), &|_| false), SealFailed));
            assert!(!dir.join("trust.bin").exists());
            assert_eq!(fs::read(dir.join("hosts.bin")).unwrap(), before);
        }
    }

    #[test]
    fn a_temporary_store_keeps_the_same_rules_as_the_files() {
        let mut store = temporary();
        let write = |name, commit, expected, bytes: Option<&[u8]>| StoreCall::Write {
            name,
            round: 1,
            commit,
            expected,
            waiter: None,
            bytes: bytes.map(|b| b.to_vec().into()),
        };
        let read = |name| StoreCall::Read { name, round: 1 };
        let never = |_| false;
        let one = b"one".as_slice();
        let first = store(write(Block::Hosts, 1, 0, Some(one)), &never);
        assert!(matches!(first, Durable { version: 1 }));
        // Asked again it says the same, and changes nothing.
        let again = store(write(Block::Hosts, 1, 0, Some(b"other")), &never);
        assert!(matches!(again, Durable { version: 1 }));
        let kept = store(read(Block::Hosts), &never);
        assert!(matches!(kept, Present { version: 1, bytes } if bytes.as_ref() == one));
        // A write whose result was given up must not arrive later.
        let resolved = StoreCall::Resolve {
            name: Block::Hosts,
            round: 1,
            commit: 2,
        };
        assert!(matches!(store(resolved, &never), NotApplied));
        let late = store(write(Block::Hosts, 2, 1, Some(b"late")), &never);
        assert!(matches!(late, Refused));
        assert!(matches!(
            store(write(Block::Hosts, 3, 1, None), &never),
            Refused
        ));
        let stale = store(write(Block::Hosts, 4, 0, Some(b"stale")), &never);
        assert!(matches!(stale, Conflict));
        store(StoreCall::Seal { round: 1 }, &never);
        assert!(matches!(store(read(Block::Hosts), &never), Refused));
        // Hosts name keys, so a write of the one depends on what was seen of the other.
        let memory = Memory::default();
        let no = None::<fn() -> bool>;
        assert!(matches!(
            memory.commit("hosts", 0, one, Some(("keys", 0)), no),
            Durable { version: 1 }
        ));
        assert!(matches!(
            memory.commit("keys", 0, one, Some(("hosts", 0)), no),
            Conflict
        ));
    }

    // A fork can hold a copy of the open file until it runs the shell.
    #[test]
    fn a_lock_ends_with_the_write_even_if_a_child_holds_a_duplicate() {
        let home = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        let _profile = Profile(home.clone());
        let key = Zeroizing::new([1; 32]);
        let store = Storage::open_directory(&home.join("profile"), key).unwrap();
        let held = store.lock().unwrap();
        let inherited = held.0.try_clone().unwrap();
        drop(held);
        let next = at(&store.directory, c"store.lock", libc::O_RDWR).unwrap();
        let acquired = next.try_lock();
        drop(inherited);
        acquired.unwrap();
    }

    #[test]
    fn encrypted_replacement_rejects_stale_keys_permissions_and_links() {
        let home = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        let _profile = Profile(home.clone());
        let open = |key| {
            Storage::open_directory(&home.join("profile"), Zeroizing::new([key; 32]))
                .unwrap()
                .into_store()
        };
        let mut store = open(1);
        let write = |commit, waiter| StoreCall::Write {
            name: Block::Trust,
            round: 1,
            commit,
            expected: 0,
            bytes: Some(b"private-test-data".to_vec().into()),
            waiter,
        };
        let read = || StoreCall::Read {
            name: Block::Trust,
            round: 1,
        };
        assert!(matches!(store(write(1, Some(42)), &|_| false), Refused));
        let directory = home.join("profile");
        let failed = store(write(2, Some(42)), &|id| {
            // Fail the rename after authorization, leaving the old version intact.
            let staged = fs::read_dir(&directory)
                .unwrap()
                .flatten()
                .find(|e| e.file_name() != "store.lock")
                .unwrap();
            fs::remove_file(staged.path()).unwrap();
            id == 42
        });
        assert!(matches!(failed, TrustRolledBack));
        assert!(matches!(store(read(), &|_| false), Missing { .. }));
        assert!(matches!(
            store(write(3, Some(42)), &|id| id == 42),
            Durable { .. }
        ));
        let path = home.join("profile/trust.bin");
        let saved = fs::read(&path).unwrap();
        assert!(!saved.windows(17).any(|v| v == b"private-test-data"));
        assert!(matches!(open(2)(read(), &|_| false), Unreadable));
        assert!(matches!(open(2)(write(3, None), &|_| false), Unreadable));
        assert!(
            matches!(open(1)(read(),&|_|false),Present{bytes,..} if bytes.as_ref()==b"private-test-data")
        );
        assert!(matches!(store(write(4, None), &|_| false), Conflict));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(store(read(), &|_| false), Io));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(&path, home.join("outside")).unwrap();
        symlink(home.join("outside"), &path).unwrap();
        assert!(matches!(store(read(), &|_| false), Io));
        assert_eq!(fs::read(home.join("outside")).unwrap(), saved);
        fs::set_permissions(home.join("profile"), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Storage::open_directory(&home.join("profile"), Zeroizing::new([1; 32])).is_err());
    }
}
