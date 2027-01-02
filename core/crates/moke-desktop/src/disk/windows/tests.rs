// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    cell::RefCell,
    fs,
    os::windows::{
        fs::{FileTimesExt, OpenOptionsExt},
        process::CommandExt,
    },
    process::Command,
    time::Duration,
};
use tokio::{sync::oneshot, time::timeout};

const LIMIT: Duration = Duration::from_secs(15);

/// Test operations have no configurable destination. Only a freshly created,
/// verified direct child of the system temporary directory may be cleaned up.
struct Scratch(PathBuf, Identity);
impl Scratch {
    fn new() -> Self {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        assert!(temp.is_absolute() && temp.parent().is_some());
        let root = temp.join(format!("moke-disk-{}", crate::new_id().unwrap()));
        assert_eq!(root.parent(), Some(temp.as_path()));
        fs::create_dir(&root).unwrap();
        let id = Self::verify(&root);
        Self(root, id)
    }
    fn verify(root: &Path) -> Identity {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        assert_eq!(root.parent(), Some(temp.as_path()));
        assert!(
            root.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("moke-disk-")
        );
        let f = open(
            root,
            FILE_LIST_DIRECTORY,
            SHARE,
            FILE_FLAG_OPEN_REPARSE_POINT,
        )
        .unwrap();
        handles::directory(&f).unwrap()
    }
    fn path(&self) -> &Path {
        assert_eq!(Self::verify(&self.0), self.1);
        &self.0
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(self.path()).unwrap();
        assert!(!self.0.exists());
    }
}

async fn next(request: &mut Request) -> Update {
    timeout(LIMIT, request.next()).await.unwrap().unwrap()
}
async fn finish(mut request: Request) -> (Result<()>, u64) {
    loop {
        if let Update::Finished { result, removed } = next(&mut request).await {
            return (result, removed);
        }
    }
}
async fn execute(op: Operation) -> Result<()> {
    finish(Disk::default().start(op)).await.0
}
async fn list(path: &Path) -> (Directory, Vec<Item>, Request) {
    let mut request = Disk::default().start(Operation::List(path.to_owned()));
    let opened = next(&mut request).await;
    let Update::Opened(dir) = opened else {
        panic!("open: {opened:?}")
    };
    let mut names = Vec::new();
    let mut rows = Vec::new();
    loop {
        match next(&mut request).await {
            Update::Names(block) => {
                assert!(rows.is_empty() && (1..=BLOCK).contains(&block.len()));
                names.extend(block.into_iter().map(|n| (n.name, n.kind)));
            }
            Update::Details(block) => {
                assert!((1..=BLOCK).contains(&block.len()));
                for d in block {
                    let info = d.attributes.unwrap();
                    assert_eq!(names[rows.len()], (d.name, info.item.kind));
                    rows.push(info.item);
                }
            }
            Update::Listed { .. } => break,
            other => panic!("listing: {other:?}"),
        }
    }
    assert_eq!(rows.len(), names.len());
    (dir, rows, request)
}

fn get(rows: &[Item], name: &str) -> Item {
    rows.iter().find(|i| i.name == name).unwrap().clone()
}

