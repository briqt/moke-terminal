// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#[cfg(target_os = "macos")]
pub(super) mod signature;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

// The package verifier checks that the app and helper came from one build.
// Keep the pin as a whole even when the comparison is vectorized.
#[used]
static DIGEST: Option<&str> = option_env!("MOKE_NETBRIDGE_SHA256");

pub(crate) fn executable() -> io::Result<PathBuf> {
    let app = std::env::current_exe()?;
    #[cfg(target_os = "macos")]
    let path = bundle_helper(&app)?;
    #[cfg(target_os = "linux")]
    let path = if cfg!(debug_assertions) {
        app.parent()
            .ok_or(io::ErrorKind::NotFound)?
            .join("moke-netbridge")
    } else {
        PathBuf::from("/usr/libexec/moke-terminal/moke-netbridge")
    };
    Ok(path)
}

#[cfg(target_os = "macos")]
fn bundle_helper(program: &Path) -> io::Result<PathBuf> {
    let app = fs::canonicalize(program)?;
    let contents = app
        .parent()
        .and_then(Path::parent)
        .ok_or(io::ErrorKind::NotFound)?;
    Ok(contents.join("Helpers/moke-netbridge"))
}

fn verified(path: &Path, digest: &str) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    // SAFETY: geteuid has no arguments.
    let owner = unsafe { libc::geteuid() };
    if !meta.is_file()
        || meta.mode() & 0o6022 != 0
        || meta.mode() & 0o111 == 0
        || !(meta.uid() == 0 || meta.uid() == owner)
        || meta.nlink() != 1
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut hash = Sha256::new();
    io::copy(&mut &file, &mut hash)?;
    if format!("{:x}", hash.finalize()) != digest {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

pub(super) struct Helper {
    file: File,
    stamp: (i64, i64),
    pub path: PathBuf,
}
impl Helper {
    pub fn open(program: &Path) -> io::Result<Self> {
        if program != executable()? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let expected = DIGEST.ok_or(io::ErrorKind::NotFound)?;
        let file = verified(program, expected)?;
        #[cfg(target_os = "linux")]
        let path = {
            use std::os::fd::AsRawFd;
            PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
        };
        #[cfg(target_os = "macos")]
        let path = program.to_owned();
        let info = file.metadata()?;
        let stamp = (info.ctime(), info.ctime_nsec());
        Ok(Self { file, path, stamp })
    }

    // Keep the verified descriptor until exec succeeds. Do not start the
    // protocol or answer a state callback if the bundle changed meanwhile.
    pub fn confirm(&self, program: &Path) -> io::Result<()> {
        let before = self.file.metadata()?;
        let after = fs::symlink_metadata(program)?;
        if self.stamp != (after.ctime(), after.ctime_nsec())
            || before.dev() != after.dev()
            || before.ino() != after.ino()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

#[test]
fn helper_rejects_a_link_changed_bytes_and_a_replaced_file() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = std::env::temp_dir().join(crate::new_id().unwrap());
    fs::create_dir(&dir).unwrap();
    let path = dir.join("bridge");
    fs::write(&path, b"first").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let hash = format!("{:x}", Sha256::digest(b"first"));
    let info = fs::metadata(&path).unwrap();
    let helper = Helper {
        stamp: (info.ctime(), info.ctime_nsec()),
        file: verified(&path, &hash).unwrap(),
        path: path.clone(),
    };
    helper.confirm(&path).unwrap();
    symlink(&path, dir.join("link")).unwrap();
    assert!(verified(&dir.join("link"), &hash).is_err());
    let replacement = dir.join("new");
    fs::write(&replacement, b"other").unwrap();
    fs::set_permissions(&replacement, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(replacement, &path).unwrap();
    assert!(verified(&path, &hash).is_err());
    assert!(helper.confirm(&path).is_err());
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn a_link_to_the_app_binary_uses_the_real_bundle() {
    use std::os::unix::fs::symlink;
    let dir = std::env::temp_dir().join(crate::new_id().unwrap());
    let contents = dir.join("Example.app/Contents");
    fs::create_dir_all(contents.join("MacOS")).unwrap();
    fs::write(contents.join("MacOS/Example"), b"").unwrap();
    let link = dir.join("launch");
    symlink("Example.app/Contents/MacOS/Example", &link).unwrap();
    let result = bundle_helper(&link);
    let expected = contents
        .canonicalize()
        .unwrap()
        .join("Helpers/moke-netbridge");
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(result.unwrap(), expected);
}
