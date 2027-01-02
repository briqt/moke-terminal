// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    cell::Cell,
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
    time::{Duration, Instant},
};
use tokio::time::timeout;

const BOUND: Duration = Duration::from_secs(15);

/// Only a new, private child of the system temporary directory is eligible
/// for any of these tests. Verify it again before cleanup.
struct Scratch(PathBuf, (u64, u64));
fn temporary(path: &Path) -> bool {
    let Ok(root) = std::env::temp_dir().canonicalize() else {
        return false;
    };
    let system = root == Path::new("/tmp")
        || root == Path::new("/private/tmp")
        || (cfg!(target_os = "macos")
            && root.starts_with("/private/var/folders")
            && root.ends_with("T"));
    system
        && path.parent() == Some(root.as_path())
        && path
            .file_name()
            .is_some_and(|name| name.as_bytes().starts_with(b"moke-disk-"))
}
impl Scratch {
    fn new() -> Self {
        let mut bytes = [0u8; 8];
        getrandom::getrandom(&mut bytes).unwrap();
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("moke-disk-{:016x}", u64::from_ne_bytes(bytes)));
        assert!(temporary(&dir));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let meta = dir.symlink_metadata().unwrap();
        let root = Self(dir, (meta.dev(), meta.ino()));
        root.path();
        root
    }
    fn path(&self) -> &Path {
        assert!(temporary(&self.0));
        let m = self.0.symlink_metadata().unwrap();
        assert!(m.is_dir() && (m.dev(), m.ino()) == self.1);
        &self.0
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(self.path()).unwrap();
    }
}

async fn next(req: &mut Request) -> Update {
    timeout(BOUND, req.next()).await.unwrap().unwrap()
}
async fn finish(mut req: Request) -> (Result<()>, u64) {
    loop {
        if let Update::Finished { result, removed } = next(&mut req).await {
            return (result, removed);
        }
    }
}
async fn run(op: Operation) -> (Result<()>, u64) {
    finish(Disk::default().start(op)).await
}

async fn listing(path: &Path) -> (Directory, Vec<Item>, Request) {
    let mut req = Disk::default().start(Operation::List(path.into()));
    let Update::Opened(dir) = next(&mut req).await else {
        panic!("directory not opened")
    };
    let mut names = vec![];
    let mut items = vec![];
    loop {
        match next(&mut req).await {
            Update::Names(block) => {
                assert!(items.is_empty() && !block.is_empty() && block.len() <= BLOCK);
                names.extend(block.into_iter().map(|n| n.name));
            }
            Update::Details(block) => {
                assert!(!block.is_empty() && block.len() <= BLOCK);
                items.extend(block.into_iter().map(|d| d.attributes.unwrap().item));
            }
            Update::Listed { watching: true } => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(items.iter().map(Item::name).eq(names.iter()));
    (dir, items, req)
}

#[test]
fn outside_the_test_area_is_refused() {
    assert!(!temporary(Path::new("/")));
    assert!(!temporary(Path::new("/home/moke-disk-other")));
    assert!(!temporary(&std::env::temp_dir()));
}

#[tokio::test]
async fn native_names_links_and_one_shot_events() {
    let tmp = Scratch::new();
    let root = tmp.path();
    #[cfg(target_os = "linux")]
    let name = OsStr::from_bytes(b"a\xffb");
    #[cfg(target_os = "macos")]
    let name = OsStr::new("a b");
    fs::write(root.join(name), "first").unwrap();
    fs::write(root.join("a�b"), "second").unwrap();
    let (dir, items, mut req) = listing(root).await;
    assert_eq!(items.len(), 2);
    let item = items.into_iter().find(|i| i.name() == name).unwrap();
    assert_eq!(
        run(Operation::Rename {
            item,
            name: "actual".into()
        })
        .await
        .0,
        Ok(())
    );
    assert!(matches!(next(&mut req).await, Update::Changed));
    assert_eq!(fs::read(root.join("actual")).unwrap(), b"first");
    assert_eq!(fs::read(root.join("a�b")).unwrap(), b"second");
    let new = |name: &str| Operation::Create {
        directory: dir.clone(),
        name: name.into(),
        folder: true,
    };
    assert_eq!(run(new("../escape")).await.0, Err(Error::Invalid));
    assert_eq!(run(new("tree")).await.0, Ok(()));
    assert_eq!(run(new("tree")).await.0, Err(Error::Exists));
    symlink(root, root.join("tree/alias")).unwrap();
    let fifo = CString::new(root.join("tree/pipe").as_os_str().as_bytes()).unwrap();
    // SAFETY: the path is inside the private temporary directory.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let (_, inside, _) = listing(&root.join("tree")).await;
    assert!(inside.iter().any(|i| i.kind() == EntryKind::Other));
    let (_, items, _) = listing(root).await;
    let tree = items
        .into_iter()
        .find(|i| i.kind() == EntryKind::Directory)
        .unwrap();
    assert_eq!(run(Operation::Remove(tree)).await, (Ok(()), 3));
    assert!(root.join("actual").exists());
}

#[tokio::test]
async fn a_retargeted_directory_and_a_replaced_leaf_fail_closed() {
    let tmp = Scratch::new();
    let root = tmp.path();
    for name in ["a", "b"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("file"), name).unwrap();
    }
    let link = root.join("via");
    symlink(root.join("a"), &link).unwrap();
    let (dir, mut items, _) = listing(&link).await;
    assert_eq!(dir.path(), link);
    fs::remove_file(&link).unwrap();
    symlink(root.join("b"), &link).unwrap();
    assert_eq!(
        run(Operation::Remove(items.pop().unwrap())).await.0,
        Err(Error::Changed)
    );
    let (_, mut items, _) = listing(&link).await;
    fs::rename(root.join("b/file"), root.join("b/old")).unwrap();
    fs::write(root.join("b/file"), "replacement").unwrap();
    assert_eq!(
        run(Operation::Remove(items.pop().unwrap())).await.0,
        Err(Error::Changed)
    );
    assert_eq!(fs::read(root.join("b/file")).unwrap(), b"replacement");
    assert_eq!(fs::read(root.join("a/file")).unwrap(), b"a");
}

#[tokio::test]
async fn no_clobber_and_case_only_rename() {
    let tmp = Scratch::new();
    let root = tmp.path();
    fs::write(root.join("lower"), b"a").unwrap();
    let (_, items, _) = listing(root).await;
    let rename = |name: &str| Operation::Rename {
        item: items[0].clone(),
        name: name.into(),
    };
    fs::write(root.join("new"), b"b").unwrap();
    assert_eq!(run(rename("new")).await.0, Err(Error::Exists));
    assert_eq!(fs::read(root.join("new")).unwrap(), b"b");
    eprintln!("case insensitive: {}", root.join("LOWER").exists());
    assert_eq!(run(rename("LOWER")).await.0, Ok(()));
    assert!(
        fs::read_dir(root)
            .unwrap()
            .any(|e| e.unwrap().file_name() == "LOWER")
    );
    assert_eq!(fs::read(root.join("LOWER")).unwrap(), b"a");
}

fn removal(work: &Work, volume: u64) -> Removal<'_> {
    Removal {
        work,
        volume,
        read: read_batch,
    }
}