type Hook = (&'static str, Box<dyn FnOnce() -> Result<()>>);
thread_local! { static HOOK:RefCell<Option<Hook>>=const {RefCell::new(None)}; }

pub(super) fn at(phase: &str) -> Result<()> {
    let hook = HOOK.with_borrow_mut(|slot| slot.take_if(|(stage, _)| *stage == phase));
    if let Some((_, change)) = hook {
        change()?;
    }
    Ok(())
}

fn during(
    op: Operation,
    phase: &'static str,
    action: impl FnOnce() -> Result<()> + Send + 'static,
) -> (Request, oneshot::Receiver<()>) {
    let (tx, rx) = oneshot::channel();
    let request = Disk::default().dispatch(op, LIMIT, move |op, work| {
        HOOK.set(Some((phase, Box::new(action))));
        let result = run(op, work);
        assert!(HOOK.take().is_none(), "unreached {phase}, got {result:?}");
        let _ = tx.send(());
        result
    });
    (request, rx)
}

#[test]
fn names_and_volume_keys_are_lexical_and_ids_keep_the_high_bits() {
    let hint = |s: &str| volume(s.as_ref());
    assert_eq!(hint(r"\\server\Share\x"), hint(r"\\?\UNC\SERVER\share\y\z"));
    assert_ne!(hint(r"\\server\share\x"), hint(r"\\server\other\x"));
    assert_eq!(hint(r"Z:\abc"), hint(r"\\?\Z:\abc"));
    for path in [
        r"folder",
        r"C:relative",
        r"\\.\PhysicalDrive0",
        r"C:\a\..\b",
        r"C:\a:b",
    ] {
        assert_eq!(names::path(path.as_ref()), Err(Error::Invalid));
    }
    let id = (1u128 << 96) + 77;
    let n = handles::make_id(
        3,
        FILE_ID_128 {
            Identifier: id.to_le_bytes(),
        },
        5,
    )
    .unwrap();
    assert_eq!(n.file, id);
    assert!(listed_offline(FILE_ATTRIBUTE_RECALL_ON_OPEN));
    assert!(offline(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS));
    assert_eq!(
        kind(FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY, 0),
        EntryKind::Symlink
    );
}

#[tokio::test]
async fn watch_buffers_changes_and_allows_renaming_and_removing_the_directory() {
    let root = Scratch::new();
    let old = root.path().join("before");
    let new = root.path().join("after");
    fs::create_dir(&old).unwrap();
    let (_, _, mut request) = list(&old).await;
    fs::write(old.join("a"), b"a").unwrap();
    assert!(matches!(next(&mut request).await, Update::Changed));
    assert_eq!(finish(request).await, (Ok(()), 0));
    fs::remove_file(old.join("a")).unwrap();
    let (_, _, watch) = list(&old).await;
    fs::rename(&old, &new).unwrap();
    fs::remove_dir(&new).unwrap();
    watch.cancel();
    assert_eq!(finish(watch).await.0, Err(Error::Cancelled));
}

#[tokio::test]
async fn exact_long_and_legacy_names_and_case_only_rename() {
    let root = Scratch::new();
    let folder = root.path().join("a".repeat(154)).join("b".repeat(141));
    fs::create_dir_all(&folder).unwrap();
    for name in ["NUL.txt", "name.", "tail "] {
        fs::write(folder.join(name), b"old").unwrap();
    }
    let raw = OsString::from_wide(&[0x64, 0xd800, 0x31]);
    fs::write(folder.join(&raw), b"raw").unwrap();
    let (directory, items, _watch) = list(&folder).await;
    assert_eq!(items.len(), 4);
    for n in ["NUL.txt", "name.", "tail "] {
        let item = get(&items, n);
        execute(Operation::Check(item.clone())).await.unwrap();
        assert_eq!(
            execute(Operation::Create {
                directory: directory.clone(),
                name: n.into(),
                folder: false
            })
            .await,
            Err(Error::Invalid)
        );
        execute(Operation::Remove(item)).await.unwrap();
    }
    let old = items.into_iter().find(|x| x.name == raw).unwrap();
    execute(Operation::Rename {
        item: old,
        name: "Case".into(),
    })
    .await
    .unwrap();
    let (_, items, _watch) = list(&folder).await;
    execute(Operation::Rename {
        item: get(&items, "Case"),
        name: "case".into(),
    })
    .await
    .unwrap();
    let (_, items, _watch) = list(&folder).await;
    assert_eq!(get(&items, "case").kind, EntryKind::Regular);
    assert_eq!(fs::read(folder.join("case")).unwrap(), b"raw");
    execute(Operation::Create {
        directory: directory.clone(),
        name: "dir".into(),
        folder: true,
    })
    .await
    .unwrap();
    execute(Operation::Create {
        directory,
        name: "file".into(),
        folder: false,
    })
    .await
    .unwrap();
    assert!(folder.join("dir").is_dir() && folder.join("file").is_file());
}

fn junction(root: &Path) {
    // Only fixed names within this test's temporary root are passed to cmd.
    let result = Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/J", r"tree\child", "safe"])
        .current_dir(root)
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[tokio::test]
async fn replacing_a_discovered_child_with_a_junction_stops_the_entire_removal() {
    let root = Scratch::new();
    let tree = root.path().join("tree");
    fs::create_dir_all(tree.join("child")).unwrap();
    let safe = root.path().join("safe");
    fs::create_dir(&safe).unwrap();
    fs::write(safe.join("keep"), b"z").unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    let base = root.path().to_owned();
    let (req, done) = during(
        Operation::Remove(get(&rows, "tree")),
        "descend",
        move || {
            fs::rename(base.join(r"tree\child"), base.join("original"))?;
            junction(&base);
            Ok(())
        },
    );
    assert_eq!(finish(req).await, (Err(Error::Changed), 0));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert!(tree.join("child").exists());
    let (_, rows, _watch) = list(&tree).await;
    assert_eq!(get(&rows, "child").kind, EntryKind::Symlink);
    let (_, rows, _watch) = list(root.path()).await;
    assert_eq!(
        finish(Disk::default().start(Operation::Remove(get(&rows, "tree")))).await,
        (Ok(()), 2)
    );
    assert_eq!(fs::read(safe.join("keep")).unwrap(), b"z");
}

#[tokio::test]
async fn rename_does_not_replace_a_new_target_or_a_changed_source() {
    let root = Scratch::new();
    let source = root.path().join("old");
    let target = root.path().join("new");
    fs::write(&source, b"one").unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    let old = get(&rows, "old");
    let (req, done) = during(
        Operation::Rename {
            item: old.clone(),
            name: "new".into(),
        },
        "rename",
        move || Ok(fs::write(target, b"two")?),
    );
    assert_eq!(finish(req).await.0, Err(Error::Exists));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(root.path().join("new")).unwrap(), b"two");
    fs::rename(&source, root.path().join("other")).unwrap();
    fs::write(&source, b"three").unwrap();
    assert_eq!(execute(Operation::Remove(old)).await, Err(Error::Changed));
    assert_eq!(fs::read(source).unwrap(), b"three");
}

#[tokio::test]
async fn busy_and_read_only_files_are_not_forced_open_or_removed() {
    let root = Scratch::new();
    let path = root.path().join("file");
    fs::write(&path, b"data").unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    let remove = || Operation::Remove(get(&rows, "file"));
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&path)
        .unwrap();
    assert_eq!(execute(remove()).await, Err(Error::InUse));
    drop(lock);
    let permissions = fs::metadata(&path).unwrap().permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).unwrap();
    let (_, read_only_items, _watch) = list(root.path()).await;
    let result = execute(Operation::Remove(get(&read_only_items, "file"))).await;
    fs::set_permissions(&path, permissions).unwrap();
    assert_eq!(result, Err(Error::Denied));
    assert_eq!(fs::read(&path).unwrap(), b"data");
}

#[tokio::test]
async fn copy_never_publishes_partial_data_or_replaces_a_changed_destination() {
    let root = Scratch::new();
    let source = root.path().join("input");
    let target = root.path().join("output");
    fs::write(&source, b"complete").unwrap();
    fs::write(&target, b"prior").unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    let copy = |replace| Operation::Copy {
        source: source.clone(),
        directory: directory.clone(),
        name: "output".into(),
        replace,
    };
    let replace = || copy(Some(get(&rows, "output")));
    assert_eq!(execute(copy(None)).await, Err(Error::Exists));
    let (req, done) = during(replace(), "sync", || Err(code(ERROR_DISK_FULL)));
    assert_eq!(finish(req).await.0, Err(Error::Full));
    timeout(LIMIT, done).await.unwrap().unwrap();
    let (signal, ready) = oneshot::channel();
    let (resume, wait) = std::sync::mpsc::channel();
    let (req, done) = during(replace(), "replace", move || {
        signal.send(()).unwrap();
        wait.recv_timeout(LIMIT).unwrap();
        Ok(())
    });
    timeout(LIMIT, ready).await.unwrap().unwrap();
    req.cancel();
    resume.send(()).unwrap();
    assert_eq!(finish(req).await.0, Err(Error::Cancelled));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"prior");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    let changed = target.clone();
    let (req, done) = during(replace(), "replace", move || {
        fs::rename(&changed, changed.with_extension("old"))?;
        fs::write(changed, b"new")?;
        Ok(())
    });
    assert_eq!(finish(req).await.0, Err(Error::Changed));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"new");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
    let (_, rows, _watch) = list(root.path()).await;
    execute(copy(Some(get(&rows, "output")))).await.unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"complete");
    assert_eq!(fs::read(&source).unwrap(), b"complete");
}

#[tokio::test]
async fn copy_carries_the_source_zone_and_preserves_destination_attributes() {
    let root = Scratch::new();
    let source = root.path().join("origin");
    let dest = root.path().join("result");
    fs::write(&source, b"file").unwrap();
    let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
    fs::write(root.path().join("origin:Zone.Identifier"), mark).unwrap();
    let (directory, _, _watch) = list(root.path()).await;
    let copy = |replace| Operation::Copy {
        source: source.clone(),
        directory: directory.clone(),
        name: "result".into(),
        replace,
    };
    execute(copy(None)).await.unwrap();
    let stream = root.path().join("result:Zone.Identifier");
    assert_eq!(fs::read(&stream).unwrap(), mark);
    fs::write(&stream, b"prior").unwrap();
    let name = names::path(&dest).unwrap();
    // SAFETY: name is a terminated path to the file created above.
    assert_ne!(
        unsafe { SetFileAttributesW(name.as_ptr(), FILE_ATTRIBUTE_HIDDEN) },
        0
    );
    let (_, items, _watch) = list(root.path()).await;
    execute(copy(Some(get(&items, "result")))).await.unwrap();
    let file = open(&dest, FILE_READ_ATTRIBUTES, SHARE, 0).unwrap();
    assert_ne!(
        basic(&file).unwrap().FileAttributes & FILE_ATTRIBUTE_HIDDEN,
        0
    );
    assert_eq!(fs::read(stream).unwrap(), mark);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
}

