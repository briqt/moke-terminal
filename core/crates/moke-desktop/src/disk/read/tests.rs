// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

thread_local! {
    pub(super) static AFTER_READ: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

pub(in crate::disk) async fn check_ranges(root: &Path) {
    use std::time::Duration;
    use tokio::time::timeout;
    let bound = Duration::from_secs(12);
    let disk = Disk::default();
    use moke_app::files::{Binding, Content, Identity as Selected, Key, PreviewAction, Viewer};
    use moke_domain::files::local_system;
    let mut browser = panel::Browser::default();
    let system = local_system();
    let now = Duration::ZERO;
    browser.session(1, Binding::Local(system), now);
    browser.show(Some(1), now);
    let scope = browser.visible().unwrap();
    let mut monitor = disk.start(panel::listing(root.to_owned(), None));
    loop {
        let event = timeout(bound, monitor.next()).await.unwrap().unwrap();
        let done = matches!(event, Update::Listed { watching: true });
        browser.update(scope, panel::listed(event).unwrap(), now);
        if done {
            break;
        }
    }
    assert!(browser.can_change(scope));
    let name = Key::from(OsStr::new("sample"));
    let mut viewer = Viewer::open(&mut browser, scope, &name, now).unwrap();
    let Selected::Local(item) = viewer.file.item.identity.clone() else {
        panic!()
    };
    assert!(item.identifiable());
    let op = |offset, limit| Operation::Read {
        item: item.clone(),
        offset,
        limit,
    };
    let Some(PreviewAction::Read {
        id, offset, limit, ..
    }) = viewer.show()
    else {
        panic!()
    };
    let bytes = timeout(bound, disk.start(op(offset, limit)).read())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(viewer.receive(&browser, id, Ok(bytes)),
        Some(PreviewAction::Display(Content::Text { bytes, .. })) if &*bytes == b"abcdef"));
    let check = |mut request: Request, expected: Result<&'static [u8]>| async move {
        if let Ok(data) = expected {
            let first = timeout(bound, request.next()).await.unwrap();
            assert!(
                matches!(first, Some(Update::Sample(Sample::Bytes {ref bytes,..})) if &**bytes == data)
            );
        }
        let last = timeout(bound, request.next()).await.unwrap();
        assert!(
            matches!(last, Some(Update::Finished { result, removed: 0 }) if result == expected.map(|_| ())),
            "{last:?}"
        );
        assert!(request.next().await.is_none());
    };
    check(disk.start(op(2, 3)), Ok(b"cde")).await;
    check(disk.start(op(4, 100)), Ok(b"ef")).await;
    check(disk.start(op(6, 1)), Ok(b"")).await;
    check(disk.start(op(0, 0)), Ok(b"")).await;
    check(disk.start(op(u64::MAX, 1)), Err(Error::Invalid)).await;
    check(disk.start(op(0, usize::MAX)), Err(Error::Invalid)).await;
    for (spelling, same) in [
        ("sample", true),
        ("SAMPLE", root.join("SAMPLE").exists()),
        ("absent", false),
    ] {
        let operation = Operation::CheckAlias {
            item: item.clone(),
            requested: spelling.into(),
        };
        let mut request = disk.start(operation.clone());
        let last = timeout(bound, request.next()).await.unwrap().unwrap();
        assert!(
            matches!(request.change(&operation,last),Some(moke_app::files::Answer::Alias(value)) if value==same)
        );
    }
    let mut offline = item.clone();
    offline.offline = true;
    check(
        disk.start(Operation::Read {
            item: offline,
            offset: 0,
            limit: 6,
        }),
        Err(Error::Offline),
    )
    .await;
    let path = root.join("sample");
    let during = path.clone();
    let changed = disk.dispatch(op(1, 2), bound, move |op, work| {
        AFTER_READ.set(Some(Box::new(move || {
            std::fs::write(during, vec![b'x'; 2_000_000]).unwrap()
        })));
        platform::run(op, work)
    });
    let data = timeout(bound, changed.read()).await.unwrap().unwrap();
    assert!(matches!(data, Sample::Bytes {bytes,offset:1,size:6,changed:true} if &*bytes == b"bc"));
    let preview = || Operation::Preview {
        item: item.clone(),
        confirmed: false,
    };
    for _ in 0..2 {
        let _ = viewer.reload(&mut browser).unwrap();
        let Some(PreviewAction::Read { id, .. }) = viewer.show() else {
            panic!()
        };
        let result = timeout(bound, disk.start(preview()).read())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(viewer.receive(&browser,id,Ok(result)),
            Some(PreviewAction::Display(Content::Text {bytes,offset,..})) if bytes.len()==524_288 && offset==2_000_000-524_288));
        assert!(viewer.changed);
        assert_eq!(viewer.size, Some(2_000_000));
    }
    // The read exception never authorizes replacing a changed file.
    let mutation = Operation::CheckAlias {
        item: item.clone(),
        requested: item.name.clone(),
    };
    check(disk.start(mutation), Err(Error::Changed)).await;
    let after = path.clone();
    let changed = disk.dispatch(preview(), bound, move |op, work| {
        AFTER_READ.set(Some(Box::new(move || {
            std::fs::rename(&after, after.with_extension("old")).unwrap();
            std::fs::write(&after, b"replacement").unwrap();
        })));
        platform::run(op, work)
    });
    check(changed, Err(Error::Changed)).await;
    let replaced = disk.dispatch(preview(), bound, |op, work| {
        AFTER_READ.set(Some(Box::new(|| panic!("read an unselected file"))));
        platform::run(op, work)
    });
    check(replaced, Err(Error::Changed)).await;
    // A directory watch can require a name change, not just a data write.
    std::fs::write(root.join("new entry"), b"").unwrap();
    assert!(matches!(
        timeout(bound, monitor.next()).await.unwrap(),
        Some(Update::Changed)
    ));
}

