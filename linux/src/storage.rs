// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The worker invokes storage on a blocking thread. Only the common store
//! can authorize creation of a key, while holding the profile write lock.
use moke_desktop::unix::storage::{ProfileData, Storage, temporary};
use oo7::{
    dbus::{self, Service, ServiceError},
    zbus,
};
use std::{
    collections::HashMap,
    env, fs, io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;

pub const APPLICATION: &str = "com.mokelabs.terminal";

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum State {
    Temporary,
    Unavailable,
    Denied,
    Locked,
    Missing,
    Invalid,
    Disk,
}

#[derive(Clone, Default)]
pub struct Profile(Arc<Mutex<Option<State>>>);

// Opening a new profile can leave just its empty lock behind, for
// example when unlocking the collection was cancelled. Unknown files,
// symlinks and unreadable directories must not hide a saved profile.
fn unused(path: &Path) -> io::Result<bool> {
    let directory = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        other => other?,
    };
    if !directory.is_dir() {
        return Ok(false);
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_name() != "store.lock"
            || !entry.file_type()?.is_file()
            || entry.metadata()?.len() != 0
        {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Profile {
    pub fn status(&self) -> Option<State> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn record(&self, state: Option<State>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = state;
    }

    pub fn open(&self) -> Option<ProfileData> {
        let path = data_directory(
            env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            &gtk::glib::home_dir(),
        );
        self.at(&path)
            .map_err(|error| self.record(Some(error)))
            .ok()
    }

    fn at(&self, path: &Path) -> Result<ProfileData, State> {
        if unused(path).map_err(|_| State::Disk)? {
            let missing = wait(async {
                match Service::encrypted().await {
                    Ok(_) => Ok(false),
                    Err(e) if absent(&e) => Ok(true),
                    Err(e) => Err(e.into()),
                }
            })?;
            if missing && unused(path).map_err(|_| State::Disk)? {
                self.record(Some(State::Temporary));
                return Ok(ProfileData::Temporary(temporary()));
            }
        }
        let parent = path.parent().ok_or(State::Disk)?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(|_| State::Disk)?;
        let profile = self.clone();
        let storage = Storage::with_key(path, move |create| {
            let result = wait(key(create));
            profile.record(result.as_ref().err().copied());
            result.map_err(|_| io::ErrorKind::PermissionDenied.into())
        })
        .map_err(|_| State::Disk)?;
        self.record(None);
        Ok(ProfileData::Saved(Arc::new(storage)))
    }
}

fn data_directory(base: Option<PathBuf>, home: &Path) -> PathBuf {
    base.filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local/share"))
        .join(APPLICATION)
}

fn wait<T>(work: impl Future<Output = Result<T, State>>) -> Result<T, State> {
    tokio::runtime::Handle::try_current()
        .map_err(|_| State::Unavailable)?
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(35), work)
                .await
                .map_err(|_| State::Unavailable)?
        })
}

fn bus_error(error: &dbus::Error) -> Option<&zbus::fdo::Error> {
    match error {
        dbus::Error::ZBus(zbus::Error::FDO(e))
        | dbus::Error::Service(ServiceError::ZBus(zbus::Error::FDO(e))) => Some(e),
        _ => None,
    }
}

fn absent(error: &dbus::Error) -> bool {
    matches!(bus_error(error), Some(zbus::fdo::Error::ServiceUnknown(_)))
        || matches!(error, dbus::Error::ZBus(zbus::Error::Connection(e, _))
            if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused))
}

impl From<dbus::Error> for State {
    fn from(error: dbus::Error) -> Self {
        if matches!(bus_error(&error), Some(zbus::fdo::Error::AccessDenied(_))) {
            return State::Denied;
        }
        match error {
            dbus::Error::Dismissed => State::Denied,
            dbus::Error::Service(ServiceError::IsLocked(_)) => State::Locked,
            _ => State::Unavailable,
        }
    }
}

fn attributes() -> HashMap<&'static str, &'static str> {
    HashMap::from([("application", APPLICATION), ("purpose", "profile-key")])
}

async fn key(create: bool) -> Result<Zeroizing<[u8; 32]>, State> {
    let service = Service::encrypted().await?;
    let collection = match service.with_alias(Service::DEFAULT_COLLECTION).await? {
        Some(collection) => collection,
        None if create => service.default_collection().await?,
        None => return Err(State::Missing),
    };
    if collection.is_locked().await? {
        match collection.unlock(None).await {
            Err(dbus::Error::Dismissed) => return Err(State::Locked),
            result => result?,
        }
        if collection.is_locked().await? {
            return Err(State::Locked);
        }
    }
    let attributes = attributes();
    let mut items = collection.search_items(&attributes).await?;
    if items.is_empty() && create {
        if collection.is_locked().await? {
            return Err(State::Locked);
        }
        let mut bytes = Zeroizing::new([0u8; 32]);
        getrandom::fill(bytes.as_mut()).map_err(|_| State::Unavailable)?;
        collection
            .create_item("Moke Terminal", &attributes, &*bytes, false, None)
            .await?;
        // Re-read the durable entry. A racing duplicate must not select an
        // arbitrary key or permit the first block to be written.
        items = collection.search_items(&attributes).await?;
        if items.len() != 1 || items[0].secret().await?.as_bytes() != bytes.as_slice() {
            return Err(State::Invalid);
        }
        return Ok(bytes);
    }
    let [item] = items.as_slice() else {
        return Err(if items.is_empty() {
            State::Missing
        } else {
            State::Invalid
        });
    };
    if item.is_locked().await? {
        item.unlock(None).await?;
    }
    let secret = item.secret().await?;
    let mut out = Zeroizing::new([0u8; 32]);
    if secret.as_bytes().len() != out.len() {
        return Err(State::Invalid);
    }
    out.copy_from_slice(secret.as_bytes());
    Ok(out)
}