#[tokio::test]
async fn replacement_fails_when_the_parent_path_no_longer_names_the_original_directory() {
    let root = Scratch::new();
    let path = root.path().join("sub");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("leaf"), b"x").unwrap();
    let (directory, rows, watch) = list(&path).await;
    fs::rename(&path, root.path().join("moved")).unwrap();
    watch.cancel();
    fs::create_dir(&path).unwrap();
    fs::write(path.join("leaf"), b"keep").unwrap();
    assert_eq!(
        execute(Operation::Remove(get(&rows, "leaf"))).await,
        Err(Error::Changed)
    );
    assert_eq!(
        execute(Operation::Create {
            directory,
            name: "new".into(),
            folder: false
        })
        .await,
        Err(Error::Changed)
    );
    assert_eq!(fs::read(path.join("leaf")).unwrap(), b"keep");
    assert!(!path.join("new").exists());
}

#[tokio::test]
async fn close_failure_and_in_place_edits_never_publish() {
    let root = Scratch::new();
    let source = root.path().join("input");
    let target = root.path().join("dest");
    fs::write(&source, b"from").unwrap();
    fs::write(&target, b"kept").unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    let op = || Operation::Copy {
        source: source.clone(),
        directory: directory.clone(),
        name: "dest".into(),
        replace: Some(get(&rows, "dest")),
    };
    let (request, done) = during(op(), "close", || Err(Error::Full));
    assert_eq!(finish(request).await.0, Err(Error::Full));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"kept");
    let path = source.clone();
    let (request, done) = during(op(), "sync", move || {
        let file = fs::OpenOptions::new().write(true).read(true).open(&path)?;
        let old = basic(&file)?;
        fs::write(&path, b"edit")?;
        let changed = FILE_BASIC_INFO {
            LastWriteTime: old.LastWriteTime,
            ChangeTime: old.ChangeTime + 1,
            ..Default::default()
        };
        // SAFETY: set deterministic timestamps on this test's own file.
        assert_ne!(
            unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle(),
                    FileBasicInfo,
                    (&raw const changed).cast(),
                    size_of_val(&changed) as u32,
                )
            },
            0
        );
        Ok(())
    });
    assert_eq!(finish(request).await.0, Err(Error::Changed));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(target).unwrap(), b"kept");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
}

#[tokio::test]
async fn a_late_collision_cannot_replace_an_exclusive_copy() {
    let root = Scratch::new();
    let src = root.path().join("input");
    let dest = root.path().join("later");
    fs::write(&src, b"new").unwrap();
    let (directory, _, _watch) = list(root.path()).await;
    let (request, done) = during(
        Operation::Copy {
            source: src,
            directory,
            name: "later".into(),
            replace: None,
        },
        "replace",
        move || Ok(fs::write(dest, b"kept")?),
    );
    assert_eq!(finish(request).await.0, Err(Error::Exists));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(root.path().join("later")).unwrap(), b"kept");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
}

#[tokio::test]
async fn an_ejectable_volume_releases_the_directory_before_listing_completes() {
    let root = Scratch::new();
    let path = root.path().join("removable");
    fs::create_dir(&path).unwrap();
    let (mut req, done) = during(Operation::List(path.clone()), "removable", || {
        Err(Error::Unsupported)
    });
    assert!(matches!(next(&mut req).await, Update::Opened(_)));
    assert!(matches!(
        next(&mut req).await,
        Update::Listed { watching: false }
    ));
    assert_eq!(finish(req).await.0, Ok(()));
    timeout(LIMIT, done).await.unwrap().unwrap();
    fs::remove_dir(path).unwrap();
}

#[tokio::test]
async fn a_growing_log_can_be_moved_or_deleted_but_not_overwritten_or_swapped() {
    let tmp = Scratch::new();
    crate::disk::tests::log_changes(tmp.path()).await;
}

#[tokio::test]
async fn removing_hard_links_in_one_or_more_directories_preserves_outside_links() {
    let root = Scratch::new();
    let outside = root.path().join("outside");
    fs::write(&outside, b"keep").unwrap();
    for nested in [false, true] {
        let tree = root.path().join("tree");
        fs::create_dir(&tree).unwrap();
        let other = if nested {
            let sub = tree.join("sub");
            fs::create_dir(&sub).unwrap();
            sub.join("b")
        } else {
            tree.join("b")
        };
        fs::hard_link(&outside, tree.join("a")).unwrap();
        fs::hard_link(&outside, other).unwrap();
        let (_, rows, _watch) = list(root.path()).await;
        let request = Disk::default().start(Operation::Remove(get(&rows, "tree")));
        assert_eq!(finish(request).await, (Ok(()), 3 + u64::from(nested)));
        assert!(!tree.exists());
        assert_eq!(fs::read(&outside).unwrap(), b"keep");
    }
}

#[tokio::test]
async fn removal_skips_missing_children_and_picks_up_new_entries() {
    let root = Scratch::new();
    let tree = root.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("gone"), b"one").unwrap();
    fs::write(tree.join("edited"), b"two").unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    let path = tree.clone();
    let (req, done) = during(
        Operation::Remove(get(&rows, "tree")),
        "descend",
        move || {
            fs::remove_file(path.join("gone"))?;
            fs::write(path.join("edited"), b"changed")?;
            fs::create_dir(path.join("new"))?;
            fs::write(path.join("new").join("added"), b"three")?;
            Ok(())
        },
    );
    // The other process removed "gone". Only our own removals count.
    assert_eq!(finish(req).await, (Ok(()), 4));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert!(!tree.exists());
}

#[tokio::test]
async fn a_timestamp_change_does_not_replace_the_selected_directory() {
    let root = Scratch::new();
    let tree = root.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("keep"), b"safe").unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    open(&tree, FILE_WRITE_ATTRIBUTES, SHARE, 0)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let request = Disk::default().start(Operation::Remove(get(&rows, "tree")));
    assert_eq!(finish(request).await, (Ok(()), 2));
    assert!(!tree.exists());
}

