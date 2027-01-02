// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    EntryKind,
    files::{Sort, System},
};
use std::{ffi::OsStr, time::Instant};

impl SameFile for u64 {
    fn same_file(&self, other: &Self) -> bool {
        self == other
    }
}
fn sample(bytes: &[u8], offset: u64) -> Sample {
    Sample::Bytes {
        bytes: bytes.into(),
        offset,
        size: offset + bytes.len() as u64,
        changed: false,
    }
}

fn key(s: &str) -> Key {
    Key::from(OsStr::new(s))
}
fn detail(size: u64) -> Detail {
    Detail {
        size: Some(size),
        modified: None,
        mode: None,
        hidden: false,
        package: false,
        link_directory: false,
        offline: false,
    }
}

#[test]
fn name_batches_merge_without_changing_the_selected_object() {
    let mut list = Listing::new(System::Linux, View::default());
    let rows = |s: &Listing<u64>| s.rows().map(|r| r.display.to_string()).collect::<Vec<_>>();
    let file = EntryKind::Regular;
    list.names([
        (key("file10"), file),
        (key("file3"), file),
        (key(".."), EntryKind::Directory),
    ]);
    list.select([key("file3")], true);
    list.set_anchor(Some(Anchor {
        name: key("file3"),
        offset: 7,
    }));
    list.names([
        (key("dir"), EntryKind::Directory),
        (key("file2"), file),
        (key(".cache"), file),
    ]);
    assert_eq!(rows(&list), ["dir", "file2", "file3", "file10"]);
    assert_eq!(list.selection().len(), 1);
    let blocks = list.details([
        (key("file3"), Ok((3, detail(20)))),
        (key("file2"), Ok((2, detail(50)))),
    ]);
    assert!(matches!(&blocks[..], [Block::Update(_)]));
    list.finish();
    assert!(list.select([key("file3")], true).is_empty());
    let mut newer = Listing::new(System::Linux, View::default());
    newer.names([(key("file3"), file)]);
    newer.details([(key("file3"), Ok((3, detail(50))))]);
    newer.finish();
    newer.restore(&list);
    assert_eq!(newer.anchor().unwrap().offset, 7);
    assert_eq!(newer.selection(), list.selection());
    let mut replaced = Listing::new(System::Linux, View::default());
    replaced.names([(key("file3"), EntryKind::Directory)]);
    replaced.details([(key("file3"), Ok((99, detail(50))))]);
    replaced.finish();
    replaced.restore(&list);
    assert!(replaced.selection().is_empty() && replaced.anchor().is_none());
    let v = View {
        filter: "le3".into(),
        ..View::default()
    };
    assert!(matches!(list.configure(v).as_slice(),[Block::Remove(names)] if names.len()==3));
    assert_eq!(rows(&list), ["file3"]);
}

#[test]
fn size_orders_once_and_a_failed_attribute_read_never_authorizes_a_write() {
    let mut list = Listing::new(
        System::Windows,
        View {
            sort: Sort::Size,
            ..View::default()
        },
    );
    list.names(["a", "b", "c"].map(|s| (key(s), EntryKind::Regular)));
    let mut hidden = detail(3);
    hidden.hidden = true;
    list.details([
        (key("a"), Err("files.localDenied")),
        (key("b"), Ok((2, detail(9)))),
        (key("c"), Ok((3, hidden))),
    ]);
    assert_eq!(&*list.rows().next().unwrap().display, "a");
    assert!(list.get(&key("a")).unwrap().item.is_none());
    assert!(
        matches!(list.finish().as_slice(),[Block::Order{start:0,names}] if names==&[key("b"),key("a")])
    );
    list.configure(View {
        filter: "z".into(),
        ..View::default()
    });
    assert_eq!(list.status(), Some("files.noMatches"));
}

#[test]
#[ignore = "measure a large directory in an optimized build"]
fn directory_timings() {
    let mut list = Listing::<usize>::new(System::Linux, View::default());
    let names: Vec<_> = (0..50000)
        .map(|n| key(&format!("file-{}.txt", n * 16381 % 50000)))
        .collect();
    let t = Instant::now();
    for chunk in names.chunks(2000) {
        list.names(chunk.iter().map(|n| (n.clone(), EntryKind::Regular)));
    }
    let merge = t.elapsed();
    let t = Instant::now();
    list.details(
        names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), Ok((i, detail(i as u64))))),
    );
    list.finish();
    let attr = t.elapsed();
    let t = Instant::now();
    let events = list.show();
    let blocks = t.elapsed();
    assert_eq!(events.len(), 25);
    assert_eq!(list.rows().len(), 50000);
    let t = Instant::now();
    let view = View {
        sort: Sort::Size,
        ..View::default()
    };
    list.configure(view.clone());
    let sort = t.elapsed();
    let t = Instant::now();
    list.configure(View {
        filter: "file-21".into(),
        ..view
    });
    let filter = t.elapsed();
    assert_eq!(list.rows().len(), 1111);
    println!(
        "50k: merge {merge:?}, attributes {attr:?}, sort {sort:?}, filter {filter:?}, blocks {blocks:?}"
    );
}

use std::time::Duration;
type Fake = Browser<u64, u64>;
fn dir(id: u64, writable: bool) -> Directory<u64> {
    Directory::Local {
        path: format!("/folder{id}").into(),
        directory: id,
        writable,
    }
}
fn opened(browser: &mut Fake, writable: bool) -> Scope {
    let scope = browser.visible().unwrap();
    browser.update(scope, Update::Opened(dir(1, writable)), Duration::ZERO);
    browser.update(
        scope,
        Update::Names(vec![(key("one"), EntryKind::Regular)]),
        Duration::ZERO,
    );
    browser.update(
        scope,
        Update::Details(vec![(key("one"), Ok((1, detail(120))))]),
        Duration::ZERO,
    );
    browser.update(scope, Update::Listed { watching: true }, Duration::ZERO);
    scope
}
fn local() -> Fake {
    let mut b = Fake::default();
    b.session(1, Binding::Local(System::Linux), Duration::ZERO);
    b.show(Some(1), Duration::ZERO);
    b
}
fn reads(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::Read { .. }))
        .count()
}
#[test]
fn watch_failure_relists_once_and_identity_less_locations_are_browse_only() {
    let mut b = local();
    let scope = opened(&mut b, false);
    assert!(!b.can_change(scope));
    let shown = b.show(Some(1), Duration::ZERO);
    assert!(
        shown
            .iter()
            .any(|e| matches!(e, Event::Status(_, Some("files.unsupportedLocation"))))
    );
    assert!(shown.iter().any(|e| matches!(
        e,
        Event::Location {
            writable: false,
            ..
        }
    )));
    let failure = || Update::Finished(Err("files.localRead"));
    assert!(b.update(scope, failure(), Duration::ZERO).is_empty());
    assert!(b.wake(Duration::from_millis(999)).is_empty());
    let events = b.wake(Duration::from_secs(1));
    assert_eq!(reads(&events), 1);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Status(_, Some("files.localRead"))))
    );
    assert!(b.update(scope, failure(), Duration::ZERO).is_empty());
    let new = b.visible().unwrap();
    assert_ne!(scope, new);
    assert_eq!(b.listing(new).unwrap().rows().len(), 1);
    let failed = b.update(new, failure(), Duration::ZERO);
    assert!(matches!(
        &failed[..],
        [
            Event::Location {
                writable: false,
                ..
            },
            Event::Status(_, Some("files.localRead"))
        ]
    ));
}

