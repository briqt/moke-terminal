// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_app::files::{Answer, SameFile};
use std::{fs, io::Write, time::Duration};
use tokio::time::timeout;

async fn next(request: &mut Request) -> Update {
    timeout(Duration::from_secs(15), request.next())
        .await
        .unwrap()
        .unwrap()
}

async fn log_item(root: &Path) -> Item {
    let mut request = Disk::default().start(Operation::List(root.to_owned()));
    loop {
        match next(&mut request).await {
            Update::Opened(_) | Update::Names(_) => (),
            Update::Details(block) => {
                if let Some(detail) = block.into_iter().find(|d| d.name == "app.log") {
                    return detail.attributes.unwrap().item;
                }
            }
            other => panic!("{other:?}"),
        }
    }
}

async fn execute(operation: Operation) -> Answer {
    let mut request = Disk::default().start(operation.clone());
    loop {
        let update = next(&mut request).await;
        if matches!(update, Update::Finished { .. }) {
            return request.change(&operation, update).unwrap();
        }
    }
}

// The caller owns a guarded, private temporary directory on the test volume.
pub(super) async fn log_changes(root: &Path) {
    let path = root.join("app.log");
    let moved = root.join("old.log");
    let source = root.join("incoming");
    fs::write(&path, b"a").unwrap();
    fs::write(&source, b"replacement").unwrap();
    let item = log_item(root).await;
    let mut writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writer.write_all(b"b").unwrap();
    assert!(matches!(
        execute(Operation::Check(item.clone())).await,
        Answer::Checked
    ));
    // The native trash action is represented by a move inside the fixture.
    let disk = Disk::default();
    assert_eq!(disk.verify_trash(item.clone()).await, Ok(Presence::Here));
    let recycled = root.join("recycled");
    fs::rename(&path, &recycled).unwrap();
    assert_eq!(disk.verify_trash(item.clone()).await, Ok(Presence::Gone));
    writer.write_all(b"c").unwrap();
    assert_eq!(fs::read(&recycled).unwrap(), b"abc");
    fs::rename(&recycled, &path).unwrap();
    let rename = || Operation::Rename {
        item: item.clone(),
        name: "old.log".into(),
    };
    writer.write_all(b"d").unwrap();
    assert!(matches!(execute(rename()).await, Answer::Done { .. }));
    writer.write_all(b"e").unwrap();
    assert_eq!(fs::read(&moved).unwrap(), b"abcde");
    fs::rename(&moved, &path).unwrap();
    drop(writer);
    let fresh = log_item(root).await;
    assert!(fresh.same_file(&item));
    assert_ne!(fresh.version, item.version);
    assert!(matches!(
        execute(Operation::Copy {
            source,
            directory: item.directory.clone(),
            name: item.name.clone(),
            replace: Some(item.clone())
        })
        .await,
        Answer::Refused("files.stale")
    ));
    assert_eq!(fs::read(&path).unwrap(), b"abcde");
    let original = root.join("original");
    fs::rename(&path, &original).unwrap();
    fs::write(&path, b"abcde").unwrap();
    assert!(!log_item(root).await.same_file(&item));
    assert_eq!(
        disk.verify_trash(item.clone()).await,
        Ok(Presence::Replaced)
    );
    let mut lost = item.clone();
    lost.directory.path = root.join("missing");
    assert!(disk.verify_trash(lost).await.is_err());
    for op in [
        Operation::Check(item.clone()),
        rename(),
        Operation::Remove(item.clone()),
    ] {
        assert!(matches!(execute(op).await, Answer::Refused("files.stale")));
        assert_eq!(fs::read(&path).unwrap(), b"abcde");
    }
    let victim = log_item(root).await;
    let mut writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    writer.write_all(b"fg").unwrap();
    assert!(matches!(
        execute(Operation::Remove(victim)).await,
        Answer::Done { removed: 1 }
    ));
    drop(writer);
    assert!(!path.exists());
    assert_eq!(fs::read(original).unwrap(), b"abcde");
}

/// These rows never reach the filesystem. The synthetic disk supplies the
/// same opaque evidence as a real attributes block.
pub(crate) fn fake_list(name: &OsStr, number: u128) -> Vec<Update> {
    let id = Identity {
        volume: 9,
        file: 1,
        generation: 10,
        #[cfg(target_os = "linux")]
        has_mount_id: false,
    };
    let dir = Directory {
        path: std::env::temp_dir(),
        id,
    };
    let item = Item {
        directory: dir.clone(),
        name: name.to_owned(),
        id: Identity { file: number, ..id },
        kind: EntryKind::Regular,
        version: Default::default(),
        offline: false,
        #[cfg(unix)]
        target: None,
    };
    vec![
        Update::Opened(dir),
        Update::Names(vec![Name {
            name: name.to_owned(),
            kind: item.kind,
        }]),
        Update::Details(vec![Detail {
            name: name.to_owned(),
            attributes: Ok(Attributes {
                item,
                size: Some(7),
                modified: Some(1),
                mode: None,
                hidden: false,
                offline: false,
                package: false,
                link_directory: false,
            }),
        }]),
        Update::Listed { watching: true },
    ]
}