#[tokio::test]
async fn removal_stops_before_entering_a_substituted_directory() {
    let root = Scratch::new();
    let tree = root.path().join("tree");
    fs::create_dir_all(tree.join("child")).unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    let path = tree.join("child");
    let moved = root.path().join("moved");
    let (req, done) = during(
        Operation::Remove(get(&rows, "tree")),
        "descend",
        move || {
            fs::rename(&path, moved)?;
            fs::create_dir(&path)?;
            fs::write(path.join("keep"), b"safe")?;
            Ok(())
        },
    );
    assert_eq!(finish(req).await, (Err(Error::Changed), 0));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(tree.join("child").join("keep")).unwrap(), b"safe");
}

thread_local! {
    static STALE_SCANS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

// A stale network listing reports the same absent name on every scan.
pub(super) fn stale_name() -> Option<OsString> {
    let count = STALE_SCANS.get()?;
    STALE_SCANS.set(Some(count + 1));
    Some("missing".into())
}

#[tokio::test]
async fn a_batch_of_missing_entries_ends_with_one_directory_delete_attempt() {
    for occupied in [false, true] {
        let root = Scratch::new();
        let tree = root.path().join("tree");
        fs::create_dir(&tree).unwrap();
        if occupied {
            fs::write(tree.join("late"), b"keep").unwrap();
        }
        let (_, rows, _watch) = list(root.path()).await;
        let op = Operation::Remove(get(&rows, "tree"));
        let (tx, done) = oneshot::channel();
        let request = Disk::default().dispatch(op, LIMIT, move |op, work| {
            STALE_SCANS.set(Some(0));
            let result = run(op, work);
            let _ = tx.send(STALE_SCANS.take());
            result
        });
        let result = timeout(Duration::from_secs(5), finish(request)).await;
        let scans = timeout(LIMIT, done).await.unwrap().unwrap();
        let result = result.expect("missing entries must not keep a deletion alive");
        assert_eq!(scans, Some(1));
        if occupied {
            assert_eq!(result, (Err(Error::Changed), 0));
            assert_eq!(fs::read(tree.join("late")).unwrap(), b"keep");
        } else {
            assert_eq!(result, (Ok(()), 1));
            assert!(!tree.exists());
        }
    }
}

#[tokio::test]
async fn a_selected_file_replaced_after_parent_verification_survives() {
    let root = Scratch::new();
    let file = root.path().join("selected");
    fs::write(&file, b"old").unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    let path = file.clone();
    let (request, done) = during(
        Operation::Remove(get(&rows, "selected")),
        "remove_selected",
        move || {
            fs::rename(&path, path.with_extension("old"))?;
            fs::write(path, b"new")?;
            Ok(())
        },
    );
    assert_eq!(finish(request).await, (Err(Error::Changed), 0));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"new");
    assert_eq!(fs::read(file.with_extension("old")).unwrap(), b"old");
}

#[tokio::test]
async fn the_selected_directory_identity_is_rechecked_after_descent() {
    let root = Scratch::new();
    let tree = root.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("removed"), b"x").unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    let path = tree.clone();
    let (request, done) = during(
        Operation::Remove(get(&rows, "tree")),
        "remove_directory",
        move || {
            // The open directory cannot be renamed. Change its creation
            // timestamp while preserving its file number.
            let file = open(&path, FILE_WRITE_ATTRIBUTES, SHARE, 0)?;
            file.set_times(fs::FileTimes::new().set_created(std::time::UNIX_EPOCH))?;
            Ok(())
        },
    );
    assert_eq!(finish(request).await, (Err(Error::Changed), 1));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 0);
}

#[tokio::test]
async fn deleting_a_tree_stops_on_the_first_error_and_counts_acknowledged_entries() {
    let root = Scratch::new();
    let tree = root.path().join("set");
    fs::create_dir(&tree).unwrap();
    for name in ["one", "two", "three"] {
        fs::write(tree.join(name), b"ok").unwrap();
    }
    let (_, rows, _watch) = list(root.path()).await;
    let inspect = tree.clone();
    let (req, done) = during(Operation::Remove(get(&rows, "set")), "descend", move || {
        HOOK.set(Some((
            "descend",
            Box::new(move || {
                assert_eq!(fs::read_dir(inspect).unwrap().count(), 2);
                Err(Error::Denied)
            }),
        )));
        Ok(())
    });
    assert_eq!(finish(req).await, (Err(Error::Denied), 1));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 2);
}

#[tokio::test]
async fn staging_changed_after_close_is_neither_published_nor_removed() {
    let root = Scratch::new();
    let dir = root.path().to_owned();
    let source = dir.join("input");
    let target = dir.join("dest");
    fs::write(&source, b"from").unwrap();
    fs::write(&target, b"kept").unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    let (tx, rx) = oneshot::channel();
    let (request, done) = during(
        Operation::Copy {
            source,
            directory,
            name: "dest".into(),
            replace: Some(get(&rows, "dest")),
        },
        "replace",
        move || {
            let stage = fs::read_dir(dir)?
                .map(|e| e.unwrap().path())
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".moke-")
                })
                .unwrap();
            fs::write(&stage, b"edit")?;
            File::options()
                .write(true)
                .open(&stage)?
                .set_modified(std::time::UNIX_EPOCH)?;
            tx.send(stage).unwrap();
            Ok(())
        },
    );
    assert_eq!(finish(request).await.0, Err(Error::Changed));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(target).unwrap(), b"kept");
    assert_eq!(
        fs::read(timeout(LIMIT, rx).await.unwrap().unwrap()).unwrap(),
        b"edit"
    );
}

#[tokio::test]
async fn a_short_read_never_replaces_the_destination() {
    let root = Scratch::new();
    let source = root.path().join("input");
    let target = root.path().join("dest");
    fs::write(&source, b"whole file").unwrap();
    fs::write(&target, b"original").unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    let (request, done) = during(
        Operation::Copy {
            source: source.clone(),
            directory,
            name: "dest".into(),
            replace: Some(get(&rows, "dest")),
        },
        "before_read",
        move || {
            let before = basic(&File::open(&source)?)?;
            fs::write(&source, b"whole")?;
            HOOK.set(Some((
                "sync",
                Box::new(move || {
                    fs::write(&source, b"whole file")?;
                    let file = File::options().write(true).open(source)?;
                    let times = FILE_BASIC_INFO {
                        LastWriteTime: before.LastWriteTime,
                        ChangeTime: before.ChangeTime,
                        ..Default::default()
                    };
                    // SAFETY: the file and time values belong to this test.
                    assert_ne!(
                        unsafe {
                            SetFileInformationByHandle(
                                file.as_raw_handle(),
                                FileBasicInfo,
                                (&raw const times).cast(),
                                size_of_val(&times) as u32,
                            )
                        },
                        0
                    );
                    Ok(())
                }),
            )));
            Ok(())
        },
    );
    assert_eq!(finish(request).await.0, Err(Error::Changed));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(target).unwrap(), b"original");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
}