#[test]
fn following_waits_for_the_last_pause_and_ignores_remote_hints_on_a_local_shell() {
    let mut b = local();
    let scope = opened(&mut b, true);
    let now = Duration::ZERO;
    let source = Binding::Local(System::Linux);
    b.interaction(1, Interaction::Drag, true, now);
    b.configure(
        scope,
        View {
            filter: "x".into(),
            ..View::default()
        },
        now,
    );
    for n in [2, 3] {
        assert!(
            b.terminal(1, &source, Some(dir(n, true).path()), now)
                .is_empty()
        );
    }
    assert!(b.interaction(1, Interaction::Drag, false, now).is_empty());
    assert!(
        b.terminal(1, &source, Some(Path::Remote("/etc".into())), now)
            .is_empty()
    );
    let events = b.configure(scope, View::default(), now);
    assert!(matches!(events.last(),Some(Event::Read{path,..}) if path==&dir(3,true).path()));
    let next = b.visible().unwrap();
    b.update(next, Update::Opened(dir(3, true)), now);
    b.navigate(dir(4, true).path(), now);
    b.update(b.visible().unwrap(), Update::Opened(dir(4, true)), now);
    assert!(
        b.terminal(1, &source, Some(dir(5, true).path()), now)
            .is_empty()
    );
    assert_eq!(reads(&b.follow(now)), 1);
}

#[test]
fn a_refresh_keeps_the_old_list_until_the_replacement_is_complete() {
    let mut b = local();
    let scope = opened(&mut b, true);
    b.select(scope, [key("one")], true);
    b.anchor(
        scope,
        Some(Anchor {
            name: key("one"),
            offset: 4,
        }),
    );
    b.refresh_now(1, Duration::ZERO);
    let current = b.visible().unwrap();
    assert!(!b.can_change(scope));
    assert!(b.can_change(current));
    assert_eq!(b.displayed(1), Some(scope));
    assert_eq!(b.command_scope(scope), Ok(current));
    assert!(b.update(scope, Update::Changed, Duration::ZERO).is_empty());
    b.update(current, Update::Opened(dir(1, true)), Duration::ZERO);
    assert!(
        b.update(
            current,
            Update::Names(vec![
                (key("one"), EntryKind::Regular),
                (key("two"), EntryKind::Directory)
            ]),
            Duration::ZERO
        )
        .is_empty()
    );
    assert_eq!(b.listing(current).unwrap().rows().len(), 1);
    b.update(
        current,
        Update::Details(vec![(key("one"), Ok((1, detail(333))))]),
        Duration::ZERO,
    );
    b.update(current, Update::Listed { watching: false }, Duration::ZERO);
    let list = b.listing(current).unwrap();
    assert_eq!(list.rows().len(), 2);
    assert_eq!(list.anchor().unwrap().offset, 4);
    assert!(list.selection().contains(&key("one")));
}

#[test]
fn hidden_panels_and_obsolete_reads_cannot_issue_work() {
    let mut b = local();
    let now = Duration::ZERO;
    let scope = opened(&mut b, true);
    b.session(2, Binding::Local(System::MacOS), now);
    let switch = b.show(Some(2), now);
    assert_eq!(reads(&switch), 0);
    assert!(matches!(switch.first(),Some(Event::Cancel(s)) if s==&scope));
    assert!(b.wake(Duration::from_millis(149)).is_empty());
    assert_eq!(reads(&b.wake(Duration::from_millis(150))), 1);
    assert!(b.wake(Duration::from_millis(549)).is_empty());
    assert!(matches!(
        b.wake(Duration::from_millis(550)).as_slice(),
        [Event::Status(_, Some("files.loading"))]
    ));
    let old = b.visible().unwrap();
    b.show(None, now);
    for update in [
        Update::Opened(dir(1, true)),
        Update::Changed,
        Update::Finished(Err("files.localRead")),
    ] {
        assert!(b.update(old, update, now).is_empty());
    }
    assert!(b.refresh(1, now).is_empty());
    assert!(b.wake(Duration::from_secs(10)).is_empty());
    assert!(b.deadline().is_none());
}

type TestStep = Step<u64, u64>;
fn perform<I>(items: &[Step<u64, I>]) -> &Request<u64, I> {
    let Step::Perform(request) = items.last().unwrap() else {
        panic!("expected a host request")
    };
    request
}
fn ask<I>(items: &[Step<u64, I>]) -> u64 {
    let Step::Ask { id, .. } = items.last().unwrap() else {
        panic!("expected a question")
    };
    *id
}

#[test]
fn trash_requires_a_check_and_a_stale_permanent_delete_never_runs() {
    let mut b = local();
    let scope = opened(&mut b, true);
    let now = Duration::ZERO;
    let (mut op, events) =
        Batch::begin(&mut b, scope, Change::Delete(vec![key("one")]), now).unwrap();
    let first = perform(&events);
    assert!(matches!(first.action, Action::Check(_)));
    let events = op.reply(&mut b, first.id, Answer::Checked, now);
    let trash = perform(&events);
    assert!(matches!(trash.action, Action::Trash(_)));
    let id = ask(&op.reply(&mut b, trash.id, Answer::NoTrash, now));
    assert!(
        op.reply(&mut b, trash.id, Answer::Decision(Decision::Delete), now)
            .is_empty()
    );
    b.navigate(dir(2, true).path(), now);
    let steps = op.reply(&mut b, id, Answer::Decision(Decision::Delete), now);
    assert!(matches!(
        &steps[..],
        [Step::End(Outcome {
            completed: 0,
            error: Some("files.stale"),
            ..
        })]
    ));
    assert!(
        op.reply(&mut b, id, Answer::Decision(Decision::Delete), now)
            .is_empty()
    );
}

#[test]
fn a_lost_receipt_relists_without_repeating_the_write() {
    let mut b = local();
    let scope = opened(&mut b, true);
    let now = Duration::from_secs(2);
    let (mut op, events) = Batch::begin(
        &mut b,
        scope,
        Change::Rename {
            from: key("one"),
            name: "two".into(),
        },
        now,
    )
    .unwrap();
    let id = perform(&events).id;
    let events = op.reply(
        &mut b,
        id,
        Answer::Uncertain {
            removed: 0,
            cause: "files.unknownPending",
        },
        now,
    );
    assert!(matches!(
        events.get(1),
        Some(Step::End(Outcome {
            uncertain: true,
            ..
        }))
    ));
    assert!(matches!(
        events.last(),
        Some(Step::Display(Event::Read { .. }))
    ));
    let scope = b.visible().unwrap();
    let events = b.update(scope, Update::Finished(Err("files.locationTimeout")), now);
    assert!(matches!(
        &events[..],
        [
            Event::Location {
                writable: false,
                ..
            },
            Event::Status(_, Some("files.unknownPending"))
        ]
    ));
    assert!(!b.can_change(scope));
    assert!(
        op.reply(&mut b, id, Answer::Done { removed: 0 }, now)
            .is_empty()
    );
}

#[test]
fn stopping_a_recursive_removal_keeps_the_count_without_repeating_the_delete() {
    for (answer, removed, notice) in [
        (
            Answer::Partial {
                removed: 3,
                cause: "files.cancelled",
            },
            3,
            Some("files.partlyDeleted"),
        ),
        (
            Answer::Uncertain {
                removed: 0,
                cause: "files.locationTimeout",
            },
            2,
            None,
        ),
    ] {
        let mut b = local();
        let now = Duration::from_secs(2);
        let scope = b.visible().unwrap();
        b.update(scope, Update::Opened(dir(1, true)), now);
        b.update(
            scope,
            Update::Names(vec![(key("tree"), EntryKind::Directory)]),
            now,
        );
        b.update(
            scope,
            Update::Details(vec![(key("tree"), Ok((7, detail(0))))]),
            now,
        );
        b.update(scope, Update::Listed { watching: true }, now);
        let (mut op, events) =
            Batch::begin(&mut b, scope, Change::Delete(vec![key("tree")]), now).unwrap();
        let first = perform(&events).id;
        let trash = perform(&op.reply(&mut b, first, Answer::Checked, now)).id;
        let ask = ask(&op.reply(&mut b, trash, Answer::NoTrash, now));
        let steps = op.reply(&mut b, ask, Answer::Decision(Decision::Delete), now);
        let removing = perform(&steps).id;
        assert!(op.reply(&mut b, trash, Answer::Removed(20), now).is_empty());
        assert!(matches!(
            &op.reply(&mut b, removing, Answer::Removed(2), now)[..],
            [Step::Progress {
                removed: 2,
                copied: None,
                ..
            }]
        ));
        assert!(
            op.reply(&mut b, removing, Answer::Removed(1), now)
                .is_empty()
        );
        assert!(matches!(&op.stop(&mut b, now)[..], [Step::Cancel(id)] if *id == removing));
        assert!(matches!(
            op.progress(),
            Some(Step::Progress {
                removed: 2,
                stopping: true,
                ..
            })
        ));
        let events = op.reply(&mut b, removing, answer, now);
        let Step::End(result) = &events[1] else {
            panic!()
        };
        assert_eq!(result.removed, removed);
        assert_eq!(result.notice(), notice);
        assert!(op.progress().is_none());
        assert!(
            events
                .iter()
                .all(|s| !matches!(s, Step::Display(Event::Read { .. })))
        );
        assert_eq!(reads(&b.wake(now + Duration::from_secs(1))), 1);
        assert!(
            op.reply(&mut b, removing, Answer::Done { removed: 4 }, now)
                .is_empty()
        );
    }
}

