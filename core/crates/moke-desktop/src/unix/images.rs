// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::directory::Directory;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) struct Pending {
    directory: Directory,
    pub path: String,
    retained: bool,
}

impl Pending {
    pub fn retain(mut self) {
        self.retained = true;
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.retained
            && let Some(name) = Path::new(&self.path).file_name().and_then(|s| s.to_str())
        {
            let _ = self.directory.remove(name);
        }
    }
}

fn location(home: Option<PathBuf>) -> io::Result<PathBuf> {
    let root = home.unwrap_or_else(std::env::temp_dir).canonicalize()?;
    // SAFETY: geteuid has no preconditions.
    Ok(root.join(format!("moke-paste-{}", unsafe { libc::geteuid() })))
}

pub(super) fn clean(home: Option<PathBuf>) {
    let Ok(root) = location(home) else { return };
    if !root.exists() {
        return;
    }
    let Ok(dir) = Directory::temporary(&root) else {
        return;
    };
    let Ok(names) = dir.names() else { return };
    for name in names {
        if let Some(id) = name
            .strip_prefix("paste-")
            .and_then(|s| s.strip_suffix(".png"))
            && id.len() == 32
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(file) = dir.file(&name, libc::O_RDONLY)
            && let Ok(time) = file.metadata().and_then(|m| m.modified())
            && time
                .elapsed()
                .is_ok_and(|age| age >= Duration::from_secs(7 * 86400))
        {
            let _ = dir.remove(&name);
        }
    }
}

/// Files are never reused. Cancellation keeps ownership here until the
/// writer accepts the paste or the upload has finished reading the file.
pub(super) fn save(
    home: Option<PathBuf>,
    png: &[u8],
    current: impl Fn() -> bool,
) -> Result<Pending, &'static str> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") || png.len() < 24 {
        return Err("clipboard");
    }
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > crate::paste::MAX_PIXELS as u64
    {
        return Err("megapixels");
    }
    let root = location(home).map_err(|_| "clipboard")?;
    let directory = Directory::temporary(&root).map_err(|_| "clipboard")?;
    let name = format!("paste-{}.png", crate::new_id().map_err(|_| "clipboard")?);
    let path = root
        .join(&name)
        .into_os_string()
        .into_string()
        .map_err(|_| "clipboard")?;
    let mut file = directory
        .file(&name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
        .map_err(|_| "clipboard")?;
    let pending = Pending {
        directory,
        path,
        retained: false,
    };
    for part in png.chunks(65536) {
        if !current() {
            return Err("cancelled");
        }
        file.write_all(part).map_err(|_| "clipboard")?;
    }
    pending.directory.validate().map_err(|_| "clipboard")?;
    Ok(pending)
}

#[test]
fn private_images_are_rolled_back_or_expire_without_following_links() {
    use std::{
        fs,
        os::unix::fs::{MetadataExt, symlink},
        time::SystemTime,
    };
    let base = std::env::temp_dir().join(crate::new_id().unwrap());
    fs::create_dir(&base).unwrap();
    let home = Some(base.clone());
    let dir = location(home.clone()).unwrap();
    let data = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";
    symlink(&base, &dir).unwrap();
    assert!(save(home.clone(), data, || true).is_err());
    fs::remove_file(&dir).unwrap();
    assert!(save(home.clone(), data, || false).is_err());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let file = save(home.clone(), data, || true).unwrap();
    let path = file.path.clone();
    file.retain();
    assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    clean(home.clone());
    fs::File::open(&path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(8 * 86400))
        .unwrap();
    let other = dir.join("paste-00000000000000000000000000000000.png");
    symlink(&base, &other).unwrap();
    clean(home);
    assert!(other.is_symlink() && !Path::new(&path).exists());
    fs::remove_dir_all(base).unwrap();
}
