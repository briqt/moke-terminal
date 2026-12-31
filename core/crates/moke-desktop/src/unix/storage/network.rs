// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::{
    network::{Options, Vault},
    unix::directory::Entries,
};
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, sync::Arc};

pub(super) const NODE: &str = "node-state.bin";

/// The catalog and the network callbacks must agree about whether this
/// profile is temporary, even when a key service comes back in the meantime.
pub enum ProfileData {
    Saved(Arc<Storage>),
    Temporary(Store),
}

#[derive(Clone)]
pub(crate) struct Access(Arc<Mutex<Source>>);
struct Source {
    open: Box<dyn Fn() -> Option<ProfileData> + Send + Sync>,
    store: Option<Store>,
    nodes: Option<Nodes>,
}
#[derive(Clone)]
enum Nodes {
    Saved(Arc<Storage>),
    Temporary(Arc<Mutex<Option<Zeroizing<Vec<u8>>>>>),
}

impl Access {
    pub(crate) fn new(open: impl Fn() -> Option<ProfileData> + Send + Sync + 'static) -> Self {
        Self(Arc::new(Mutex::new(Source {
            open: Box::new(open),
            store: None,
            nodes: None,
        })))
    }
    fn access(&self) -> Option<std::sync::MutexGuard<'_, Source>> {
        let mut source = self.0.lock().ok()?;
        if source.nodes.is_none() {
            let (store, nodes): (Store, _) = match (source.open)()? {
                ProfileData::Saved(s) => {
                    let storage = s.clone();
                    (
                        Box::new(move |call, claim| storage.dispatch(call, claim)),
                        Nodes::Saved(s),
                    )
                }
                ProfileData::Temporary(store) => (store, Nodes::Temporary(Default::default())),
            };
            source.store = Some(store);
            source.nodes = Some(nodes);
        }
        Some(source)
    }
    pub(crate) fn store(&self) -> Option<Store> {
        self.access()?.store.take()
    }
    pub(crate) fn options(&self) -> io::Result<Options> {
        let nodes = self
            .access()
            .and_then(|s| s.nodes.clone())
            .ok_or(io::ErrorKind::Other)?;
        let executable = crate::network::executable()?;
        let (temp, lock) = match &nodes {
            Nodes::Saved(storage) => {
                storage.validate()?;
                let lock = at(
                    &storage.directory,
                    c"network.lock",
                    libc::O_RDWR | libc::O_CREAT,
                )?;
                check(&lock, false)?;
                lock.try_lock()?;
                let lock = FileLock(lock);
                let path = storage.path.join("network-tmp");
                match fs::DirBuilder::new().mode(0o700).create(&path) {
                    Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                    _ => {}
                }
                let dir = at(
                    &storage.directory,
                    c"network-tmp",
                    libc::O_RDONLY | libc::O_DIRECTORY,
                )?;
                check(&dir, true)?;
                storage.validate()?;
                cleanup(&dir)?;
                (path, Some(lock))
            }
            Nodes::Temporary(_) => {
                let id = crate::new_id().map_err(|_| io::ErrorKind::Other)?;
                let path = std::env::temp_dir().join(format!("moke-{id}"));
                fs::DirBuilder::new().mode(0o700).create(&path)?;
                (path, None)
            }
        };
        let vault = Box::new(NodeStore {
            nodes,
            _lock: lock,
            temp: temp.clone(),
        });
        Ok(Options {
            executable,
            temp,
            vault,
        })
    }
}