#[test]
fn a_recovery_path_is_reported_even_when_replacement_succeeds() {
    let now = Duration::from_secs(2);
    for result in [Ok(()), Err("files.localWrite")] {
        let mut b = local();
        let scope = opened(&mut b, true);
        let (mut op, request) =
            Batch::begin(&mut b, scope, Change::Copy(vec!["/src/one".into()]), now).unwrap();
        let write = op.reply(
            &mut b,
            ask(&request),
            Answer::Decision(Decision::Overwrite),
            now,
        );
        let id = perform(&write).id;
        let receipt = || Answer::Retained {
            path: "/folder1/copy".into(),
            result,
        };
        let events = op.reply(&mut b, id, receipt(), now);
        let Step::Item {
            retained: Some(path),
            result: actual,
            ..
        } = &events[0]
        else {
            panic!()
        };
        assert_eq!(path.path, std::path::Path::new("/folder1/copy"));
        assert_eq!(path.confirmed, result.is_ok());
        assert_eq!(
            path.notice(),
            if result.is_ok() {
                "files.copyLeft"
            } else {
                "files.backupKept"
            }
        );
        assert_eq!(recovery(path.notice()), Some(Recovery::ShowCopy));
        assert_eq!(*actual, result);
        let Step::End(outcome) = &events[1] else {
            panic!()
        };
        assert_eq!(outcome.completed, usize::from(result.is_ok()));
        assert_eq!(outcome.uncertain, result.is_err());
        assert!(matches!(
            events.last(),
            Some(Step::Display(Event::Read { .. }))
        ));
        assert!(op.reply(&mut b, id, receipt(), now).is_empty());
    }
}

#[test]
fn the_first_copy_can_trigger_the_watch_before_its_receipt() {
    let now = Duration::from_secs(2);
    let mut b = local();
    let scope = opened(&mut b, true);
    let changes = Change::Copy(vec!["/src/a".into(), "/src/b".into()]);
    let (mut op, first) = Batch::begin(&mut b, scope, changes, now).unwrap();
    // Creating the staging file is itself a directory change.
    assert!(b.update(scope, Update::Changed, now).is_empty());
    let done = || Answer::Done { removed: 0 };
    let next = op.reply(&mut b, perform(&first).id, done(), now);
    let second = perform(&next);
    assert!(
        matches!(&second.action, Action::Copy { name, replace: None, .. } if *name == key("b"))
    );
    let end = op.reply(&mut b, second.id, done(), now);
    assert!(matches!(
        &end[..],
        [
            Step::Item { .. },
            Step::End(Outcome {
                completed: 2,
                error: None,
                ..
            }),
            Step::Display(Event::Location { .. }),
            Step::Display(Event::Read { .. })
        ]
    ));
}

#[test]
fn a_watch_never_grants_a_stale_overwrite_or_permanent_delete() {
    let now = Duration::ZERO;
    let mut b = local();
    let scope = opened(&mut b, true);
    let (mut op, events) =
        Batch::begin(&mut b, scope, Change::Copy(vec!["/src/one".into()]), now).unwrap();
    assert!(b.update(scope, Update::Changed, now).is_empty());
    b.refresh_now(1, now);
    let refreshed = b.visible().unwrap();
    b.update(refreshed, Update::Opened(dir(1, true)), now);
    b.update(
        refreshed,
        Update::Names(vec![(key("one"), EntryKind::Regular)]),
        now,
    );
    b.update(
        refreshed,
        Update::Details(vec![(key("one"), Ok((88, detail(0))))]),
        now,
    );
    b.update(refreshed, Update::Listed { watching: true }, now);
    let rejected = op.reply(
        &mut b,
        ask(&events),
        Answer::Decision(Decision::Overwrite),
        now,
    );
    assert!(matches!(
        &rejected[..],
        [Step::End(Outcome {
            error: Some("files.stale"),
            ..
        })]
    ));

    let scope = opened(&mut b, true);
    let (mut op, events) =
        Batch::begin(&mut b, scope, Change::Delete(vec![key("one")]), now).unwrap();
    let trash = op.reply(&mut b, perform(&events).id, Answer::Checked, now);
    b.refresh_now(1, now);
    b.update(b.visible().unwrap(), Update::Opened(dir(3, true)), now);
    let rejected = op.reply(&mut b, perform(&trash).id, Answer::NoTrash, now);
    assert!(matches!(
        rejected.first(),
        Some(Step::End(Outcome {
            error: Some("files.stale"),
            ..
        }))
    ));
    assert!(
        !rejected
            .iter()
            .any(|e| matches!(e, Step::Ask { .. } | Step::Perform(_)))
    );
}

#[test]
fn a_single_conflict_answer_only_authorizes_the_captured_copy_and_stop_waits() {
    let mut b = local();
    let scope = opened(&mut b, true);
    let now = Duration::ZERO;
    let (mut op, events) = Batch::begin(
        &mut b,
        scope,
        Change::Copy(vec!["/src/one".into(), "/src/two".into()]),
        now,
    )
    .unwrap();
    let id = ask(&events);
    let steps = op.reply(&mut b, id, Answer::Decision(Decision::Overwrite), now);
    let first = perform(&steps);
    assert!(matches!(
        first.action,
        Action::Copy {
            replace: Some(1),
            ..
        }
    ));
    assert!(matches!(
        &op.reply(&mut b, first.id, Answer::Copied(100), now)[..],
        [Step::Progress {
            copied: Some(100),
            removed: 0,
            completed: 0,
            ..
        }]
    ));
    assert!(
        op.reply(&mut b, first.id, Answer::Removed(1), now)
            .is_empty()
    );
    assert!(matches!(&op.stop(&mut b,now)[..],[Step::Cancel(x)] if *x==first.id));
    let done = op.reply(&mut b, first.id, Answer::Done { removed: 0 }, now);
    assert!(matches!(
        &done[1],
        Step::End(Outcome {
            completed: 1,
            stopped: true,
            ..
        })
    ));
    assert!(!done.iter().any(|e| matches!(e, Step::Perform(_))));
}

fn session(n: u64) -> Binding {
    Binding::Remote {
        host: "app".into(),
        link: Link::Ready(moke_kernel::control::OperationId {
            instance: 1,
            serial: n,
        }),
    }
}
type Remote = Browser<u64, Identity<u64>>;
fn remote() -> (Remote, Scope) {
    use moke_kernel::files::page;
    let mut b = Remote::default();
    let now = Duration::ZERO;
    b.session(1, session(10), now);
    b.show(Some(1), now);
    let scope = b.visible().unwrap();
    b.remote_listing(
        scope,
        page::Listing {
            directory: page::Directory {
                path: "/home/u".into(),
                own: "/home/u".into(),
                leads: Some("/home/u".into()),
            },
            server: moke_ssh::HostKeys {
                target: "server key".into(),
                jump: None,
            },
            entries: vec![page::Entry {
                name: "a b".into(),
                path: "/home/u/a b".into(),
                is_dir: false,
                is_link: false,
                size: 8,
                mtime: 10,
                permissions: String::new(),
                mode: Some(0o100600),
            }],
        },
        now,
    );
    (b, scope)
}