#[tokio::test]
async fn a_hard_link_change_does_not_invalidate_the_selected_name() {
    let root = Scratch::new();
    let path = root.path().join("one");
    fs::write(&path, b"saved").unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    fs::hard_link(&path, root.path().join("two")).unwrap();
    execute(Operation::Check(get(&rows, "one"))).await.unwrap();
    execute(Operation::Remove(get(&rows, "one"))).await.unwrap();
    assert_eq!(fs::read(root.path().join("two")).unwrap(), b"saved");
}

#[tokio::test]
async fn confirmed_removal_includes_read_only_children() {
    let root = Scratch::new();
    let dir = root.path().join("folder");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("object");
    fs::write(&path, b"data").unwrap();
    let mut permissions = path.metadata().unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let mut folder_permissions = dir.metadata().unwrap().permissions();
    folder_permissions.set_readonly(true);
    fs::set_permissions(&dir, folder_permissions).unwrap();
    let (_, rows, _watch) = list(root.path()).await;
    assert_eq!(
        finish(Disk::default().start(Operation::Remove(get(&rows, "folder")))).await,
        (Ok(()), 2)
    );
    assert!(!dir.exists());
}

#[tokio::test]
async fn changing_file_contents_still_allows_rename_but_not_replacement() {
    let root = Scratch::new();
    let file = root.path().join("draft");
    fs::write(&file, b"x").unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    fs::write(&file, b"longer").unwrap();
    let input = root.path().join("input");
    fs::write(&input, b"new").unwrap();
    let item = get(&rows, "draft");
    assert_eq!(
        execute(Operation::Copy {
            source: input,
            directory,
            name: item.name.clone(),
            replace: Some(item.clone())
        })
        .await,
        Err(Error::Changed)
    );
    execute(Operation::Rename {
        item,
        name: "renamed".into(),
    })
    .await
    .unwrap();
    assert_eq!(fs::read(root.path().join("renamed")).unwrap(), b"longer");
}

#[tokio::test]
async fn an_unremovable_backup_has_a_distinct_recoverable_name() {
    let root = Scratch::new();
    let source = root.path().join("source");
    fs::write(&source, b"new").unwrap();
    fs::write(root.path().join("original"), b"saved").unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    let op = Operation::Copy {
        source,
        directory,
        name: "original".into(),
        replace: Some(get(&rows, "original")),
    };
    let (mut req, done) = during(op.clone(), "backup_cleanup", || Err(Error::Denied));
    loop {
        let update = next(&mut req).await;
        if let Update::Finished { result, .. } = update {
            result.unwrap();
            assert!(
                matches!(req.change(&op, update), Some(moke_app::files::Answer::Retained {
                path, result: Ok(())
            }) if Some(path.clone()) == req.backup_path())
            );
            break;
        }
    }
    timeout(LIMIT, done).await.unwrap().unwrap();
    let backup = req.backup_path().unwrap();
    assert_eq!(backup.parent(), Some(root.path()));
    assert!(
        backup
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("original.moke-backup-")
    );
    assert_eq!(fs::read(backup).unwrap(), b"saved");
    assert_eq!(fs::read(root.path().join("original")).unwrap(), b"new");
}

#[tokio::test]
async fn a_volume_without_file_ids_still_lists_its_contents() {
    let root = Scratch::new();
    fs::write(root.path().join("visible"), b"x").unwrap();
    let (mut req, done) = during(
        Operation::List(root.path().to_owned()),
        "directory_id",
        || Err(Error::Unsupported),
    );
    let Update::Opened(directory) = next(&mut req).await else {
        panic!("expected a listing")
    };
    assert!(matches!(next(&mut req).await,Update::Names(block) if block[0].name=="visible"));
    assert!(!directory.identifiable());
    let Update::Details(block) = next(&mut req).await else {
        panic!()
    };
    let item = block[0].attributes.as_ref().unwrap().item.clone();
    assert!(!item.identifiable());
    assert_eq!(
        execute(Operation::Read {
            item,
            offset: 0,
            limit: 1
        })
        .await,
        Err(Error::Unsupported)
    );
    assert!(matches!(
        next(&mut req).await,
        Update::Listed { watching: false }
    ));
    assert_eq!(finish(req).await.0, Ok(()));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(
        execute(Operation::Create {
            directory,
            name: "other".into(),
            folder: false
        })
        .await,
        Err(Error::Unsupported)
    );
}

#[test]
fn remote_errors_and_cloud_attributes_keep_their_meaning() {
    use windows_sys::Win32::System::SystemServices::*;
    assert_eq!(code(ERROR_WRITE_PROTECT), Error::ReadOnly);
    assert_eq!(code(ERROR_ACCESS_DENIED), Error::Denied);
    assert!(!disconnected(Path::new(r"\\server\share")));
    for n in [1, 50, 87, 124] {
        assert!(handles::unsupported(n));
    }
    for n in [1175, 1176] {
        assert_eq!(code(n), Error::InUse);
    }
    assert_eq!(
        Error::from(io::Error::from_raw_os_error(ERROR_NETNAME_DELETED as i32)),
        Error::Unavailable
    );
    let flags = FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY;
    assert_eq!(kind(flags, IO_REPARSE_TAG_CLOUD_7), EntryKind::Directory);
    assert_eq!(
        kind(FILE_ATTRIBUTE_REPARSE_POINT, IO_REPARSE_TAG_CLOUD),
        EntryKind::Regular
    );
    for tag in [
        IO_REPARSE_TAG_MOUNT_POINT,
        IO_REPARSE_TAG_SYMLINK,
        0,
        0x12345678,
    ] {
        assert_eq!(kind(flags, tag), EntryKind::Symlink);
    }
    assert!(listed_offline(FILE_ATTRIBUTE_RECALL_ON_OPEN));
    assert!(!offline(FILE_ATTRIBUTE_RECALL_ON_OPEN));
    assert_eq!(
        kind(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, 0),
        EntryKind::Regular
    );
}

#[tokio::test]
async fn disk_worker_suppresses_critical_error_dialogs() {
    let root = Scratch::new();
    let (directory, _, _watch) = list(root.path()).await;
    let op = Operation::Create {
        directory,
        name: "item".into(),
        folder: false,
    };
    let request = Disk::default().dispatch(op, LIMIT, |op, work| {
        // SAFETY: only this disposable worker is affected.
        assert_ne!(unsafe { SetThreadErrorMode(0, null_mut()) }, 0);
        run(op, work)?;
        assert_ne!(unsafe { GetThreadErrorMode() } & 1, 0);
        Ok(())
    });
    assert_eq!(finish(request).await.0, Ok(()));
}