struct NodeStore {
    nodes: Nodes,
    _lock: Option<FileLock>,
    temp: PathBuf,
}
impl Drop for NodeStore {
    fn drop(&mut self) {
        if matches!(self.nodes, Nodes::Temporary(_)) {
            // A killed helper can leave its private working directories behind.
            if let Ok(root) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(&self.temp)
                && check(&root, true).is_ok()
            {
                let _ = cleanup(&root);
                let _ = fs::remove_dir(&self.temp);
            }
        }
    }
}
impl Vault for NodeStore {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        match &self.nodes {
            Nodes::Saved(s) => s
                .read(NODE)?
                .map(|data| s.transform(NODE, &data, false).map(Zeroizing::new))
                .transpose(),
            Nodes::Temporary(data) => Ok(data.lock().map_err(|_| io::ErrorKind::Other)?.clone()),
        }
    }
    fn save(&mut self, data: &[u8]) -> io::Result<()> {
        match &self.nodes {
            Nodes::Saved(s) => {
                let _guard = s.lock()?;
                let cipher = s.transform(NODE, data, true)?;
                s.write(NODE, &cipher, || true)?;
            }
            Nodes::Temporary(value) => {
                *value.lock().map_err(|_| io::ErrorKind::Other)? =
                    Some(Zeroizing::new(data.to_vec()));
            }
        }
        Ok(())
    }
}

// Remove only empty helper and node directories under the locked profile.
// Never follow a link or recursively delete unknown files.
fn cleanup(root: &File) -> io::Result<()> {
    fn entries(dir: &File) -> io::Result<Entries> {
        Entries::open(at(dir, c".", libc::O_RDONLY | libc::O_DIRECTORY)?)
    }
    let mut dirs = entries(root)?;
    while let Some(name) = dirs.next()? {
        if !name
            .to_bytes()
            .strip_prefix(b"moke-netbridge-")
            .is_some_and(|s| !s.is_empty() && s.iter().all(u8::is_ascii_digit))
        {
            continue;
        }
        let Ok(dir) = at(root, name, libc::O_RDONLY | libc::O_DIRECTORY) else {
            continue;
        };
        check(&dir, true)?;
        let mut children = entries(&dir)?;
        while let Some(child) = children.next()? {
            if child.to_bytes().iter().all(u8::is_ascii_hexdigit) {
                // SAFETY: both names are single leaves read from the held directory.
                unsafe {
                    libc::unlinkat(dir.as_raw_fd(), child.as_ptr(), libc::AT_REMOVEDIR);
                }
            }
        }
        // SAFETY: remove only an empty directory, relative to the held root.
        unsafe {
            libc::unlinkat(root.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_temporary_profile_reclaims_empty_helper_directories() {
        let data = Access::new(|| Some(ProfileData::Temporary(temporary())));
        let options = data.options().unwrap();
        let temp = options.temp.clone();
        let dir = temp.join("moke-netbridge-123");
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        fs::create_dir(dir.join("ab12")).unwrap();
        drop(options);
        assert!(!temp.exists());
    }

    #[test]
    fn nodes_exclude_other_writers_and_prove_the_key_even_without_a_catalog() {
        let root = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let _cleanup = super::super::tests::Profile(root.clone());
        let path = root.join("profile");
        let open = |key| {
            let path = path.clone();
            Access::new(move || {
                Some(ProfileData::Saved(Arc::new(
                    Storage::open_directory(&path, Zeroizing::new([key; 32])).unwrap(),
                )))
            })
        };
        let mut a = open(3).options().unwrap();
        assert!(a.vault.load().unwrap().is_none());
        assert!(open(3).options().is_err());
        a.vault.save(b"private identity").unwrap();
        assert!(
            !fs::read(path.join(NODE))
                .unwrap()
                .windows(8)
                .any(|w| w == b"identity")
        );
        let leftover = a.temp.join("moke-netbridge-123");
        fs::DirBuilder::new().mode(0o700).create(&leftover).unwrap();
        fs::create_dir(leftover.join("ab12")).unwrap();
        drop(a);
        let b = open(3).options().unwrap();
        assert!(!leftover.exists());
        assert_eq!(
            b.vault.load().unwrap().unwrap().as_slice(),
            b"private identity"
        );
        drop(b);
        assert!(open(4).options().unwrap().vault.load().is_err());
        let denied = Storage::with_key(&path, |create| {
            assert!(!create);
            Err(io::ErrorKind::PermissionDenied.into())
        })
        .unwrap();
        assert!(denied.transform("hosts.bin", b"[]", true).is_err());
    }
}