pub(in crate::disk) async fn check_links(root: &Path) {
    use moke_app::files::Sample;
    #[cfg(unix)]
    use std::os::unix::fs::{symlink as file_link, symlink as dir_link};
    #[cfg(windows)]
    use std::os::windows::fs::{symlink_dir as dir_link, symlink_file as file_link};
    use std::{fs, time::Duration};
    use tokio::time::timeout;

    let target = root.join("target");
    fs::write(&target, b"data").unwrap();
    let created = file_link("target", root.join("link"));
    #[cfg(windows)]
    if created
        .as_ref()
        .is_err_and(|e| e.raw_os_error() == Some(1314))
    {
        // Creating a symlink can require a privilege this account lacks.
        return;
    }
    created.unwrap();
    fs::create_dir(root.join("actual")).unwrap();
    let alias = root.join("alias");
    dir_link("actual", &alias).unwrap();
    let bound = Duration::from_secs(12);
    let disk = Disk::default();
    let mut request = disk.start(Operation::List(root.to_owned()));
    let mut link = None;
    let mut folder = None;
    loop {
        match timeout(bound, request.next()).await.unwrap().unwrap() {
            Update::Details(rows) => {
                for row in rows {
                    let detail = row.attributes.unwrap();
                    if row.name == "link" {
                        assert!(!detail.link_directory);
                        link = Some(detail.item);
                    } else if row.name == "alias" {
                        assert!(detail.link_directory);
                        folder = Some(detail.item);
                    }
                }
            }
            Update::Listed { .. } => break,
            Update::Opened(_) | Update::Names(_) => (),
            other => panic!("{other:?}"),
        }
    }
    drop(request);
    let mut into = disk.start(Operation::List(alias.clone()));
    assert!(
        matches!(timeout(bound,into.next()).await.unwrap(),Some(Update::Opened(d)) if d.path()==alias)
    );
    drop(into);
    let item = link.unwrap();
    assert_eq!(item.kind(), EntryKind::Symlink);
    assert_eq!(folder.unwrap().kind(), EntryKind::Symlink);
    let preview = Operation::Preview {
        item,
        confirmed: false,
    };
    let sample = timeout(bound, disk.start(preview.clone()).read())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(sample,Sample::Bytes{bytes,..} if &*bytes==b"data"));
    let request = disk.dispatch(preview, bound, move |op, work| {
        AFTER_READ.set(Some(Box::new(move || {
            fs::rename(&target, target.with_extension("old")).unwrap();
            fs::write(target, b"not selected").unwrap();
        })));
        platform::run(op, work)
    });
    assert!(matches!(
        timeout(bound, request.read()).await.unwrap(),
        Err(Error::Changed)
    ));
}