#[tokio::test]
async fn deletion_stops_at_a_mount_or_a_swapped_ancestor() {
    let tmp = Scratch::new();
    let root = tmp.path();
    fs::create_dir(root.join("tree")).unwrap();
    fs::create_dir(root.join("other")).unwrap();
    for name in ["first", "second"] {
        fs::write(root.join("tree").join(name), "inside").unwrap();
        fs::write(root.join("other").join(name), "outside").unwrap();
    }
    let (dir, items, _) = listing(root).await;
    let item = items.into_iter().find(|i| i.name() == "tree").unwrap();
    let op = Operation::Remove(item.clone());
    let entry = item.selected(&dir.checked().unwrap()).unwrap();
    let volume = dir.id.volume;
    let mount = Disk::default().dispatch(op.clone(), BOUND, move |_, w| {
        removal(w, volume.wrapping_add(1)).remove_at(
            &dir.checked()?,
            c"tree",
            stat(&dir.checked()?, Some(c"tree"))?,
            &|| Ok(()),
            0,
        )
    });
    assert_eq!(finish(mount).await, (Err(Error::Mount), 0));
    let path = root.to_owned();
    let swap = Disk::default().dispatch(op, BOUND, move |_, w| {
        let once = Cell::new(false);
        let before = || {
            if once.replace(true) {
                fs::rename(path.join("tree"), path.join("moved"))?;
                symlink(path.join("other"), path.join("tree"))?;
            }
            Ok(())
        };
        removal(w, volume).remove_at(&item.directory.checked()?, c"tree", entry, &before, 0)
    });
    assert_eq!(finish(swap).await, (Err(Error::Changed), 1));
    assert_eq!(fs::read_dir(root.join("moved")).unwrap().count(), 1);
    assert_eq!(fs::read_dir(root.join("other")).unwrap().count(), 2);
}

#[tokio::test]
async fn partial_staging_is_never_the_destination() {
    let tmp = Scratch::new();
    let root = tmp.path();
    let source = root.join("source");
    fs::write(&source, b"complete").unwrap();
    fs::write(root.join("same"), b"original").unwrap();
    let (dir, items, _) = listing(root).await;
    let old = items.into_iter().find(|i| i.name() == "same").unwrap();
    let copy = |replace| Operation::Copy {
        source: source.clone(),
        directory: dir.clone(),
        name: "same".into(),
        replace,
    };
    assert_eq!(run(copy(None)).await.0, Err(Error::Exists));
    for code in [libc::ENOSPC, libc::EACCES] {
        let fault = Disk::default().dispatch(copy(Some(old.clone())), BOUND, move |op, w| {
            let Operation::Copy {
                source,
                directory,
                name,
                replace,
            } = op
            else {
                unreachable!()
            };
            copy_with(
                w,
                &source,
                directory,
                &name,
                replace,
                |_| Err(io::Error::from_raw_os_error(code).into()),
                close,
            )
        });
        assert_eq!(
            finish(fault).await.0,
            Err(if code == libc::ENOSPC {
                Error::Full
            } else {
                Error::Denied
            })
        );
        assert_eq!(fs::read(root.join("same")).unwrap(), b"original");
        assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    }
    assert_eq!(run(copy(Some(old.clone()))).await.0, Ok(()));
    assert_eq!(fs::read(root.join("same")).unwrap(), b"complete");
    assert_eq!(run(copy(Some(old))).await.0, Err(Error::Changed));
    let locked = root.join("locked");
    fs::create_dir(&locked).unwrap();
    let (directory, _, _) = listing(&locked).await;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    // SAFETY: only queries this process's effective uid.
    if unsafe { libc::geteuid() } != 0 {
        let create = Operation::Create {
            directory,
            name: "blocked".into(),
            folder: false,
        };
        assert_eq!(run(create).await.0, Err(Error::Denied));
    }
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
}

#[tokio::test]
#[ignore = "local directory throughput measurement"]
async fn listing_cost() {
    for count in [10_000, 50_000] {
        let tmp = Scratch::new();
        let root = tmp.path();
        for i in 0..count {
            File::create_new(root.join(format!("sample-{i}.txt"))).unwrap();
        }
        let start = Instant::now();
        let mut req = Disk::default().start(Operation::List(root.into()));
        let mut names = 0;
        let mut details = 0;
        let mut max_apply = Duration::ZERO;
        let mut rows = Vec::new();
        loop {
            let event = next(&mut req).await;
            let received = Instant::now();
            match event {
                Update::Opened(_) => (),
                Update::Names(block) => {
                    if names == 0 {
                        eprintln!("{count} first {:?}", start.elapsed());
                    }
                    assert!(block.len() <= BLOCK);
                    names += block.len();
                    rows.extend(
                        block
                            .into_iter()
                            .map(|n| n.name.to_string_lossy().into_owned()),
                    );
                }
                Update::Details(block) => {
                    assert_eq!(names, count);
                    assert!(block.len() <= BLOCK);
                    details += block.len();
                    for d in block {
                        assert!(d.attributes.is_ok());
                    }
                }
                Update::Listed { .. } => break,
                other => panic!("{other:?}"),
            }
            max_apply = max_apply.max(received.elapsed());
        }
        assert_eq!((names, details, rows.len()), (count, count, count));
        eprintln!(
            "{count} all {:?} max consumer {:?} block {BLOCK}",
            start.elapsed(),
            max_apply
        );
    }
}