#[test]
fn failed_legacy_deletion_restores_the_read_only_flag() {
    let root = Scratch::new();
    let path = root.path().join("object");
    fs::write(&path, b"read only").unwrap();
    let original = path.metadata().unwrap().permissions();
    let mut read_only = original.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).unwrap();
    // Attribute writes are allowed, but deletion through this handle is not.
    let file = open(&path, FILE_WRITE_ATTRIBUTES, SHARE, 0).unwrap();
    let result = handles::delete_legacy_child(&file);
    let restored = path.metadata().unwrap().permissions().readonly();
    fs::set_permissions(&path, original).unwrap();
    assert_eq!(result, Err(Error::Denied));
    assert!(restored);
}

#[test]
fn backup_names_fit_one_component_and_keep_the_original_prefix() {
    let name = OsString::from("文".repeat(208) + "🗂.txt");
    let backup = write::backup_name(&name).unwrap();
    assert!(backup.encode_wide().count() <= 255);
    let text = backup.to_str().unwrap();
    let (prefix, number) = text.split_once(".moke-backup-").unwrap();
    assert!(name.to_str().unwrap().starts_with(prefix));
    assert_eq!(number.len(), 32);
}

#[test]
fn a_busy_replacement_is_retried_but_a_disk_error_is_not() {
    let mut seen = 0;
    let result = retry(|| {
        seen += 1;
        Err::<(), _>(if seen == 1 { code(1175) } else { Error::Full })
    });
    assert_eq!(result, Err(Error::Full));
    assert_eq!(seen, 2);
}

#[test]
fn legacy_removal_restores_read_only_on_the_remaining_link() {
    let root = Scratch::new();
    let victim = root.path().join("victim");
    let remaining = root.path().join("remaining");
    fs::write(&victim, b"saved").unwrap();
    fs::hard_link(&victim, &remaining).unwrap();
    let permissions = victim.metadata().unwrap().permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&victim, read_only).unwrap();
    let file = open(&victim, FILE_WRITE_ATTRIBUTES | DELETE, SHARE, 0).unwrap();
    let result = handles::delete_legacy_child(&file);
    drop(file);
    let preserved = remaining.metadata().unwrap().permissions().readonly();
    fs::set_permissions(&remaining, permissions).unwrap();
    result.unwrap();
    assert!(!victim.exists());
    assert!(preserved);
    assert_eq!(fs::read(remaining).unwrap(), b"saved");
}

#[tokio::test]
async fn failed_in_place_write_preserves_the_complete_recovery_copy() {
    let root = Scratch::new();
    let input = root.path().join("source");
    let output = root.path().join("dest");
    let data = vec![42; 600_000];
    fs::write(&input, &data).unwrap();
    fs::write(&output, b"short").unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    let op = Operation::Copy {
        source: input,
        directory,
        name: "dest".into(),
        replace: Some(get(&rows, "dest")),
    };
    let (mut req, done) = during(op.clone(), "in_place", || {
        HOOK.set(Some(("mid_write", Box::new(|| Err(Error::Offline)))));
        Err(Error::Denied)
    });
    loop {
        let update = next(&mut req).await;
        if let Update::Finished { result, .. } = update {
            assert_eq!(result, Err(Error::Io));
            assert!(
                matches!(req.change(&op, update), Some(moke_app::files::Answer::Retained {
                path, result: Err("files.copyFailed")
            }) if Some(path.clone()) == req.backup_path())
            );
            break;
        }
    }
    timeout(LIMIT, done).await.unwrap().unwrap();
    let saved = req.backup_path().unwrap();
    assert_eq!(
        saved.parent().unwrap().canonicalize().unwrap(),
        std::env::temp_dir().canonicalize().unwrap()
    );
    assert!(
        saved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".moke-copy-")
    );
    let recovered = fs::read(&saved).unwrap();
    fs::remove_file(&saved).unwrap();
    assert!(!saved.exists());
    assert_eq!(recovered, data);
    assert!(output.metadata().unwrap().len() < data.len() as u64);
}

#[tokio::test]
async fn cancellation_after_the_first_write_finishes_in_place_and_truncates() {
    let root = Scratch::new();
    let source = root.path().join("source");
    let dest = root.path().join("dest");
    let link = root.path().join("link");
    let data = vec![37; 500_003];
    fs::write(&source, &data).unwrap();
    fs::write(root.path().join("source:Zone.Identifier"), b"origin").unwrap();
    fs::write(&dest, vec![0; 710_000]).unwrap();
    fs::write(root.path().join("dest:Zone.Identifier"), b"previous origin").unwrap();
    fs::hard_link(&dest, &link).unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    let (tx, rx) = oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let (mut req, done) = during(
        Operation::Copy {
            source,
            directory,
            name: "dest".into(),
            replace: Some(get(&rows, "dest")),
        },
        "in_place",
        move || {
            HOOK.set(Some((
                "mid_write",
                Box::new(move || {
                    tx.send(()).unwrap();
                    wait.recv_timeout(LIMIT).unwrap();
                    Ok(())
                }),
            )));
            Err(Error::Denied)
        },
    );
    timeout(LIMIT, rx).await.unwrap().unwrap();
    req.cancel();
    release.send(()).unwrap();
    loop {
        if let Update::Finished { result, .. } = next(&mut req).await {
            result.unwrap();
            break;
        }
    }
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(req.backup_path(), None);
    assert_eq!(fs::read(dest).unwrap(), data);
    assert_eq!(fs::read(link).unwrap(), data);
    assert_eq!(
        fs::read(root.path().join("dest:Zone.Identifier")).unwrap(),
        b"origin"
    );
}

#[tokio::test]
async fn a_merged_creation_time_does_not_invalidate_staging() {
    let root = Scratch::new();
    let source = root.path().join("new");
    fs::write(&source, b"contents").unwrap();
    let (directory, _, _watch) = list(root.path()).await;
    let base = root.path().to_owned();
    let (req, done) = during(
        Operation::Copy {
            source,
            directory,
            name: "destination".into(),
            replace: None,
        },
        "replace",
        move || {
            let stage = fs::read_dir(base)?
                .map(|e| e.unwrap().path())
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".moke-copy-")
                })
                .unwrap();
            File::options()
                .write(true)
                .open(stage)?
                .set_times(fs::FileTimes::new().set_created(std::time::UNIX_EPOCH))?;
            Ok(())
        },
    );
    assert_eq!(finish(req).await, (Ok(()), 0));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(
        fs::read(root.path().join("destination")).unwrap(),
        b"contents"
    );
}