#[test]
fn switching_panes_does_not_retarget_a_delete_or_an_insertion() {
    let (mut b, scope) = remote();
    let now = Duration::ZERO;
    let name = key("a b");
    let shell = moke_domain::local_shell::PasteShell::Posix;
    assert_eq!(
        b.path_text(scope, std::slice::from_ref(&name), None, false)
            .unwrap(),
        "/home/u/a b"
    );
    let insert = b
        .path_text(scope, std::slice::from_ref(&name), Some(&shell), true)
        .unwrap();
    assert_eq!(insert.trim_end(), "'/home/u/a b'");
    let (mut batch, steps) =
        Batch::begin(&mut b, scope, Change::Delete(vec![name.clone()]), now).unwrap();
    let Step::Ask { id, .. } = steps[0] else {
        panic!()
    };
    b.session(2, session(11), now);
    b.show(Some(2), now);
    assert!(b.path_text(scope, &[name], Some(&shell), true).is_err());
    let steps = batch.reply(&mut b, id, Answer::Decision(Decision::Delete), now);
    let Step::Perform(request) = &steps[0] else {
        panic!()
    };
    let action = request.remote_change().unwrap();
    assert_eq!(action.session.serial, 10);
    assert_eq!(action.server.target, "server key");
    assert!(
        matches!(action.change,moke_kernel::files::page::Change::Delete{ref name,mode:Some(0o100600),..} if name=="a b")
    );
    assert!(
        batch
            .reply(&mut b, id, Answer::Decision(Decision::Delete), now)
            .is_empty()
    );
}

#[test]
fn a_reconnected_terminal_cannot_answer_a_question_from_the_previous_connection() {
    let (mut b, scope) = remote();
    let now = Duration::ZERO;
    let (mut batch, steps) =
        Batch::begin(&mut b, scope, Change::Delete(vec![key("a b")]), now).unwrap();
    let Step::Ask { id, .. } = steps[0] else {
        panic!()
    };
    b.session(1, session(12), now);
    let answer = batch.reply(&mut b, id, Answer::Decision(Decision::Delete), now);
    assert!(matches!(
        answer.first(),
        Some(Step::End(Outcome {
            error: Some("files.stale"),
            ..
        }))
    ));
}

fn preview(size: u64, name: &str, offline: bool) -> (Fake, Viewer<u64, u64>) {
    let mut b = local();
    let now = Duration::ZERO;
    let scope = b.visible().unwrap();
    b.update(scope, Update::Opened(dir(1, true)), now);
    b.update(
        scope,
        Update::Names(vec![(key(name), EntryKind::Regular)]),
        now,
    );
    b.update(
        scope,
        Update::Details(vec![(
            key(name),
            Ok((
                42,
                Detail {
                    offline,
                    ..detail(size)
                },
            )),
        )]),
        now,
    );
    b.update(scope, Update::Listed { watching: false }, now);
    let viewer = Viewer::open(&mut b, scope, &key(name), now).unwrap();
    (b, viewer)
}

#[test]
fn large_text_reads_only_the_tail_and_markup_is_plain_text() {
    let (b, mut v) = preview(1_000_001, "log.md", false);
    let Some(PreviewAction::Read {
        id,
        offset,
        limit,
        image: false,
        ..
    }) = v.show()
    else {
        panic!()
    };
    assert_eq!((offset, limit), (1_000_001 - 524_288, 524_288));
    let bytes = vec![b'a'; limit];
    assert!(
        matches!(v.receive(&b,id,Ok(sample(&bytes,offset))),Some(PreviewAction::Display(Content::Text{offset, ..})) if offset>0)
    );
    let (b, mut v) = preview(3, "a.html", false);
    let Some(PreviewAction::Read { id, .. }) = v.show() else {
        panic!()
    };
    assert!(matches!(
        v.receive(&b, id, Ok(sample(b"<b>", 0))),
        Some(PreviewAction::Display(Content::Text { .. }))
    ));
    let (b, mut v) = preview(3, "a.txt", false);
    let Some(PreviewAction::Read { id, .. }) = v.show() else {
        panic!()
    };
    assert_eq!(
        v.receive(&b, id, Ok(sample(b"a\0b", 0))),
        Some(PreviewAction::Display(Content::Info))
    );
    assert_eq!(
        preview(8, "cloud.png", true).1.show(),
        Some(PreviewAction::Display(Content::Info))
    );
}

#[test]
fn private_previews_and_external_copies_have_different_lifetimes() {
    let now = Duration::ZERO;
    let (mut b, mut v) = preview(123, "photo.png", false);
    let Some(PreviewAction::Read { id, .. }) = v.show() else {
        panic!()
    };
    v.stored(&b, id, 15);
    assert_eq!(v.close(&mut b, now).0, Some(PreviewAction::Release(15)));
    assert_eq!(v.stored(&b, id, 16), vec![PreviewAction::Release(16)]);
    let (mut remote, scope) = remote();
    let mut v = Viewer::open(&mut remote, scope, &key("a b"), now).unwrap();
    let (mut copies, action) = Copies::start();
    assert!(matches!(action, CopyAction::CleanAbandoned));
    let CopyAction::ExportReadOnly { id, .. } = copies.export(&mut remote, &v.file).unwrap() else {
        panic!()
    };
    assert!(matches!(
        copies.received(&remote, id, Ok(101)),
        Some(CopyAction::Launch { token: 101, .. })
    ));
    copies.launched(id, true);
    v.close(&mut remote, now);
    assert!(copies.close(Some(2)).is_empty());
    assert!(matches!(
        &copies.close(Some(1))[..],
        [CopyAction::Release(101)]
    ));
    assert!(copies.close(None).is_empty());
}

mod transfers {
    use super::*;
    use moke_domain::{
        CheckpointState as State, EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost,
    };
    use moke_kernel::{
        control::OperationId,
        files::{Registry, transfer::TransferCall},
        platform::HostAnswer,
    };
    use moke_ssh::{HostKeys, SftpAttrs};
    fn op(serial: u64) -> OperationId {
        OperationId {
            instance: 1,
            serial,
        }
    }
    fn connection() -> Connection {
        Connection {
            pane: 1,
            link: Link::Ready(op(10)),
            server: HostKeys {
                target: "server key".into(),
                jump: None,
            },
            target: EffectiveTarget {
                host: RouteHost {
                    id: "app".into(),
                    telnet: false,
                    use_mosh: false,
                    auth: RouteAuth::Password,
                    network_id: String::new(),
                    jump_id: String::new(),
                    endpoint: RouteEndpoint {
                        address: "server".into(),
                        port: 22,
                        username: "user".into(),
                    },
                },
                jump: None,
                network: None,
            },
            label: "name".into(),
            binding: op(3),
            epoch: 1,
        }
    }
    fn queue() -> (Registry, Jobs) {
        let r = Registry::default();
        let run = r.start_queue("").unwrap();
        (r, Jobs::new(run))
    }
    fn plan(b: &Remote, scope: Scope, id: &str) -> Uploads {
        let mut p = Uploads::prepare(
            b,
            scope,
            connection(),
            None,
            vec![Upload {
                folder: false,
                id: id.into(),
                name: "one".into(),
                uri: "source".into(),
            }],
        )
        .unwrap();
        assert_eq!(p.inspected([("one".into(), None)].into()).unwrap(), None);
        p
    }
    #[test]
    fn closing_during_a_folder_scan_also_stops_later_files_and_rechecks_the_server() {
        let (reg, mut jobs) = queue();
        let c = connection();
        let mut root = c.folder(
            "batch".into(),
            true,
            "dir".into(),
            "/dir".into(),
            "root".into(),
        );
        root.leads = Some("/".into());
        let run = jobs.begin_folders(&reg, &c, vec![root]).unwrap().remove(0);
        let status = reg.transfer_status(1).unwrap();
        assert_eq!(jobs.prepare_close(&status, [2].into(), false).count(), 0);
        let close = jobs.prepare_close(&status, [1].into(), false);
        assert_eq!(close.count(), 1);
        jobs.confirm_close(&reg, &close).unwrap();
        assert_eq!(*run.stop.borrow(), folders::Stop::Interrupt);
        assert!(matches!(
            jobs.close_state(&status, &close),
            CloseState::Waiting
        ));
        let child = folders::Member {
            path: "/dir/file".into(),
            name: "file".into(),
            local: "source".into(),
            attrs: None,
            directory: Some("/dir".into()),
        };
        assert_eq!(
            jobs.enqueue_child(&reg, &run, child, 0),
            Err("files.stopping")
        );
        jobs.end_folder(run, vec![], None);
        assert!(matches!(
            jobs.close_state(&status, &close),
            CloseState::Ready
        ));
        jobs.reopen(&close);
        let mut moved = c.clone();
        moved.server.target = "other key".into();
        assert!(matches!(
            jobs.start_folder(&reg, &moved, "batch"),
            Err("files.serverChanged")
        ));
        assert!(jobs.start_folder(&reg, &c, "batch").is_ok());
    }