pub fn desktop_profile(isolated: Option<&Path>) -> moke_desktop::unix::host::Profile {
    let directory = |variable: &str, fallback: &str| {
        let parent = if let Some(root) = isolated {
            root.join(fallback)
        } else {
            env::var_os(variable)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| gtk::glib::home_dir().join(fallback))
        };
        // Let the worker report errors for each directory independently.
        let _ = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&parent);
        parent.join(APPLICATION)
    };
    moke_desktop::unix::host::Profile {
        settings: directory("XDG_CONFIG_HOME", ".config"),
        crashes: directory("XDG_STATE_HOME", ".local/state"),
        build: isolated.is_none().then(build),
    }
}

fn build() -> moke_desktop::unix::crash::Build {
    use moke_desktop::unix::crash::{Architecture, Build};
    let mut version = [0; 4];
    let release = moke_desktop::app_version()
        .trim_end_matches("-dev")
        .replace("-rc.", ".");
    for (part, value) in version.iter_mut().zip(release.split('.')) {
        *part = value.parse().expect("invalid application version");
    }
    let mut os = [0; 3];
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    for (part, value) in os.iter_mut().zip(kernel.trim().split(['.', '-'])) {
        *part = value.parse().unwrap_or_default();
    }
    Build {
        version,
        version_code: env!("MOKE_VERSION_CODE")
            .parse()
            .expect("invalid build number"),
        os,
        arch: if cfg!(target_arch = "aarch64") {
            Architecture::Arm64
        } else {
            Architecture::X64
        },
        debug: cfg!(debug_assertions),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moke_desktop::{
        protocol::{EMPTY, OK, Wake},
        unix::host::Host,
    };
    use serde_json::{Value, json};
    use std::{sync::mpsc, time::Instant};

    #[test]
    fn relative_data_home_is_ignored_and_unlock_failures_stay_distinct() {
        let home = Path::new("/home/example");
        for base in [None, Some("".into()), Some("data".into())] {
            assert_eq!(
                data_directory(base, home),
                home.join(".local/share").join(APPLICATION)
            );
        }
        assert_eq!(State::from(dbus::Error::Dismissed), State::Denied);
        assert_eq!(
            State::from(dbus::Error::Service(ServiceError::IsLocked(String::new()))),
            State::Locked
        );
    }

    struct Bell(mpsc::SyncSender<()>);
    impl Wake for Bell {
        fn signal(&self) {
            let _ = self.0.try_send(());
        }
    }

    fn command(home: &Path, command: Value) -> (Value, Option<State>) {
        let (tx, rx) = mpsc::sync_channel(1);
        let profile = Profile::default();
        let storage = profile.clone();
        let host = Host::with_data(
            Bell(tx),
            String::new(),
            Some(home.to_owned()),
            None,
            move || storage.open(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(12);
        assert_eq!(host.command(1, command.to_string().as_bytes()), OK);
        let mut result = None;
        let mut buf = [0; 4096];
        while !host.drained() {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            loop {
                let mut n = 0;
                match host.poll(&mut buf, &mut n) {
                    EMPTY => break,
                    OK => {
                        let item: Value = serde_json::from_slice(&buf[..n]).unwrap();
                        if item["id"] == 1 {
                            result = Some(item);
                            host.shutdown();
                        }
                    }
                    _ => panic!("unexpected response"),
                }
            }
        }
        (result.unwrap(), profile.status())
    }

    #[test]
    #[ignore = "requires a private session bus and disposable keyring"]
    fn isolated_keyring() {
        let root = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap())
            .canonicalize()
            .unwrap();
        assert_eq!(
            env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            Some(root.join("data"))
        );
        let path = root.join("data").join(APPLICATION);
        assert!(!path.exists());
        let save = json!({"op":"saveHost","address":"test.invalid","user":"example","port":22,"tmux":false,"auth":"password"});
        let (saved, status) = command(&root, save.clone());
        assert_eq!(saved["status"], "ok", "{:?} {:?}", saved["code"], status);
        if env::var_os("MOKE_TEST_NO_SERVICE").is_some() {
            assert_eq!(status, Some(State::Temporary));
            assert!(!path.exists());
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("store.lock"), []).unwrap();
            let (again, status) = command(&root, save.clone());
            assert_eq!(again["status"], "ok");
            assert_eq!(status, Some(State::Temporary));
            assert!(!path.join("hosts.bin").exists());
            fs::write(path.join("hosts.bin"), b"existing").unwrap();
            let (old, status) = command(&root, save);
            assert_eq!(old["status"], "error");
            assert_ne!(status, Some(State::Temporary));
            assert_eq!(fs::read(path.join("hosts.bin")).unwrap(), b"existing");
            return;
        }
        assert_eq!(status, None);
        let file = path.join("hosts.bin");
        let original = fs::read(&file).unwrap();
        assert!(!original.windows(12).any(|s| s == b"test.invalid"));
        let (listed, status) = command(&root, json!({"op":"hosts"}));
        assert_eq!(status, None);
        assert_eq!(listed["data"]["hosts"][0]["id"], saved["data"]["id"]);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let ring = Service::encrypted()
                .await
                .unwrap()
                .default_collection()
                .await
                .unwrap();
            let items = ring.search_items(&attributes()).await.unwrap();
            assert_eq!(items.len(), 1);
            items[0].delete(None).await.unwrap();
        });
        let (rejected, status) = command(&root, save);
        assert_eq!(rejected["status"], "error");
        assert_eq!(status, Some(State::Missing));
        assert_eq!(fs::read(file).unwrap(), original);
    }
}