#[tokio::test]
async fn a_late_destination_change_prevents_in_place_writes() {
    let root = Scratch::new();
    let source = root.path().join("source");
    let output = root.path().join("target");
    fs::write(&source, b"input").unwrap();
    fs::write(&output, b"old").unwrap();
    let (directory, rows, _watch) = list(root.path()).await;
    let path = output.clone();
    let (req, done) = during(
        Operation::Copy {
            source,
            directory,
            name: "target".into(),
            replace: Some(get(&rows, "target")),
        },
        "in_place",
        move || {
            HOOK.set(Some((
                "replace",
                Box::new(move || {
                    fs::write(path, b"edited by another writer")?;
                    Ok(())
                }),
            )));
            Err(Error::Denied)
        },
    );
    assert_eq!(finish(req).await, (Err(Error::Changed), 0));
    timeout(LIMIT, done).await.unwrap().unwrap();
    assert_eq!(fs::read(output).unwrap(), b"edited by another writer");
}

#[tokio::test]
async fn previews_check_the_selected_file_and_leave_the_monitor_alone() {
    let tmp = Scratch::new();
    fs::write(tmp.path().join("sample"), b"abcdef").unwrap();
    read::check_ranges(tmp.path()).await;
}

#[tokio::test]
async fn preview_explicit_file_links_and_keep_directory_link_paths() {
    let tmp = Scratch::new();
    read::check_links(tmp.path()).await;
}

#[test]
fn a_resumed_download_pins_both_original_objects_and_never_adopts_a_link() {
    use grant::Grant;
    use std::io::Write;
    let temp = Scratch::new();
    let dir = temp.path().join("out");
    fs::create_dir(&dir).unwrap();
    let raw = OsString::from_wide(&[b'x' as u16, 0xd800, b'y' as u16]);
    let name = dir.join(raw);
    let save = Grant::capture(&name, true).unwrap().encode().unwrap();
    let (download, mut file) = Grant::download(temp.path(), "ignored", Some(&save)).unwrap();
    file.write_all(b"part").unwrap();
    drop(file);
    let encoded = download.encode().unwrap();
    assert!(!encoded.contains("volume"));
    let restored = Grant::decode(&encoded).unwrap();
    assert_eq!(restored.path(), name);
    assert_eq!(restored.inspect().unwrap().0, 4);
    drop(restored.open(false, true).unwrap());
    assert!(restored.open(true, false).is_err());
    assert_eq!(restored.abandon(), Err(Error::Changed));
    let link = dir.join("other");
    fs::hard_link(&name, &link).unwrap();
    assert_eq!(restored.open(false, true).unwrap_err(), Error::Changed);
    fs::remove_file(&link).unwrap();
    let old = temp.path().join("old");
    fs::rename(&dir, &old).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::write(&name, "replacement").unwrap();
    assert_eq!(restored.open(false, true).unwrap_err(), Error::Changed);
    assert_eq!(fs::read(&name).unwrap(), b"replacement");
}