    #[test]
    fn transfer_admission_checks_both_server_keys_and_reconnected_listings() {
        let (mut b, scope) = remote();
        let (reg, mut jobs) = queue();
        let mut other = connection();
        other.server.target = "different".into();
        assert_eq!(
            jobs.download(&reg, &b, scope, &other, vec![], 1),
            Err("files.serverChanged")
        );
        assert!(matches!(
            Uploads::prepare(&b, scope, other, None, vec![]),
            Err("files.serverChanged")
        ));
        b.session(1, session(11), Duration::ZERO);
        let new = b.visible().unwrap();
        b.update(
            new,
            Update::Finished(Err("files.locationTimeout")),
            Duration::ZERO,
        );
        assert!(!b.can_change(new));
        let mut c = connection();
        c.link = Link::Ready(op(11));
        assert_eq!(
            jobs.download(&reg, &b, new, &c, vec![], 1),
            Err("files.stale")
        );
    }

    #[test]
    fn closing_rechecks_the_set_and_excludes_admission_and_retry_until_drained() {
        let (b, scope) = remote();
        let (reg, mut jobs) = queue();
        let prepare =
            |jobs: &Jobs| jobs.prepare_close(&reg.transfer_status(1).unwrap(), [1].into(), false);
        let empty = prepare(&jobs);
        jobs.upload(&reg, &b, plan(&b, scope, "a"), Decision::Skip, 0)
            .unwrap();
        assert_eq!(jobs.confirm_close(&reg, &empty), Err("files.stale"));
        let job = reg.claim_task(1).unwrap();
        let _owner = reg.accept_attempt(&job.ticket, op(20), None).unwrap();
        jobs.interrupt(&reg, 1);
        assert_eq!(
            jobs.retry(&reg, &connection(), "a", None),
            Err("files.stopping")
        );
        let close = prepare(&jobs);
        jobs.confirm_close(&reg, &close).unwrap();
        assert_eq!(
            jobs.upload(&reg, &b, plan(&b, scope, "b"), Decision::Skip, 0)
                .map(|_| ()),
            Err("files.stopping")
        );
    }

    #[test]
    fn only_a_ready_owner_can_borrow_and_shutdown_waits_for_drain() {
        let (b, scope) = remote();
        let (reg, mut jobs) = queue();
        jobs.upload(&reg, &b, plan(&b, scope, "a"), Decision::Skip, 0)
            .unwrap();
        let job = reg.claim_task(1).unwrap();
        let call = TransferCall::Attempt {
            run: 1,
            task: job.ticket.task.clone(),
            host: "app".into(),
            upload: true,
            uri: "source".into(),
            name: "one".into(),
            tree: String::new(),
            attempt: job.ticket.attempt,
        };
        let mut c = connection();
        let mut call = call;
        if let TransferCall::Attempt { run, .. } = &mut call {
            *run += 1;
        }
        assert!(jobs.attempt(&call, &c, 20).is_err());
        if let TransferCall::Attempt { run, host, .. } = &mut call {
            *run = 1;
            *host = "other".into();
        }
        assert!(jobs.attempt(&call, &c, 20).is_err());
        if let TransferCall::Attempt { host, .. } = &mut call {
            *host = "app".into();
        }
        assert!(
            matches!(jobs.attempt(&call,&c,20),Ok(HostAnswer::Attempt{session:Some(id),..}) if id==op(10))
        );
        c.link = Link::Login;
        assert!(jobs.attempt(&call, &c, 20).is_err());
        c.link = Link::Ready(op(11));
        assert!(jobs.attempt(&call, &c, 20).is_err());
        let _owner = reg.accept_attempt(&job.ticket, op(20), None).unwrap();
        let close = jobs.prepare_close(&reg.transfer_status(1).unwrap(), [1].into(), false);
        assert_eq!(close.count(), 1);
        jobs.confirm_close(&reg, &close).unwrap();
        let mut status = reg.transfer_status(1).unwrap();
        assert_eq!(status.snapshot.rows[0].state, State::Failed);
        assert!(matches!(
            jobs.close_state(&status, &close),
            CloseState::Waiting
        ));
        let exit = jobs.prepare_close(&status, [1].into(), true);
        jobs.confirm_close(&reg, &exit).unwrap();
        status.draining.clear();
        assert!(matches!(
            jobs.close_state(&status, &close),
            CloseState::Ready
        ));
        assert!(matches!(
            jobs.close_state(&status, &exit),
            CloseState::Ready
        ));
        status.checkpointed = true;
        assert!(matches!(
            jobs.close_state(&status, &exit),
            CloseState::Ready
        ));
    }
    #[test]
    fn conflict_inspection_is_bound_to_the_original_directory_and_answer() {
        let (mut b, scope) = remote();
        let (reg, mut jobs) = queue();
        let mut p = Uploads::prepare(
            &b,
            scope,
            connection(),
            None,
            (0..7)
                .map(|i| Upload {
                    folder: false,
                    id: i.to_string(),
                    name: format!("item{i}"),
                    uri: format!("src{i}"),
                })
                .collect(),
        )
        .unwrap();
        let attrs = SftpAttrs {
            size: Some(4),
            mtime: Some(5),
            mode: Some(0o100644),
            uid: None,
            gid: None,
        };
        let answers = (0..7)
            .map(|i| (format!("item{i}"), Some(attrs.clone())))
            .collect();
        assert!(
            matches!(p.inspected(answers).unwrap(),Some(Question::Conflicts{count:7,first,upload:true,folders:false}) if first.len()==5)
        );
        b.refresh_now(1, Duration::ZERO);
        let scope2 = b.visible().unwrap();
        b.update(
            scope2,
            Update::Opened(b.directory(scope2).unwrap().clone()),
            Duration::ZERO,
        );
        b.update(scope2, Update::Listed { watching: false }, Duration::ZERO);
        jobs.upload(&reg, &b, p, Decision::Overwrite, 0).unwrap();
        assert_eq!(reg.snapshot(1).unwrap().rows.len(), 7);
    }
    #[test]
    fn a_drop_reserves_names_in_the_listed_child_not_its_parent() {
        use moke_kernel::files::page;
        let (mut b, _) = remote();
        let now = Duration::ZERO;
        b.refresh_now(1, now);
        let scope = b.visible().unwrap();
        let entry = |name: &str, kind| page::Entry {
            name: name.into(),
            path: format!("/home/u/{name}"),
            is_dir: kind == 0o040755,
            is_link: false,
            size: 0,
            mtime: 7,
            permissions: String::new(),
            mode: Some(kind),
        };
        let listing = |path: &str, entries| page::Listing {
            directory: page::Directory {
                path: path.into(),
                own: path.into(),
                leads: Some(path.into()),
            },
            server: connection().server,
            entries,
        };
        b.remote_listing(
            scope,
            listing("/home/u", vec![entry("docs", 0o040755)]),
            now,
        );
        let child = listing(
            "/home/u/docs",
            vec![entry("x", 0o100644), entry("x-1", 0o100644)],
        );
        let mut changed = listing("/home/u/docs", vec![]);
        changed.server.target = "other".into();
        assert!(matches!(
            Uploads::prepare(
                &b,
                scope,
                connection(),
                Some((&key("docs"), changed)),
                vec![]
            ),
            Err("files.serverChanged")
        ));
        let mut plan = Uploads::prepare(
            &b,
            scope,
            connection(),
            Some((&key("docs"), child)),
            vec![Upload {
                folder: false,
                id: "u".into(),
                name: "x".into(),
                uri: "source".into(),
            }],
        )
        .unwrap();
        let attrs = SftpAttrs {
            size: Some(0),
            mtime: Some(7),
            mode: Some(0o100644),
            uid: None,
            gid: None,
        };
        plan.inspected([("x".into(), Some(attrs))].into()).unwrap();
        let (reg, mut jobs) = queue();
        jobs.upload(&reg, &b, plan, Decision::KeepBoth, 0).unwrap();
        let job = reg.claim_task(1).unwrap();
        assert_eq!(job.row.path, "/home/u/docs/x-2");
        assert_eq!(job.row.folder.as_deref(), Some("/home/u/docs"));
        assert!(job.replace.is_none());
    }
    #[test]
    fn a_separate_copy_stays_until_removed_even_if_the_upload_was_draining() {
        let (b, scope) = remote();
        let (reg, mut jobs) = queue();
        jobs.upload(&reg, &b, plan(&b, scope, "a"), Decision::Skip, 0)
            .unwrap();
        let mut s = reg.transfer_status(1).unwrap();
        s.snapshot.rows[0].state = State::Done;
        s.snapshot.rows[0].saved_as = Some("/out/a-1".into());
        s.draining.insert("a".into());
        jobs.update(&reg, &s, Duration::ZERO);
        assert_eq!(jobs.deadline(), None);
        s.draining.clear();
        let later = Duration::from_secs(30);
        assert!(matches!(
            &jobs.update(&reg, &s, later)[..],
            [TransferEvent::Drained(_)]
        ));
        assert_eq!(
            jobs.show().next().unwrap().saved_as.as_deref(),
            Some("/out/a-1")
        );
        assert!(jobs.update(&reg, &s, later).is_empty());
        s.snapshot.rows.clear();
        assert!(matches!(&jobs.update(&reg,&s,later)[..],[TransferEvent::Remove(id)] if id=="a"));
        assert_eq!(jobs.show().count(), 0);
    }