#[tokio::test]
async fn replacing_the_target_during_copy_cannot_overwrite_the_new_entry() {
    let tmp = Scratch::new();
    let root = tmp.path();
    fs::write(root.join("target"), "old").unwrap();
    fs::write(root.join("source"), "new").unwrap();
    let (directory, items, _) = listing(root).await;
    let item = items.into_iter().find(|i| i.name() == "target").unwrap();
    let op = Operation::Copy {
        source: root.join("source"),
        directory,
        name: item.name.clone(),
        replace: Some(item),
    };
    let path = root.to_owned();
    let req = Disk::default().dispatch(op.clone(), BOUND, move |op, w| {
        let Operation::Copy {
            source,
            directory,
            name,
            replace,
        } = op
        else {
            unreachable!()
        };
        copy_with(
            w,
            &source,
            directory,
            &name,
            replace,
            |_| {
                fs::rename(path.join("target"), path.join("saved"))?;
                fs::write(path.join("target"), "unrelated")?;
                Ok(())
            },
            close,
        )
    });
    assert_eq!(finish(req).await.0, Err(Error::Changed));
    assert_eq!(fs::read(root.join("target")).unwrap(), b"unrelated");
    assert_eq!(fs::read(root.join("saved")).unwrap(), b"old");
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[tokio::test]
async fn cancelling_during_sync_cleans_staging() {
    let tmp = Scratch::new();
    let root = tmp.path();
    fs::write(root.join("source"), "new").unwrap();
    let (directory, _, _) = listing(root).await;
    let op = Operation::Copy {
        source: root.join("source"),
        directory,
        name: "target".into(),
        replace: None,
    };
    let (flushing, ready) = tokio::sync::oneshot::channel();
    let (release, held) = std::sync::mpsc::channel();
    let (finished, done) = tokio::sync::oneshot::channel();
    let req = Disk::default().dispatch(op, BOUND, move |op, w| {
        let Operation::Copy {
            source,
            directory,
            name,
            replace,
        } = op
        else {
            unreachable!()
        };
        let signal = Cell::new(Some(flushing));
        let result = copy_with(
            w,
            &source,
            directory,
            &name,
            replace,
            |_| {
                signal.take().unwrap().send(()).unwrap();
                held.recv_timeout(BOUND).unwrap();
                Ok(())
            },
            close,
        );
        finished.send(result).unwrap();
        result
    });
    timeout(BOUND, ready).await.unwrap().unwrap();
    assert!(!root.join("target").exists());
    req.cancel();
    release.send(()).unwrap();
    assert_eq!(
        timeout(BOUND, done).await.unwrap().unwrap(),
        Err(Error::Cancelled)
    );
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[tokio::test]
async fn cancelling_a_silent_directory_releases_the_monitor() {
    let tmp = Scratch::new();
    let root = tmp.path();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (ready, started) = tokio::sync::oneshot::channel();
    let mut req = Disk::default().dispatch(Operation::List(root.into()), BOUND, move |op, w| {
        let Operation::List(path) = op else {
            unreachable!()
        };
        let id = stat(&folder(&path)?, None)?.id;
        let queue = watch::arm(&Directory { path, id })?;
        ready.send(()).unwrap();
        let result = watch::wait(queue, w);
        tx.send(result).unwrap();
        result
    });
    timeout(BOUND, started).await.unwrap().unwrap();
    let mut rx = rx;
    assert!(timeout(Duration::from_millis(250), &mut rx).await.is_err());
    req.cancel();
    assert_eq!(
        timeout(Duration::from_secs(1), rx).await.unwrap().unwrap(),
        Err(Error::Cancelled)
    );
    assert!(matches!(
        next(&mut req).await,
        Update::Finished {
            result: Err(Error::Cancelled),
            ..
        }
    ));
}

#[tokio::test]
async fn same_second_source_rewrite_never_replaces_the_destination() {
    use std::time::UNIX_EPOCH;
    let tmp = Scratch::new();
    let root = tmp.path();
    let source = root.join("source");
    let original = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::write(&source, b"AAAA").unwrap();
    File::open(&source).unwrap().set_modified(original).unwrap();
    fs::write(root.join("target"), b"keep").unwrap();
    let (directory, items, _) = listing(root).await;
    let replace = items.into_iter().find(|i| i.name() == "target");
    let op = Operation::Copy {
        source,
        directory,
        name: "target".into(),
        replace,
    };
    let request = Disk::default().dispatch(op, BOUND, move |op, w| {
        let Operation::Copy {
            source,
            directory,
            name,
            replace,
        } = op
        else {
            unreachable!()
        };
        copy_with(
            w,
            &source,
            directory,
            &name,
            replace,
            |_| {
                fs::write(&source, b"BBBB")?;
                File::open(&source)?.set_modified(original + Duration::from_nanos(123_000_000))?;
                Ok(())
            },
            close,
        )
    });
    assert_eq!(finish(request).await.0, Err(Error::Changed));
    assert_eq!(fs::read(root.join("target")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[tokio::test]
async fn a_growing_log_can_be_moved_or_deleted_but_not_overwritten_or_swapped() {
    let tmp = Scratch::new();
    crate::disk::tests::log_changes(tmp.path()).await;
}

#[tokio::test]
async fn a_short_staged_file_cannot_be_published() {
    let tmp = Scratch::new();
    let root = tmp.path();
    let source = root.join("source");
    fs::write(&source, b"COMPLETE").unwrap();
    let (directory, _, _) = listing(root).await;
    let op = Operation::Copy {
        source,
        directory,
        name: "target".into(),
        replace: None,
    };
    let request = Disk::default().dispatch(op, BOUND, move |op, w| {
        let Operation::Copy {
            source,
            directory,
            name,
            replace,
        } = op
        else {
            unreachable!()
        };
        copy_with(
            w,
            &source,
            directory,
            &name,
            replace,
            |file| {
                file.set_len(1)?;
                Ok(())
            },
            close,
        )
    });
    assert_eq!(finish(request).await.0, Err(Error::Changed));
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn sync_errors_are_not_all_unsupported() {
    for code in [libc::EIO, libc::ENOSPC, libc::EDQUOT, libc::EROFS] {
        assert!(sync_result(Err(io::Error::from_raw_os_error(code))).is_err());
    }
    for code in [libc::ENOTSUP, libc::EOPNOTSUPP, libc::EINVAL] {
        assert_eq!(sync_result(Err(io::Error::from_raw_os_error(code))), Ok(()));
    }
}

#[tokio::test]
async fn a_late_close_error_keeps_the_original() {
    let tmp = Scratch::new();
    let root = tmp.path();
    let source = root.join("source");
    fs::write(&source, b"new").unwrap();
    fs::write(root.join("target"), b"keep").unwrap();
    let (directory, items, _) = listing(root).await;
    let replace = items.into_iter().find(|i| i.name() == "target");
    let op = Operation::Copy {
        source,
        directory,
        name: "target".into(),
        replace,
    };
    let request = Disk::default().dispatch(op, BOUND, move |op, w| {
        let Operation::Copy {
            source,
            directory,
            name,
            replace,
        } = op
        else {
            unreachable!()
        };
        copy_with(
            w,
            &source,
            directory,
            &name,
            replace,
            |_| Ok(()),
            |f| {
                close(f)?;
                Err(io::Error::from_raw_os_error(libc::ENOSPC).into())
            },
        )
    });
    assert_eq!(finish(request).await.0, Err(Error::Full));
    assert_eq!(fs::read(root.join("target")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[tokio::test]
async fn a_removed_folder_is_not_an_ordinary_change() {
    let tmp = Scratch::new();
    let path = tmp.path().join("observed");
    fs::create_dir(&path).unwrap();
    let (_, _, mut req) = listing(&path).await;
    fs::remove_dir(&path).unwrap();
    assert!(matches!(
        next(&mut req).await,
        Update::Finished {
            result: Err(Error::Missing),
            ..
        }
    ));
}

#[tokio::test]
async fn creation_obeys_the_same_mask_as_native_creation() {
    let tmp = Scratch::new();
    let root = tmp.path();
    fs::create_dir(root.join("folder")).unwrap();
    File::create_new(root.join("file")).unwrap();
    let (directory, _, _) = listing(root).await;
    for (folder, reference, name) in [(false, "file", "new"), (true, "folder", "new-folder")] {
        let create = Operation::Create {
            directory: directory.clone(),
            name: name.into(),
            folder,
        };
        assert_eq!(run(create).await.0, Ok(()));
        let mode = |n: &str| root.join(n).metadata().unwrap().mode() & 0o777;
        assert_eq!(mode(name), mode(reference));
    }
}

#[tokio::test]
async fn a_copy_carries_data_permissions_and_time_but_not_privileged_bits() {
    let tmp = Scratch::new();
    let root = tmp.path();
    let source = root.join("source");
    fs::write(&source, "script").unwrap();
    let time = std::time::UNIX_EPOCH + Duration::new(1_700_000_000, 123_000_000);
    File::open(&source).unwrap().set_modified(time).unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o7751)).unwrap();
    let target = root.join("target");
    fs::write(&target, "old").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let (directory, items, _) = listing(root).await;
    let old = items.into_iter().find(|i| i.name() == "target").unwrap();
    for (name, replace, mode) in [("new", None, 0o751), ("target", Some(old), 0o640)] {
        let op = Operation::Copy {
            source: source.clone(),
            directory: directory.clone(),
            name: name.into(),
            replace,
        };
        assert_eq!(run(op).await.0, Ok(()));
        let meta = root.join(name).metadata().unwrap();
        assert_eq!(meta.mode() & 0o7777, mode);
        assert_eq!(meta.modified().unwrap(), time);
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn quarantine_follows_the_source_and_access_rules_follow_the_target() {
    use std::process::Command;
    let tmp = Scratch::new();
    let root = tmp.path();
    let source = root.join("source");
    let target = root.join("target");
    fs::write(&source, "new").unwrap();
    fs::write(&target, "old").unwrap();
    let quarantine = "0083;6650abcd;Test;";
    assert!(
        Command::new("/usr/bin/xattr")
            .args(["-w", "com.apple.quarantine", quarantine])
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("/bin/chmod")
            .args(["+a", "everyone allow readattr"])
            .arg(&target)
            .status()
            .unwrap()
            .success()
    );
    let (directory, items, _) = listing(root).await;
    let replace = items.into_iter().find(|i| i.name() == "target");
    let op = Operation::Copy {
        source,
        directory,
        name: "target".into(),
        replace,
    };
    assert_eq!(run(op).await.0, Ok(()));
    let value = Command::new("/usr/bin/xattr")
        .args(["-p", "com.apple.quarantine"])
        .arg(&target)
        .output()
        .unwrap();
    assert!(value.status.success());
    assert_eq!(String::from_utf8(value.stdout).unwrap().trim(), quarantine);
    let access = Command::new("/bin/ls")
        .arg("-le")
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        String::from_utf8(access.stdout)
            .unwrap()
            .contains("everyone allow readattr")
    );
}

#[tokio::test]
async fn a_hard_link_is_not_a_spelling_change() {
    let tmp = Scratch::new();
    let path = tmp.path();
    fs::write(path.join("old"), "original").unwrap();
    fs::hard_link(path.join("old"), path.join("new")).unwrap();
    let (_, items, _) = listing(path).await;
    let item = items.into_iter().find(|item| item.name() == "old").unwrap();
    if path.join("NeW").exists() {
        assert_eq!(
            run(Operation::Rename {
                item: item.clone(),
                name: "NeW".into()
            })
            .await
            .0,
            Err(Error::Exists)
        );
    }
    assert_eq!(
        run(Operation::Rename {
            item,
            name: "new".into()
        })
        .await
        .0,
        Err(Error::Exists)
    );
    assert_eq!(fs::read_dir(path).unwrap().count(), 2);
}

#[tokio::test]
async fn remove_more_than_one_enumeration_batch() {
    let tmp = Scratch::new();
    let root = tmp.path();
    let tree = root.join("tree");
    fs::create_dir(&tree).unwrap();
    for i in 0..10_000 {
        File::create_new(tree.join(i.to_string())).unwrap();
    }
    let (_, mut entries, _) = listing(root).await;
    let result = run(Operation::Remove(entries.pop().unwrap())).await;
    assert_eq!(result, (Ok(()), 10_001));
    assert!(!tree.exists());
}

#[tokio::test]
async fn removal_reopens_after_a_nonempty_pass() {
    let tmp = Scratch::new();
    let root = tmp.path();
    fs::create_dir(root.join("tree")).unwrap();
    fs::write(root.join("tree/a"), "a").unwrap();
    let (dir, mut items, _) = listing(root).await;
    let item = items.pop().unwrap();
    let entry = item.selected(&dir.checked().unwrap()).unwrap();
    let op = Operation::Remove(item);
    let req = Disk::default().dispatch(op, BOUND, move |_, w| {
        let checks = Cell::new(0);
        let before = || {
            checks.set(checks.get() + 1);
            if checks.get() == 2 {
                fs::write(dir.path.join("tree/b"), "b")?;
            }
            Ok(())
        };
        removal(w, dir.id.volume).remove_at(&dir.checked()?, c"tree", entry, &before, 0)
    });
    assert_eq!(finish(req).await, (Ok(()), 3));
}

#[tokio::test]
async fn a_clone_needs_no_stream_of_writes() {
    let tmp = Scratch::new();
    let root = tmp.path();
    let source = root.join("source");
    let size = SYNC_BYTES * 2 + 1;
    File::create_new(&source).unwrap().set_len(size).unwrap();
    let (directory, _, _) = listing(root).await;
    let folder = directory.checked().unwrap();
    let file = File::open(&source).unwrap();
    #[cfg(target_os = "linux")]
    {
        let probe = at(
            &folder,
            c"probe",
            libc::O_EXCL | libc::O_CREAT | libc::O_WRONLY,
        )
        .unwrap();
        // SAFETY: both descriptors are live and the destination is new.
        if unsafe { libc::ioctl(probe.as_raw_fd(), libc::FICLONE, file.as_raw_fd()) } != 0 {
            return;
        }
    }
    #[cfg(target_os = "macos")]
    // SAFETY: both descriptors are live and the test name is a single leaf.
    if unsafe { libc::fclonefileat(file.as_raw_fd(), folder.as_raw_fd(), c"probe".as_ptr(), 2) }
        != 0
    {
        return;
    }
    let op = Operation::Copy {
        source,
        directory,
        name: "target".into(),
        replace: None,
    };
    let req = Disk::default().dispatch(op, BOUND, move |op, w| {
        let Operation::Copy {
            source,
            directory,
            name,
            replace,
        } = op
        else {
            unreachable!()
        };
        let flushes = Cell::new(0);
        let result = copy_with(
            w,
            &source,
            directory,
            &name,
            replace,
            |_| {
                flushes.set(flushes.get() + 1);
                Ok(())
            },
            close,
        );
        eprintln!("cloned {size} bytes with {} sync callback", flushes.get());
        assert_eq!(flushes.get(), 1);
        result
    });
    assert_eq!(finish(req).await.0, Ok(()));
    assert_eq!(root.join("target").metadata().unwrap().len(), size);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn the_destination_of_a_locked_copy_is_not_locked() {
    use std::os::macos::fs::MetadataExt as _;
    let tmp = Scratch::new();
    let root = tmp.path();
    let source = root.join("locked");
    fs::write(&source, b"data").unwrap();
    let file = File::open(&source).unwrap();
    struct Restore(File);
    impl Drop for Restore {
        fn drop(&mut self) {
            // SAFETY: restore only the temporary file that we locked.
            unsafe {
                libc::fchflags(self.0.as_raw_fd(), 0);
            }
        }
    }
    // SAFETY: set a user flag on a newly created test file only.
    if unsafe { libc::fchflags(file.as_raw_fd(), libc::UF_IMMUTABLE) } != 0 {
        return;
    }
    let restore = Restore(file);
    let (directory, _, _) = listing(root).await;
    let result = run(Operation::Copy {
        source,
        directory,
        name: "copied".into(),
        replace: None,
    })
    .await
    .0;
    drop(restore);
    assert_eq!(result, Ok(()));
    let copied = root.join("copied");
    assert_eq!(
        copied.metadata().unwrap().st_flags() & (libc::UF_IMMUTABLE | libc::UF_APPEND),
        0
    );
    fs::write(copied, "changed").unwrap();
}

#[test]
fn invalid_encoding_cannot_hide_a_line_break_in_a_new_name() {
    assert!(new_leaf(OsStr::from_bytes(b"a\xffb")).is_ok());
    for value in [b"a\xff\nb", b"a\xff\rb"] {
        let name = OsStr::from_bytes(value);
        assert!(leaf(name).is_ok());
        assert_eq!(new_leaf(name), Err(Error::Invalid));
    }
}

#[test]
fn a_link_substituted_during_open_means_changed() {
    assert_eq!(
        Error::from(io::Error::from_raw_os_error(libc::ELOOP)),
        Error::Changed
    );
}

#[tokio::test]
async fn confirmed_tree_includes_hard_links_across_subdirectories() {
    for nested in [false, true] {
        let tmp = Scratch::new();
        let root = tmp.path();
        let tree = root.join("tree");
        fs::create_dir(&tree).unwrap();
        fs::write(tree.join("one"), "content").unwrap();
        let second = if nested {
            fs::create_dir(tree.join("sub")).unwrap();
            tree.join("sub/two")
        } else {
            tree.join("two")
        };
        fs::hard_link(tree.join("one"), second).unwrap();
        let (_, mut items, _) = listing(root).await;
        let result = run(Operation::Remove(items.pop().unwrap())).await;
        assert_eq!(result, (Ok(()), if nested { 4 } else { 3 }));
        assert!(!tree.exists());
    }
}

#[tokio::test]
async fn a_missing_child_and_a_late_arrival_do_not_abort_removal() {
    let tmp = Scratch::new();
    let tree = tmp.path().join("tree");
    fs::create_dir(&tree).unwrap();
    for i in 0..4 {
        fs::write(tree.join(i.to_string()), "data").unwrap();
    }
    let (dir, mut items, _) = listing(tmp.path()).await;
    let item = items.pop().unwrap();
    let entry = item.selected(&dir.checked().unwrap()).unwrap();
    let op = Operation::Remove(item);
    let req = Disk::default().dispatch(op, BOUND, move |_, w| {
        let changed = Cell::new(false);
        let before = || {
            if !changed.replace(true) {
                fs::remove_file(tree.join("2"))?;
                fs::write(tree.join("3"), "newer contents")?;
                fs::write(tree.join("another"), "new")?;
            }
            Ok(())
        };
        removal(w, dir.id.volume).remove_at(&dir.checked()?, c"tree", entry, &before, 0)
    });
    assert_eq!(finish(req).await, (Ok(()), 5));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn replacing_an_acl_free_file_clears_an_inherited_acl() {
    use std::process::Command;
    let tmp = Scratch::new();
    let root = tmp.path().join("inherit");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("/bin/chmod")
            .args(["+a", "everyone allow read,file_inherit"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    let source = tmp.path().join("source");
    let target = root.join("target");
    fs::write(&source, b"new").unwrap();
    fs::write(&target, b"old").unwrap();
    let entries = || {
        let output = Command::new("/bin/ls")
            .arg("-le")
            .arg(&target)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .skip(1)
            .count()
    };
    assert!(entries() > 0);
    assert!(
        Command::new("/bin/chmod")
            .arg("-N")
            .arg(&target)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(entries(), 0);
    let (directory, mut items, _) = listing(&root).await;
    let op = Operation::Copy {
        source,
        directory,
        name: "target".into(),
        replace: items.pop(),
    };
    assert_eq!(run(op).await.0, Ok(()));
    assert_eq!(fs::read(&target).unwrap(), b"new");
    assert_eq!(entries(), 0);
}

#[tokio::test]
async fn a_replaced_subdirectory_stops_the_walk_before_unlinking() {
    let tmp = Scratch::new();
    let root = tmp.path();
    fs::create_dir_all(root.join("tree/sub")).unwrap();
    fs::create_dir(root.join("elsewhere")).unwrap();
    for dir in ["tree/sub", "elsewhere"] {
        fs::write(root.join(dir).join("file"), b"keep").unwrap();
    }
    let (dir, items, _) = listing(root).await;
    let item = items.into_iter().find(|i| i.name() == "tree").unwrap();
    let path = root.to_owned();
    let req = Disk::default().dispatch(Operation::Remove(item), BOUND, move |_, w| {
        let before = || {
            fs::rename(path.join("tree/sub"), path.join("moved"))?;
            symlink(path.join("elsewhere"), path.join("tree/sub"))?;
            Ok(())
        };
        let parent = dir.checked()?;
        removal(w, dir.id.volume).remove_at(
            &parent,
            c"tree",
            stat(&parent, Some(c"tree"))?,
            &before,
            0,
        )
    });
    assert_eq!(finish(req).await, (Err(Error::Changed), 0));
    for dir in ["moved", "elsewhere"] {
        assert_eq!(fs::read(root.join(dir).join("file")).unwrap(), b"keep");
    }
}

#[tokio::test]
async fn removal_stops_when_every_listed_name_is_missing() {
    for occupied in [false, true] {
        let tmp = Scratch::new();
        let tree = tmp.path().join("tree");
        fs::create_dir(&tree).unwrap();
        if occupied {
            fs::write(tree.join("other"), b"keep").unwrap();
        }
        let (dir, mut items, _) = listing(tmp.path()).await;
        let item = items.pop().unwrap();
        let entry = item.selected(&dir.checked().unwrap()).unwrap();
        let req = Disk::default().dispatch(Operation::Remove(item), BOUND, move |_, work| {
            let checks = Cell::new(0);
            // Bound the number of passes even if reading a stale name keeps
            // extending the worker's deadline.
            let check = || {
                checks.set(checks.get() + 1);
                if checks.get() > 2 {
                    return Err(Error::Timeout);
                }
                Ok(())
            };
            Removal {
                work,
                volume: dir.id.volume,
                read: |work, _| {
                    work.progress()?;
                    Ok(vec![c"gone".to_owned()])
                },
            }
            .remove_at(&dir.checked()?, c"tree", entry, &check, 0)
        });
        let result = finish(req).await;
        if occupied {
            assert_eq!(result, (Err(Error::Changed), 0));
            assert_eq!(fs::read(tree.join("other")).unwrap(), b"keep");
        } else {
            assert_eq!(result, (Ok(()), 1));
            assert!(!tree.exists());
        }
    }
}

#[tokio::test]
async fn removal_rechecks_the_selected_file_before_unlinking() {
    let tmp = Scratch::new();
    let file = tmp.path().join("file");
    fs::write(&file, b"selected").unwrap();
    let (dir, mut items, _) = listing(tmp.path()).await;
    let item = items.pop().unwrap();
    let req = Disk::default().dispatch(Operation::Remove(item.clone()), BOUND, move |_, work| {
        let parent = dir.checked()?;
        let entry = item.selected(&parent)?;
        let check = || {
            fs::rename(dir.path.join("file"), dir.path.join("moved"))?;
            fs::write(dir.path.join("file"), b"other")?;
            dir.checked().map(drop)
        };
        removal(work, dir.id.volume).remove_at(&parent, c"file", entry, &check, 0)
    });
    assert_eq!(finish(req).await, (Err(Error::Changed), 0));
    assert_eq!(fs::read(file).unwrap(), b"other");
    assert_eq!(fs::read(tmp.path().join("moved")).unwrap(), b"selected");
}

#[test]
fn access_restrictions_and_read_only_filesystems_are_distinct() {
    let error = |n| Error::from(io::Error::from_raw_os_error(n));
    assert_ne!(error(libc::EACCES), error(libc::EPERM));
    assert_ne!(error(libc::EROFS), error(libc::EACCES));
}

#[tokio::test]
async fn bounded_reads_refuse_links_and_previews_allow_a_growing_file() {
    let tmp = Scratch::new();
    let root = tmp.path();
    fs::write(root.join("sample"), b"abcdef").unwrap();
    symlink("sample", root.join("link")).unwrap();
    let (_, items, _) = listing(root).await;
    let link = items.into_iter().find(|i| i.name == "link").unwrap();
    assert_eq!(
        run(Operation::Read {
            item: link,
            offset: 0,
            limit: 1
        })
        .await
        .0,
        Err(Error::Unsupported)
    );
    read::check_ranges(root).await;
    assert_eq!(
        run(Operation::List(root.join("sample"))).await.0,
        Err(Error::NotDirectory)
    );
}

#[tokio::test]
async fn only_a_confirmed_missing_mount_is_disconnected() {
    let tmp = Scratch::new();
    let path = tmp.path().join("sub");
    fs::create_dir(&path).unwrap();
    let (mut dir, _, monitor) = listing(&path).await;
    drop(monitor);
    fs::remove_dir(&path).unwrap();
    assert_eq!(
        run(Operation::Refresh(dir.clone())).await.0,
        Err(Error::Missing)
    );
    dir.id.volume = u64::MAX;
    #[cfg(target_os = "linux")]
    {
        dir.id.has_mount_id = false;
        assert_eq!(
            run(Operation::Refresh(dir.clone())).await.0,
            Err(Error::Missing)
        );
        dir.id.has_mount_id = true;
    }
    assert_eq!(
        run(Operation::Refresh(dir)).await.0,
        Err(Error::Disconnected)
    );
}

#[tokio::test]
async fn preview_explicit_file_links_and_keep_directory_link_paths() {
    let tmp = Scratch::new();
    read::check_links(tmp.path()).await;
}

#[test]
fn a_save_grant_does_not_replace_a_changed_or_swapped_target() {
    use grant::Grant;
    use std::io::Write;
    let home = Scratch::new();
    let path = home.path().join("chosen");
    for swap in [false, true] {
        fs::write(&path, b"original").unwrap();
        let choice = Grant::capture(&path, true).unwrap().encode().unwrap();
        let (stage, mut output) = Grant::download(home.path(), "remote", Some(&choice)).unwrap();
        output.write_all(b"new").unwrap();
        drop(output);
        assert_eq!(stage.publish(8), Err(Error::Changed));
        assert_eq!(fs::read(&path).unwrap(), b"original");
        if swap {
            fs::rename(&path, home.path().join("moved")).unwrap();
            fs::write(&path, b"swapped!").unwrap();
        } else {
            OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap()
                .write_all(b"!")
                .unwrap();
        }
        let actual = stage.publish(3).unwrap();
        assert_ne!(actual, path);
        assert_eq!(fs::read(&actual).unwrap(), b"new");
        assert!(!stage.stage_path().exists());
        assert_eq!(
            fs::read(&path).unwrap(),
            if swap {
                &b"swapped!"[..]
            } else {
                &b"original!"[..]
            }
        );
        assert_eq!(stage.abandon(), Err(Error::Changed));
    }
}

#[test]
fn transfers_preserve_native_names_and_reopen_only_the_granted_file() {
    use grant::Grant;
    use std::io::Write;
    let home = Scratch::new();
    let dir = home.path().join(OsStr::from_bytes(b"d\xff"));
    if let Err(e) = fs::create_dir(&dir) {
        // Some volumes allow only Unicode names.
        assert!(
            cfg!(target_os = "macos")
                && matches!(e.raw_os_error(), Some(libc::EILSEQ | libc::EINVAL))
        );
        fs::create_dir(home.path().join("folder")).unwrap();
    }
    let dir = if dir.is_dir() {
        dir
    } else {
        home.path().join("folder")
    };
    let plain = File::create_new(dir.join("plain")).unwrap();
    let (first, mut file) = Grant::download(&dir, "log", None).unwrap();
    assert_eq!(
        plain.metadata().unwrap().mode() & 0o777,
        file.metadata().unwrap().mode() & 0o777
    );
    file.write_all(b"contents").unwrap();
    drop(file);
    let (second, _) = Grant::download(&dir, "log", None).unwrap();
    assert_ne!(first.path(), second.path());
    second.abandon().unwrap();
    assert!(!second.path().exists());
    let restored = Grant::decode(&first.encode().unwrap()).unwrap();
    assert_eq!(restored.path(), dir.join("log"));
    assert_eq!(
        restored
            .open(false, false)
            .unwrap()
            .metadata()
            .unwrap()
            .len(),
        8
    );
    let upload = Grant::capture(&first.path(), false).unwrap();
    assert!(upload.open(true, true).is_err());
    assert_eq!(upload.inspect().unwrap().0, 8);
    fs::rename(first.path(), dir.join("original")).unwrap();
    symlink("original", first.path()).unwrap();
    assert!(upload.open(true, false).is_err());
    assert!(restored.open(false, true).is_err());
    assert_eq!(fs::read(first.path()).unwrap(), b"contents");
}

#[test]
fn an_unfinished_download_is_deleted_only_as_the_task_left_it() {
    use grant::Grant;
    use std::io::Write;
    let home = Scratch::new();
    let dir = home.path().join("folder");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("log");
    let begin = || {
        let (file, mut output) = Grant::download(&dir, "log", None).unwrap();
        assert_eq!(file.path(), path);
        output.write_all(b"part").unwrap();
        drop(output);
        // As after a restart.
        let file = Grant::decode(&file.encode().unwrap()).unwrap();
        let left = file.measure().unwrap();
        (file, left)
    };
    let (file, left) = begin();
    assert_eq!(left.0, 4);
    assert_eq!(file.discard(left), Ok(None));
    assert!(!path.exists());
    assert_eq!(file.measure(), Err(Error::Missing));
    assert_eq!(file.discard(left), Err(Error::Missing));

    // Somebody wrote to it: longer, or only later.
    let (file, left) = begin();
    let mut other = OpenOptions::new().append(true).open(&path).unwrap();
    other.write_all(b"s").unwrap();
    let now = file.discard(left).unwrap().unwrap();
    assert_eq!(now.0, 5);
    let later = fs::metadata(&path).unwrap().modified().unwrap() + Duration::from_secs(1);
    other.set_modified(later).unwrap();
    assert_eq!(file.discard(now), file.measure().map(Some));
    assert_eq!(fs::read(&path).unwrap(), b"parts");
    drop(other);

    // It has another name now, and something else may have its own.
    let moved = dir.join("moved");
    fs::rename(&path, &moved).unwrap();
    let now = (now.0, file.measure().map_or(now.1, |n| n.1));
    assert_eq!(file.discard(now), Err(Error::Missing));
    fs::write(&path, b"parts").unwrap();
    assert_eq!(file.measure(), Err(Error::Changed));
    assert_eq!(file.discard(now), Err(Error::Changed));
    fs::remove_file(&path).unwrap();
    symlink("moved", &path).unwrap();
    assert_eq!(file.discard(now), Err(Error::Changed));
    fs::remove_file(&path).unwrap();
    // Or a second one.
    fs::hard_link(&moved, &path).unwrap();
    assert_eq!(file.measure(), Err(Error::Changed));
    fs::remove_file(&path).unwrap();
    assert_eq!(fs::read(&moved).unwrap(), b"parts");

    // Its folder is not there, as on a disk that was removed.
    let (file, left) = begin();
    fs::rename(&dir, home.path().join("old")).unwrap();
    assert_eq!(file.discard(left), Err(Error::Changed));
    fs::create_dir(&dir).unwrap();
    fs::write(&path, b"part").unwrap();
    assert_eq!(file.discard(left), Err(Error::Changed));
    assert_eq!(fs::read(&path).unwrap(), b"part");

    // The hidden copy for a replacement goes on its own way.
    let save = Grant::capture(&path, true).unwrap().encode().unwrap();
    let (staged, _) = Grant::download(&dir, "log", Some(&save)).unwrap();
    assert_eq!(staged.measure(), Err(Error::Invalid));
    assert_eq!(staged.discard((0, 0)), Err(Error::Invalid));
    assert!(staged.stage_path().exists());
}

#[test]
fn staging_cleanup_never_removes_the_original_or_a_substitution() {
    use grant::Grant;
    use std::io::Write;
    let dir = Scratch::new();
    let chosen = dir.path().join("chosen");
    fs::write(&chosen, b"original").unwrap();
    let save = Grant::capture(&chosen, true).unwrap().encode().unwrap();
    let (grant, mut output) = Grant::download(dir.path(), "remote", Some(&save)).unwrap();
    output.write_all(b"partial").unwrap();
    drop(output);
    let stage = grant.stage_path();
    let moved = dir.path().join("moved");
    fs::rename(&stage, &moved).unwrap();
    fs::write(&stage, b"another").unwrap();
    assert_eq!(grant.remove_stage(), Err(Error::Changed));
    assert_eq!(fs::read(&stage).unwrap(), b"another");
    fs::remove_file(&stage).unwrap();
    fs::rename(&moved, &stage).unwrap();
    grant.remove_stage().unwrap();
    grant.remove_stage().unwrap();
    assert!(!stage.exists());
    assert_eq!(fs::read(chosen).unwrap(), b"original");
}

fn replacement(dir: &Path, target: &Path) -> grant::Grant {
    use std::io::Write;
    let choice = grant::Grant::capture(target, true)
        .unwrap()
        .encode()
        .unwrap();
    let (stage, mut file) = grant::Grant::download(dir, "remote", Some(&choice)).unwrap();
    file.write_all(b"new").unwrap();
    stage
}

#[test]
fn a_vacated_save_name_is_reused_even_without_exclusive_rename() {
    for fallback in [false, true] {
        let root = Scratch::new();
        let chosen = root.path().join("chosen");
        fs::write(&chosen, "old").unwrap();
        let stage = replacement(root.path(), &chosen);
        fs::remove_file(&chosen).unwrap();
        let saved = if fallback {
            stage.publish_with(3, |_, _, _| Err(Error::Unsupported))
        } else {
            stage.publish(3)
        };
        assert_eq!(saved.unwrap(), chosen);
        assert_eq!(fs::read(&chosen).unwrap(), b"new");
        assert!(!stage.stage_path().exists());
    }
}

#[test]
fn an_unreadable_target_is_preserved_and_the_download_gets_a_free_name() {
    let root = Scratch::new();
    let chosen = root.path().join("chosen");
    fs::write(&chosen, b"old").unwrap();
    fs::write(root.path().join("chosen-1"), b"taken").unwrap();
    fs::set_permissions(&chosen, fs::Permissions::from_mode(0o000)).unwrap();
    let stage = replacement(root.path(), &chosen);
    if File::open(&chosen).is_ok() {
        // A privileged account can still read a mode-zero file.
        fs::set_permissions(&chosen, fs::Permissions::from_mode(0o200)).unwrap();
    }
    let actual = stage.publish(3).unwrap();
    fs::set_permissions(&chosen, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(actual, root.path().join("chosen-2"));
    assert_eq!(fs::read(&chosen).unwrap(), b"old");
    assert_eq!(fs::read(root.path().join("chosen-1")).unwrap(), b"taken");
    assert_eq!(fs::read(&actual).unwrap(), b"new");
}

#[cfg(target_os = "macos")]
#[test]
fn a_locked_target_cannot_prevent_saving_the_completed_download() {
    struct Unlock(File);
    impl Drop for Unlock {
        fn drop(&mut self) {
            // SAFETY: this descriptor owns the test file until it is unlocked.
            unsafe {
                libc::fchflags(self.0.as_raw_fd(), 0);
            }
        }
    }
    let root = Scratch::new();
    let chosen = root.path().join("chosen");
    fs::write(&chosen, b"old").unwrap();
    let original = Unlock(File::open(&chosen).unwrap());
    // SAFETY: lock only the new file in this test directory.
    if unsafe { libc::fchflags(original.0.as_raw_fd(), libc::UF_IMMUTABLE) } != 0 {
        return;
    }
    let stage = replacement(root.path(), &chosen);
    let actual = stage.publish(3).unwrap();
    assert_eq!(actual, root.path().join("chosen-1"));
    assert_eq!(fs::read(&chosen).unwrap(), b"old");
    assert_eq!(fs::read(actual).unwrap(), b"new");
    assert!(!stage.stage_path().exists());
}

#[test]
fn a_failed_reservation_cannot_remove_a_racing_writer() {
    let root = Scratch::new();
    let chosen = root.path().join("chosen");
    fs::write(&chosen, b"old").unwrap();
    let stage = replacement(root.path(), &chosen);
    fs::remove_file(&chosen).unwrap();
    let saved = stage
        .publish_with(3, |_, _, _| {
            if !chosen.exists() {
                fs::write(&chosen, b"racing").unwrap();
            }
            Err(Error::Unsupported)
        })
        .unwrap();
    assert_eq!(fs::read(chosen).unwrap(), b"racing");
    assert_eq!(fs::read(saved).unwrap(), b"new");
}