#[test]
fn an_unfinished_download_is_deleted_only_as_the_task_left_it() {
    use grant::Grant;
    use std::io::Write;
    let temp = Scratch::new();
    let dir = temp.path();
    let path = dir.join("log.txt");
    let begin = || {
        let (file, mut output) = Grant::download(dir, "log.txt", None).unwrap();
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

    let (file, left) = begin();
    let mut other = fs::OpenOptions::new().append(true).open(&path).unwrap();
    other.write_all(b"s").unwrap();
    // A program still has it open to write.
    assert!(file.discard(left).is_err());
    drop(other);
    let now = file.discard(left).unwrap().unwrap();
    assert_eq!(now.0, 5);
    assert_eq!(fs::read(&path).unwrap(), b"parts");

    let moved = dir.join("moved.txt");
    fs::rename(&path, &moved).unwrap();
    assert_eq!(file.discard(now), Err(Error::Missing));
    fs::write(&path, b"parts").unwrap();
    assert_eq!(file.measure(), Err(Error::Changed));
    assert_eq!(file.discard(now), Err(Error::Changed));
    fs::remove_file(&path).unwrap();
    fs::hard_link(&moved, &path).unwrap();
    assert_eq!(file.discard(now), Err(Error::Changed));
    assert_eq!(fs::read(&moved).unwrap(), b"parts");

    fs::write(&path, b"local").unwrap();
    let save = Grant::capture(&path, true).unwrap().encode().unwrap();
    let (staged, _) = Grant::download(dir, "log.txt", Some(&save)).unwrap();
    assert_eq!(staged.measure(), Err(Error::Invalid));
    assert_eq!(staged.discard((0, 0)), Err(Error::Invalid));
    assert!(staged.stage_path().exists());
}

#[test]
fn staged_downloads_publish_only_over_an_unchanged_selection() {
    use grant::Grant;
    use std::io::Write;
    let temp = Scratch::new();
    let dir = temp.path();
    let chosen = dir.join("chosen.txt");
    fs::write(&chosen, b"before").unwrap();
    let download = || {
        let save = Grant::capture(&chosen, true).unwrap().encode().unwrap();
        let (grant, mut file) = Grant::download(dir, "server.txt", Some(&save)).unwrap();
        file.write_all(b"from server").unwrap();
        drop(file);
        assert!(grant.staged());
        Grant::decode(&grant.encode().unwrap()).unwrap()
    };
    let staged = download();
    assert_eq!(staged.publish(12), Err(Error::Changed));
    assert_eq!(fs::read(&chosen).unwrap(), b"before");
    assert_eq!(staged.publish(11).unwrap(), chosen);
    assert_eq!(fs::read(&chosen).unwrap(), b"from server");
    assert!(!staged.stage_path().exists());
    fs::write(&chosen, b"important").unwrap();
    let staged = download();
    let handle = open(&chosen, FILE_WRITE_ATTRIBUTES, SHARE, 0).unwrap();
    let flags = basic(&handle).unwrap().FileAttributes;
    handles::set_basic(&handle, flags ^ FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, 0).unwrap();
    drop(handle);
    let first = dir.join(moke_domain::files::candidate("chosen.txt", 1));
    fs::write(&first, b"taken").unwrap();
    let other = staged.publish(11).unwrap();
    assert_eq!(
        other,
        dir.join(moke_domain::files::candidate("chosen.txt", 2))
    );
    assert_eq!(fs::read(&first).unwrap(), b"taken");
    assert_eq!(fs::read(&other).unwrap(), b"from server");
    assert_eq!(fs::read(&chosen).unwrap(), b"important");
    let staged = download();
    fs::rename(staged.stage_path(), dir.join("retained")).unwrap();
    fs::write(staged.stage_path(), b"not ours").unwrap();
    assert_eq!(staged.remove_stage(), Err(Error::Changed));
    assert_eq!(fs::read(staged.stage_path()).unwrap(), b"not ours");
    let staged = download();
    staged.remove_stage().unwrap();
    staged.remove_stage().unwrap();
    assert!(!staged.stage_path().exists());
}

#[test]
fn an_exclusive_reader_or_read_only_selection_does_not_waste_a_download() {
    use grant::Grant;
    use std::io::Write;
    let temp = Scratch::new();
    let dir = temp.path();
    let chosen = dir.join("report.txt");
    let alternative = dir.join(moke_domain::files::candidate("report.txt", 1));
    for case in ["busy", "read-only", "removed"] {
        fs::write(&chosen, b"local").unwrap();
        let save = Grant::capture(&chosen, true).unwrap();
        assert!(save.replaces());
        let (grant, mut file) =
            Grant::download(dir, "remote.txt", Some(&save.encode().unwrap())).unwrap();
        file.write_all(b"complete").unwrap();
        drop(file);
        let old = fs::metadata(&chosen).unwrap().permissions();
        let held = match case {
            "busy" => Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(&chosen)
                    .unwrap(),
            ),
            "read-only" => {
                let mut read_only = old.clone();
                read_only.set_readonly(true);
                fs::set_permissions(&chosen, read_only).unwrap();
                None
            }
            _ => {
                fs::remove_file(&chosen).unwrap();
                None
            }
        };
        let path = grant.publish(8).unwrap();
        drop(held);
        if case == "removed" {
            assert_eq!(path, chosen);
        } else {
            assert_eq!(path, alternative);
            assert_eq!(fs::read(&chosen).unwrap(), b"local");
            fs::set_permissions(&chosen, old).unwrap();
        }
        assert_eq!(fs::read(&path).unwrap(), b"complete");
        assert!(!grant.stage_path().exists());
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn upload_shares_with_editors_and_only_checks_the_content_version() {
    use grant::Grant;
    use std::io::Write;
    let temp = Scratch::new();
    let path = temp.path().join("open.txt");
    fs::write(&path, b"initial").unwrap();
    let writer = File::options().append(true).open(&path).unwrap();
    let grant = Grant::capture(&path, false).unwrap();
    let upload = grant.open(true, false).unwrap();
    drop(writer);
    let mut writer = File::options().append(true).open(&path).unwrap();
    let before = grant.inspect().unwrap();
    let file = open(&path, FILE_WRITE_ATTRIBUTES, SHARE, 0).unwrap();
    handles::set_basic(&file, FILE_ATTRIBUTE_HIDDEN, 0).unwrap();
    assert_eq!(grant.inspect().unwrap(), before);
    grant.open(true, false).unwrap();
    writer.write_all(b"edit").unwrap();
    drop(writer);
    assert_eq!(grant.inspect(), Err(Error::Changed));
    assert_eq!(upload.metadata().unwrap().len(), 11);
    drop(upload);
    drop(file);
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"initial").unwrap();
    assert_eq!(grant.open(true, false).unwrap_err(), Error::Changed);
}

#[test]
fn a_missing_parent_does_not_confirm_stage_cleanup() {
    use grant::Grant;
    let temp = Scratch::new();
    let dir = temp.path().join("out");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("old");
    fs::write(&path, b"old").unwrap();
    let choice = Grant::capture(&path, true).unwrap().encode().unwrap();
    let (grant, file) = Grant::download(&dir, "old", Some(&choice)).unwrap();
    drop(file);
    fs::rename(&dir, temp.path().join("away")).unwrap();
    assert_eq!(grant.remove_stage(), Err(Error::Changed));
}

#[test]
fn a_download_interrupted_during_write_back_keeps_a_complete_private_file() {
    use grant::Grant;
    use std::io::Write;
    let temp = Scratch::new();
    let dir = temp.path();
    let original = dir.join("private.txt");
    fs::write(&original, b"before").unwrap();
    let choice = Grant::capture(&original, true).unwrap().encode().unwrap();
    let reserve = |size| {
        HOOK.set(Some((
            "private_download",
            Box::new(|| Err(Error::Unsupported)),
        )));
        Grant::download_with_size(dir, "new", Some(&choice), Some(size))
    };
    assert!(matches!(reserve(u64::MAX), Err(Error::Full)));
    let bytes = vec![5; 700_007];
    let (stage, mut file) = reserve(bytes.len() as u64).unwrap();
    let stage = Grant::decode(&stage.encode().unwrap()).unwrap();
    assert_ne!(stage.stage_path().parent().unwrap(), dir);
    file.write_all(&bytes).unwrap();
    drop(file);
    let mut recovery = None;
    let result = stage.publish_with(bytes.len() as u64, |_| Err(Error::Cancelled), &mut recovery);
    assert_eq!(result, Err(Error::Cancelled));
    assert!(recovery.is_none());
    assert_eq!(fs::read(&original).unwrap(), b"before");

    let started = std::cell::Cell::new(false);
    let result = stage.publish_with(
        bytes.len() as u64,
        |first| {
            if started.get() {
                return Err(Error::Timeout);
            }
            started.set(first);
            Ok(())
        },
        &mut recovery,
    );
    assert_eq!(result, Err(Error::Timeout));
    let saved = recovery.unwrap();
    assert_eq!(fs::read(&saved).unwrap(), bytes);
    assert!(stage.inspect().is_err());
    let partial = fs::read(&original).unwrap();
    assert!(!partial.is_empty() && partial.len() < bytes.len() && bytes.starts_with(&partial));
    stage.remove_stage().unwrap();
    assert_eq!(fs::read(&saved).unwrap(), bytes);
    fs::remove_file(saved).unwrap();

    // The earlier overwrite decision no longer applies to this version.
    let (stage, mut file) = reserve(3).unwrap();
    file.write_all(b"new").unwrap();
    drop(file);
    let beside = stage.publish(3).unwrap();
    assert_ne!(beside, original);
    assert_eq!(fs::read(&beside).unwrap(), b"new");
    assert_eq!(fs::read(&original).unwrap(), partial);
    assert!(!stage.stage_path().exists());
}

#[test]
fn the_download_reports_a_backup_it_cannot_remove() {
    use grant::Grant;
    use std::io::Write;
    let temp = Scratch::new();
    let path = temp.path().join("document.txt");
    fs::write(&path, b"old").unwrap();
    let choice = Grant::capture(&path, true).unwrap().encode().unwrap();
    let (grant, mut file) = Grant::download(temp.path(), "file", Some(&choice)).unwrap();
    file.write_all(b"new").unwrap();
    drop(file);
    HOOK.set(Some(("backup_cleanup", Box::new(|| Err(Error::InUse)))));
    let mut retained = None;
    assert_eq!(
        grant.publish_with(3, |_| Ok(()), &mut retained).unwrap(),
        path
    );
    assert_eq!(fs::read(retained.unwrap()).unwrap(), b"old");
    assert_eq!(fs::read(path).unwrap(), b"new");
}