    #[test]
    fn upload_progress_is_coalesced_and_finishes_once() {
        let (b, scope) = remote();
        let (reg, mut jobs) = queue();
        jobs.upload(&reg, &b, plan(&b, scope, "a"), Decision::Skip, 0)
            .unwrap();
        let mut s = reg.transfer_status(1).unwrap();
        s.snapshot.rows[0].state = State::Running;
        jobs.update(&reg, &s, Duration::ZERO);
        s.snapshot.rows[0].done = 400;
        assert!(jobs.update(&reg, &s, Duration::from_millis(249)).is_empty());
        assert_eq!(jobs.deadline(), Some(Duration::from_millis(250)));
        assert!(
            matches!(&jobs.update(&reg, &s,Duration::from_millis(250))[..],[TransferEvent::Row(v)] if v.done==400)
        );
        s.snapshot.rows[0].state = State::Done;
        s.draining.insert("a".into());
        let updates = jobs.update(&reg, &s, Duration::from_millis(251));
        assert!(matches!(
            &updates[..],
            [
                TransferEvent::Refresh { pane: 1, .. },
                TransferEvent::Row(_)
            ]
        ));
        s.draining.clear();
        assert!(matches!(
            &jobs.update(&reg, &s, Duration::from_secs(4))[..],
            [TransferEvent::Drained(_)]
        ));
        assert_eq!(jobs.show().count(), 1);
        assert!(matches!(
            &jobs.update(&reg, &s, Duration::from_millis(5251))[..],
            [TransferEvent::Remove(_)]
        ));
        assert!(jobs.update(&reg, &s, Duration::from_secs(30)).is_empty());
        assert_eq!(jobs.show().count(), 0);
        assert!(reg.snapshot(1).unwrap().rows.is_empty());
    }
    #[test]
    fn a_transfer_has_one_outcome_across_cancel_drain_and_close() {
        let mut seed = 17_u64;
        let (b, scope) = remote();
        for _ in 0..128 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let (reg, mut jobs) = queue();
            jobs.upload(&reg, &b, plan(&b, scope, "id"), Decision::Skip, 0)
                .unwrap();
            let job = reg.claim_task(1).unwrap();
            let _owner = reg.accept_attempt(&job.ticket, op(30), None).unwrap();
            let close = jobs.prepare_close(&reg.transfer_status(1).unwrap(), [1].into(), false);
            let mut endings = 0;
            for n in 0..16 {
                match (seed >> (n * 3)) & 7 {
                    0 => jobs.cancel(&reg, "id".into()),
                    1 => jobs.interrupt(&reg, 1),
                    2 => jobs.confirm_close(&reg, &close).unwrap(),
                    _ => (),
                }
                let status = reg.transfer_status(1).unwrap();
                for event in jobs.update(&reg, &status, Duration::from_millis(n * 10)) {
                    if let TransferEvent::Row(r) = event
                        && matches!(r.state, State::Cancelled | State::Failed)
                    {
                        endings += 1;
                    }
                }
            }
            jobs.confirm_close(&reg, &close).unwrap();
            let mut status = reg.transfer_status(1).unwrap();
            assert!(matches!(
                jobs.close_state(&status, &close),
                CloseState::Waiting
            ));
            for drained in [false, true] {
                if drained {
                    status.draining.clear();
                }
                for event in jobs.update(&reg, &status, Duration::from_secs(1)) {
                    if let TransferEvent::Row(r) = event
                        && matches!(r.state, State::Cancelled | State::Failed)
                    {
                        endings += 1;
                    }
                }
            }
            assert!(matches!(
                jobs.close_state(&status, &close),
                CloseState::Ready
            ));
            assert_eq!(endings, 1);
        }
    }

    #[test]
    fn undo_releases_the_pane_and_exit_can_proceed_with_unsaved_downloads() {
        use moke_kernel::files::queue::Storage;
        let (b, s) = remote();
        let (reg, mut jobs) = queue();
        for exit in [false, true] {
            let status = reg.transfer_status(1).unwrap();
            let close = jobs.prepare_close(&status, [1].into(), exit);
            jobs.confirm_close(&reg, &close).unwrap();
            assert!(matches!(
                jobs.close_state(&status, &close),
                CloseState::Ready
            ));
            assert!(
                jobs.upload(&reg, &b, plan(&b, s, "blocked"), Decision::Skip, 0)
                    .is_err()
            );
            jobs.reopen(&close);
        }
        jobs.download(
            &reg,
            &b,
            s,
            &connection(),
            vec![Download {
                id: "d".into(),
                name: key("a b"),
                tree: String::new(),
            }],
            0,
        )
        .unwrap();
        let exit = jobs.prepare_close(&reg.transfer_status(1).unwrap(), [1].into(), true);
        jobs.confirm_close(&reg, &exit).unwrap();
        let mut status = reg.transfer_status(1).unwrap();
        status.snapshot.storage = Storage::ReadFailed;
        status.checkpointed = false;
        assert!(matches!(
            jobs.close_state(&status, &exit),
            CloseState::UnsavedDownloads
        ));
        let code = jobs.close_state(&status, &exit).notice().unwrap();
        assert_eq!(recovery(code), Some(Recovery::ExitAnyway));

        status.draining.insert("d".into());
        assert!(matches!(
            jobs.close_state(&status, &exit),
            CloseState::Waiting
        ));
        let changes = jobs.update(&reg, &status, Duration::ZERO);
        assert!(changes.iter().any(|e| matches!(
            e,
            TransferEvent::Storage {
                notice: Some("files.recordsUnreadable"),
                ..
            }
        )));
        jobs.reopen(&exit);
        jobs.upload(&reg, &b, plan(&b, s, "after"), Decision::Skip, 0)
            .unwrap();
    }

    #[test]
    fn a_file_that_a_cancelled_download_leaves_is_named_once() {
        use moke_kernel::files::queue::{Command, Leftover};
        let (b, s) = remote();
        let (reg, mut jobs) = queue();
        let file = Download {
            id: "d".into(),
            name: key("a b"),
            tree: String::new(),
        };
        jobs.download(&reg, &b, s, &connection(), vec![file], 0)
            .unwrap();
        let mut heard = |left: Option<Leftover>, draining: bool| {
            let mut status = reg.transfer_status(1).unwrap();
            status.snapshot.rows[0].uri = "file:d".into();
            status.snapshot.leftovers = left.map(|kind| ("d".into(), kind)).into_iter().collect();
            if draining {
                status.draining.insert("d".into());
            }
            let events = jobs.update(&reg, &status, Duration::ZERO).into_iter();
            let named = events.filter_map(|e| match e {
                TransferEvent::Kept(uri) => Some(uri),
                _ => None,
            });
            named.collect::<Vec<_>>()
        };
        let cancel = || reg.command(1, Command::Cancel { id: "d".into() });
        assert!(heard(None, false).is_empty());
        cancel();
        // What it is before the writer has closed may still change.
        assert!(heard(Some(Leftover::Kept), true).is_empty());
        assert!(heard(Some(Leftover::Deleting), true).is_empty());
        assert_eq!(heard(Some(Leftover::Kept), false), ["file:d"]);
        assert!(heard(Some(Leftover::Kept), false).is_empty());
        let c = connection();
        let stamp = moke_kernel::files::transfer::stamp(c.binding, &c.target, c.epoch);
        reg.retry(1, "d", None, stamp);
        assert!(heard(None, false).is_empty());
        cancel();
        assert_eq!(heard(Some(Leftover::Kept), false), ["file:d"]);
    }

    #[test]
    fn a_notice_promises_another_attempt_only_if_there_will_be_one() {
        use moke_kernel::files::queue::{Hold, Storage};
        let (reg, mut jobs) = queue();
        let pending = Storage::Pending { seq: 1, io: true };
        for (storage, hold, expected) in [
            (Storage::ReadFailed, None, "files.recordsUnreadable"),
            (
                Storage::ReadFailed,
                Some(Hold::Closed),
                "files.recordsUnreadable",
            ),
            (
                Storage::ReadFailed,
                Some(Hold::Elsewhere),
                "files.recordsElsewhere",
            ),
            (pending, None, "files.recordsUnsaved"),
            // The same checkpoint, which now waits for the user.
            (pending, Some(Hold::Closed), "files.recordsLocked"),
        ] {
            let mut status = reg.transfer_status(1).unwrap();
            status.snapshot.storage = storage;
            status.hold = hold;
            let shown = jobs.update(&reg, &status, Duration::ZERO);
            assert!(
                matches!(shown[..], [TransferEvent::Storage { notice: Some(code), .. }] if code == expected),
                "{storage:?} {hold:?}"
            );
            assert!(jobs.update(&reg, &status, Duration::ZERO).is_empty());
            let waits = expected != "files.recordsUnsaved";
            assert_eq!(recovery(expected), waits.then_some(Recovery::Retry));
        }
    }

    #[test]
    fn queued_conflicts_are_not_generic_restart_approvals() {
        use moke_domain::TransferResult;
        use moke_kernel::files::queue::Failure;
        let (b, s) = remote();
        let (reg, mut jobs) = queue();
        jobs.upload(&reg, &b, plan(&b, s, "new"), Decision::Skip, 0)
            .unwrap();
        let mut status = reg.transfer_status(1).unwrap();
        let row = &mut status.snapshot.rows[0];
        row.state = State::Failed;
        row.restart = Some(7);
        row.error = Some(Failure::Result(TransferResult::NeedsConfirmation));
        for (upload, done, code) in [
            (true, 0, "files.exists"),
            (true, 42, "files.restartUpload"),
            (false, 0, "files.restartDownload"),
        ] {
            status.snapshot.rows[0].upload = upload;
            status.snapshot.rows[0].done = done;
            jobs.update(&reg, &status, Duration::ZERO);
            let task = jobs.show().next().unwrap();
            assert_eq!(task.error(), Some(code));
            match task.question().unwrap() {
                Question::Conflicts {
                    folders: false,
                    count: 1,
                    first,
                    upload: true,
                } => {
                    assert_eq!(done, 0);
                    assert_eq!(first, [key("one")]);
                }
                Question::Restart { upload: flag } => {
                    assert_eq!(flag, upload);
                    assert!(!upload || done > 0);
                }
                _ => panic!(),
            }
        }
    }

    #[test]
    fn upload_inspection_never_offers_replacing_a_directory_or_link() {
        let (b, scope) = remote();
        for mode in [0o040755, 0o120777] {
            let mut plan = Uploads::prepare(
                &b,
                scope,
                connection(),
                None,
                vec![Upload {
                    folder: false,
                    id: "a".into(),
                    name: "x".into(),
                    uri: "source".into(),
                }],
            )
            .unwrap();
            let attrs = SftpAttrs {
                size: Some(9),
                mtime: Some(20),
                mode: Some(mode),
                uid: None,
                gid: None,
            };
            assert_eq!(
                plan.inspected([("x".into(), Some(attrs))].into()),
                Err("files.exists")
            );
        }
    }

    #[test]
    fn link_downloads_use_a_safe_leaf_without_rewriting_the_remote_path() {
        use moke_kernel::files::page;
        let (mut b, _) = remote();
        let name = "..\\x\u{202e}\n.txt";
        b.refresh_now(1, Duration::ZERO);
        let scope = b.visible().unwrap();
        b.remote_listing(
            scope,
            page::Listing {
                directory: page::Directory {
                    path: "/home/u".into(),
                    own: "/home/u".into(),
                    leads: Some("/home/u".into()),
                },
                server: connection().server,
                entries: vec![page::Entry {
                    name: name.into(),
                    path: format!("/home/u/{name}"),
                    is_dir: false,
                    is_link: true,
                    mode: Some(0o120777),
                    size: 1,
                    mtime: 2,
                    permissions: String::new(),
                }],
            },
            Duration::ZERO,
        );
        let (reg, mut jobs) = queue();
        jobs.download(
            &reg,
            &b,
            scope,
            &connection(),
            vec![Download {
                id: "d".into(),
                name: key(name),
                tree: String::new(),
            }],
            0,
        )
        .unwrap();
        let job = reg.claim_task(1).unwrap();
        assert_eq!(job.row.path, format!("/home/u/{name}"));
        assert!(!job.row.name.contains(['\\', '/', '\u{202e}', '\n']));
        assert!(job.row.size.is_none());
        let v = Viewer::open(&mut b, scope, &key(name), Duration::ZERO).unwrap();
        let (mut copies, _) = Copies::start();
        assert!(
            matches!(copies.export(&mut b,&v.file),Ok(CopyAction::ExportReadOnly{name,..}) if name==job.row.name)
        );
    }
    #[test]
    fn a_completed_download_stays_and_a_retry_never_migrates_to_another_server() {
        let (b, scope) = remote();
        let (reg, mut jobs) = queue();
        let mut c = connection();
        jobs.download(
            &reg,
            &b,
            scope,
            &c,
            vec![Download {
                id: "d".into(),
                name: key("a b"),
                tree: String::new(),
            }],
            0,
        )
        .unwrap();
        let mut saved = reg.transfer_status(1).unwrap();
        saved.snapshot.rows[0].state = State::Done;
        jobs.update(&reg, &saved, Duration::ZERO);
        jobs.update(&reg, &saved, Duration::from_secs(500));
        assert_eq!(jobs.show().count(), 1);
        jobs.interrupt(&reg, 1);
        c.server.target = "different".into();
        assert_eq!(jobs.retry(&reg, &c, "d", None), Err("files.serverChanged"));
        assert_eq!(reg.snapshot(1).unwrap().rows[0].state, State::Failed);
    }
}

#[test]
fn errors_distinguish_absence_refusal_and_uncertain_writes() {
    use moke_kernel::files::FileError;
    use moke_ssh::SshError;
    let permission = FileError::operation(SshError::Sftp { status: 3 });
    assert!(matches!(
        Answer::remote(Context::RemoveTree, &Err(permission.clone())),
        Answer::Uncertain {
            cause: "files.deleteIncomplete",
            ..
        }
    ));
    assert_eq!(
        remote_error(Context::List, &permission),
        "files.remoteDenied"
    );
    assert_eq!(
        remote_error(Context::Read, &permission),
        "files.remoteItemDenied"
    );
    let failure = FileError::operation(SshError::Sftp { status: 4 });
    assert_eq!(remote_error(Context::Read, &failure), "files.sftpStatus");
    let channel = FileError::Connect {
        error: SshError::NoChannel {
            reason: "ignored".into(),
        },
        dial: None,
    };
    assert_eq!(remote_error(Context::List, &channel), "files.channelLimit");
    assert_eq!(remote_error(Context::List, &FileError::Busy), "files.busy");
    assert!(matches!(
        Answer::remote(Context::RemoveTree, &Err(FileError::PartlyDeleted)),
        Answer::Uncertain {
            removed: 0,
            cause: "files.deleteIncomplete"
        }
    ));
    assert!(matches!(
        Answer::remote(Context::Rename, &Err(FileError::Cancelled)),
        Answer::Uncertain {
            cause: "files.unknownPending",
            ..
        }
    ));
    assert!(matches!(
        Answer::remote(Context::Rename, &Err(FileError::OtherServer)),
        Answer::Refused("files.serverChanged")
    ));
    assert_eq!(recovery("files.localDenied"), Some(Recovery::Parent));
    assert_eq!(recovery("files.diskDisconnected"), Some(Recovery::Home));
}

#[test]
fn arbitrary_switches_delayed_listings_and_watch_failures_only_update_the_visible_pane() {
    let mut random = 71_u64;
    let mut b = local();
    let source = Binding::Local(System::Linux);
    let mut latest = [0u64; 3];
    let mut old = Vec::new();
    let mut visible = Some(1);
    b.session(2, source.clone(), Duration::ZERO);
    for time in 1..=3000 {
        random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
        let pane = 1 + random % 2;
        let now = Duration::from_millis(53 * time);
        let event = (random >> 24) % 12;
        if let Some(scope) = b.visible() {
            old.push(scope)
        }
        let effects = match event {
            0..=2 => {
                visible = (event != 0).then_some(pane);
                b.show(visible, now)
            }
            3 => b.refresh(pane, now),
            4 => {
                latest[pane as usize] = time;
                b.terminal(pane, &source, Some(dir(time, true).path()), now)
            }
            5 => b.interaction(pane, Interaction::Menu, random & 4 == 0, now),
            6..=10 => {
                let index = if event == 6 {
                    old.len() - 1
                } else {
                    (random >> 32) as usize % old.len()
                };
                let scope = old[index];
                let late = Some(scope) != b.visible();
                let e = match (random >> 8) % 5 {
                    0 => Update::Opened(dir(time, true)),
                    1 => Update::Names(vec![(key("row"), EntryKind::Regular)]),
                    2 => Update::Listed { watching: true },
                    3 => Update::Changed,
                    _ => Update::Finished(Err("files.locationTimeout")),
                };
                let update = b.update(scope, e, now);
                if late {
                    assert!(update.is_empty());
                }
                update
            }
            _ => b.wake(now),
        };
        assert_eq!(b.visible().map(|s| s.pane), visible);
        if visible.is_none() {
            assert_eq!(reads(&effects), 0);
            assert!(b.deadline().is_none());
        }
        for e in effects {
            match e {
                Event::Read { scope, .. }
                | Event::Rows(scope, _)
                | Event::Status(scope, _)
                | Event::End(scope, _) => assert_eq!(Some(scope), b.visible()),
                _ => (),
            }
        }
    }
    // Complete outstanding work with the directory the browser actually
    // requested. A refresh cannot redirect an in-flight follow to the old folder.
    for pane in [1, 2] {
        let now = Duration::from_secs(500);
        b.show(Some(pane), now);
        b.interaction(pane, Interaction::Menu, false, now);
        b.wake(now + Duration::from_secs(1));
        for t in 2..6 {
            let now = now + Duration::from_secs(t);
            b.wake(now);
            if let Some((scope, path)) = b.requested() {
                let n = match path {
                    Path::Local(p) => p
                        .to_string_lossy()
                        .trim_start_matches("/folder")
                        .parse()
                        .unwrap(),
                    _ => 0,
                };
                b.update(scope, Update::Opened(dir(n, true)), now);
                b.update(scope, Update::Listed { watching: false }, now);
            }
        }
        assert_eq!(
            b.directory(b.visible().unwrap()).unwrap().path(),
            dir(latest[pane as usize], true).path()
        );
    }
}

#[test]
fn a_changed_preview_keeps_its_old_bytes_until_reloaded() {
    let now = Duration::ZERO;
    let (mut b, mut v) = preview(3, "one", false);
    let Some(PreviewAction::Read { id, .. }) = v.show() else {
        panic!()
    };
    let old = v.receive(&b, id, Ok(sample(b"old", 0)));
    b.refresh_now(1, now);
    opened(&mut b, true);
    assert_eq!(v.observe(&b), Some(PreviewAction::Changed));
    assert_eq!(v.show(), old);
    assert!(v.observe(&b).is_none());
    let next = v.reload(&mut b).unwrap();
    assert!(matches!(
        next.last(),
        Some(PreviewAction::Read { limit: 120, .. })
    ));
    assert_eq!(v.receive(&b, id, Ok(sample(b"old", 0))), None);
}

#[test]
fn roots_and_typed_paths_preserve_their_namespace() {
    for (input, expected) in [
        (r"C:\", Some(Path::Roots)),
        (r"\\server\share", None),
        (
            r"\\server\share\dir",
            Some(Path::Local(r"\\server\share\".into())),
        ),
    ] {
        let mut b = Fake::default();
        b.session(1, Binding::Local(System::Windows), Duration::ZERO);
        b.show(Some(1), Duration::ZERO);
        let scope = b.visible().unwrap();
        b.update(
            scope,
            Update::Opened(Directory::Local {
                path: input.into(),
                directory: 7,
                writable: true,
            }),
            Duration::ZERO,
        );
        assert_eq!(b.parent(scope), expected);
    }
    assert_eq!(
        Path::typed(System::Windows, true, "~/logs", Some("/home/u")),
        Some(Path::Remote("/home/u/logs".into()))
    );
    assert_eq!(
        Path::typed(System::Windows, false, r"C:relative", None),
        None
    );
}

#[test]
fn an_inline_edit_survives_a_collision_and_enter_precedes_focus_loss() {
    let mut b = local();
    let scope = opened(&mut b, true);
    let now = Duration::ZERO;
    let mut edit = Edit::begin(&mut b, scope, Some(key("one")), false, now).unwrap();
    assert_eq!(
        edit.submit(&mut b, "../unsafe".into(), now).unwrap().err(),
        Some("files.invalidName")
    );
    let (mut batch, steps) = edit.submit(&mut b, "two".into(), now).unwrap().unwrap();
    assert!(edit.submit(&mut b, "two".into(), now).is_none());
    let id = perform(&steps).id;
    let replies = batch.reply(&mut b, id, Answer::Refused("files.exists"), now);
    let Some(Step::End(result)) = replies.last() else {
        panic!()
    };
    edit.finish(&mut b, result.error, now);
    assert_eq!(edit.draft, "two");
    assert_eq!(edit.error, Some("files.exists"));
    assert!(edit.submit(&mut b, "three".into(), now).unwrap().is_ok());
}

mod workflows;

#[test]
fn a_small_image_that_grew_requires_confirmation_before_the_read() {
    let (mut b, mut viewer) = preview(75, "image.png", false);
    let Some(PreviewAction::Read {
        id,
        confirmed: false,
        ..
    }) = viewer.show()
    else {
        panic!()
    };
    let Some(PreviewAction::ConfirmImage(confirm)) =
        viewer.receive(&b, id, Ok(Sample::ConfirmImage(11_000_000)))
    else {
        panic!()
    };
    assert_eq!(viewer.size, Some(11_000_000));
    assert!(matches!(
        viewer.confirm(&mut b, confirm, true),
        Some(PreviewAction::Read {
            confirmed: true,
            ..
        })
    ));
}
