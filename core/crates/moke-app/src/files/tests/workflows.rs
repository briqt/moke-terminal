// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::files::{FileError, page};
use moke_ssh::SshError;
const NOW: Duration = Duration::ZERO;
const LATER: Duration = Duration::from_secs(2);

fn fill(b: &mut Fake, entries: &[(&str, EntryKind, u64)], size: u64) -> Vec<Event> {
    let scope = b.visible().unwrap();
    b.update(scope, Update::Opened(dir(1, true)), NOW);
    b.update(
        scope,
        Update::Names(entries.iter().map(|&(n, k, _)| (key(n), k)).collect()),
        NOW,
    );
    b.update(
        scope,
        Update::Details(
            entries
                .iter()
                .map(|&(n, _, id)| (key(n), Ok((id, detail(size)))))
                .collect(),
        ),
        NOW,
    );
    b.update(scope, Update::Listed { watching: true }, NOW)
}
fn outcome(steps: &[TestStep]) -> &Outcome {
    steps
        .iter()
        .find_map(|s| if let Step::End(o) = s { Some(o) } else { None })
        .unwrap()
}

#[test]
fn an_edit_and_its_identity_outlive_an_unrelated_change() {
    for changed in [false, true] {
        let mut b = local();
        let scope = opened(&mut b, true);
        let mut edit = Edit::begin(&mut b, scope, Some(key("one")), false, NOW).unwrap();
        assert!(b.update(scope, Update::Changed, NOW).is_empty());
        assert_eq!(b.blocked(1, LATER), Some(RefreshBlock::Editing));
        assert!(b.wake(LATER).is_empty());
        b.refresh_now(1, LATER);
        fill(
            &mut b,
            &[
                ("one", EntryKind::Regular, if changed { 2 } else { 1 }),
                ("log", EntryKind::Regular, 3),
            ],
            120,
        );
        let result = edit.submit(&mut b, "two".into(), LATER).unwrap();
        if changed {
            assert!(matches!(result, Err("files.stale")));
        } else {
            assert!(matches!(
                perform(&result.unwrap().1).action,
                Action::Rename { .. }
            ));
        }
    }
}

#[test]
fn notifications_do_not_replace_the_requested_path_or_starve_a_refresh() {
    for follow in [false, true] {
        let mut b = local();
        opened(&mut b, true);
        let target = dir(7, true);
        let events = if follow {
            b.terminal(1, &Binding::Local(System::Linux), Some(target.path()), NOW)
        } else {
            b.navigate(target.path(), NOW)
        };
        assert!(events.iter().any(|e| matches!(
            e,
            Event::Location {
                writable: false,
                ..
            }
        )));
        assert!(b.refresh(1, NOW).is_empty());
        assert_eq!(b.requested().unwrap().1, target.path());
        assert!(matches!(
            &b.wake(Duration::from_millis(400))[..],
            [Event::Status(_, Some("files.loading"))]
        ));
        // Even after the cooldown, an in-flight navigation owns the read.
        assert!(b.refresh(1, Duration::from_secs(1)).is_empty());
        assert_eq!(b.blocked(1, LATER), Some(RefreshBlock::Reading));
        let scope = b.visible().unwrap();
        b.update(scope, Update::Opened(target.clone()), LATER);
        b.update(scope, Update::Listed { watching: true }, LATER);
        for _ in 0..20 {
            assert!(b.refresh(1, LATER).is_empty());
        }
        assert_eq!(b.deadline(), Some(Duration::from_secs(3)));
        assert_eq!(reads(&b.wake(Duration::from_secs(3))), 1);
        assert_eq!(b.requested().unwrap().1, target.path());
        assert_eq!(reads(&b.refresh_now(1, Duration::from_secs(3))), 1);
    }
}

#[test]
fn a_bad_typed_path_reports_to_the_field_and_rearms_the_old_folder() {
    let mut b = local();
    opened(&mut b, true);
    b.navigate_input(dir(2, true).path(), NOW);
    let s = b.visible().unwrap();
    let failure = b.update(s, Update::Finished(Err("files.folderMissing")), NOW);
    assert!(matches!(
        &failure[0],
        Event::NavigationError(_, _, "files.pathNotFound")
    ));
    assert_eq!(b.directory(s), Some(&dir(1, true)));
    assert_eq!(reads(&b.wake(LATER)), 1);
    let s = opened(&mut b, true);
    assert_eq!(reads(&b.update(s, Update::Changed, LATER)), 1);
    let mut b = local();
    b.terminal(
        1,
        &Binding::Local(System::Linux),
        Some(dir(5, true).path()),
        NOW,
    );
    let error = Update::Finished(Err("files.localDenied"));
    let events = b.update(b.visible().unwrap(), error, NOW);
    assert!(matches!(
        events.last(),
        Some(Event::Read {
            path: Path::Home,
            ..
        })
    ));
}

#[test]
fn size_only_refresh_keeps_the_anchor_and_sends_only_changed_rows() {
    let mut b = local();
    let s = opened(&mut b, true);
    b.select(s, [key("one")], true);
    b.anchor(
        s,
        Some(Anchor {
            name: key("one"),
            offset: 3,
        }),
    );
    b.refresh_now(1, NOW);
    let events = fill(&mut b, &[("one", EntryKind::Regular, 42)], 200);
    let updated = b.listing(b.visible().unwrap()).unwrap();
    assert_eq!(updated.selection().len(), 1);
    assert_eq!(updated.anchor().unwrap().offset, 3);
    assert!(!events.iter().any(|e| matches!(e, Event::Reset(_))));
    assert!(
        events
            .iter()
            .any(|e| matches!(e,Event::Rows(_,Block::Update(rows)) if rows.len()==1))
    );
    b.refresh_now(1, LATER);
    let events = fill(&mut b, &[("one", EntryKind::Regular, 42)], 200);
    assert!(!events.iter().any(|e| matches!(e, Event::Rows(..))));
}

#[test]
fn an_authorized_batch_survives_a_pane_switch_and_reports_partial_copy() {
    let mut b = local();
    let scope = opened(&mut b, true);
    let (mut op, first) = Batch::begin(
        &mut b,
        scope,
        Change::Copy(vec!["/s/a".into(), "/s/b".into()]),
        NOW,
    )
    .unwrap();
    b.session(2, Binding::Local(System::Linux), NOW);
    b.show(Some(2), NOW);
    b.show(Some(1), NOW);
    b.wake(LATER);
    b.refresh_now(1, LATER);
    let next = op.reply(
        &mut b,
        perform(&first).id,
        Answer::Done { removed: 0 },
        LATER,
    );
    let end = op.reply(
        &mut b,
        perform(&next).id,
        Answer::Refused("files.stale"),
        LATER,
    );
    assert_eq!(outcome(&end).notice(), Some("files.partlyCopied"));
    assert_eq!(outcome(&end).reason(), Some("files.itemChanged"));
}

#[test]
fn permanent_deletion_asks_once_after_all_recycle_receipts() {
    let mut b = local();
    fill(
        &mut b,
        &[
            ("a", EntryKind::Directory, 1),
            ("b", EntryKind::Regular, 2),
            ("c", EntryKind::Regular, 3),
        ],
        0,
    );
    let scope = b.visible().unwrap();
    let (mut batch, mut steps) = Batch::begin(
        &mut b,
        scope,
        Change::Delete(["a", "b", "c"].map(key).into()),
        NOW,
    )
    .unwrap();
    for n in 0..3 {
        steps = batch.reply(&mut b, perform(&steps).id, Answer::Checked, NOW);
        steps = batch.reply(
            &mut b,
            perform(&steps).id,
            if n == 1 {
                Answer::Done { removed: 0 }
            } else {
                Answer::NoTrash
            },
            NOW,
        );
    }
    assert!(
        matches!(steps.last(),Some(Step::Ask{question:Question::Permanent{names},..}) if names.len()==2 && names[0].1==EntryKind::Directory)
    );
    steps = batch.reply(&mut b, ask(&steps), Answer::Decision(Decision::Delete), NOW);
    steps = batch.reply(&mut b, perform(&steps).id, Answer::Done { removed: 1 }, NOW);
    steps = batch.reply(
        &mut b,
        perform(&steps).id,
        Answer::Refused("files.serverChanged"),
        NOW,
    );
    assert_eq!(outcome(&steps).removed, 2);
    assert_eq!(outcome(&steps).reason(), Some("files.keyChanged"));
}

#[test]
fn copy_skip_keep_both_and_a_directory_collision_are_per_item() {
    for choice in [Decision::Skip, Decision::KeepBoth] {
        let mut b = local();
        fill(
            &mut b,
            &[
                ("a", EntryKind::Regular, 1),
                ("a-1", EntryKind::Regular, 2),
                ("b", EntryKind::Directory, 3),
            ],
            1,
        );
        let scope = b.visible().unwrap();
        let (mut op, steps) = Batch::begin(
            &mut b,
            scope,
            Change::Copy(["/s/a", "/s/b", "/s/c"].map(Into::into).into()),
            NOW,
        )
        .unwrap();
        assert!(matches!(
            steps.first(),
            Some(Step::Item {
                result: Err("files.exists"),
                ..
            })
        ));
        let mut steps = op.reply(&mut b, ask(&steps), Answer::Decision(choice), NOW);
        if choice == Decision::KeepBoth {
            assert!(
                matches!(&perform(&steps).action,Action::Copy{name,replace:None,..} if name==&key("a-2"))
            );
            steps = op.reply(&mut b, perform(&steps).id, Answer::Done { removed: 0 }, NOW);
        }
        assert!(
            matches!(&perform(&steps).action,Action::Copy{name,replace:None,..} if name==&key("c"))
        );
        steps = op.reply(&mut b, perform(&steps).id, Answer::Done { removed: 0 }, NOW);
        assert_eq!(
            outcome(&steps).skipped,
            if choice == Decision::Skip { 2 } else { 1 }
        );
    }
}

#[test]
fn a_case_variant_asks_the_disk_before_requesting_overwrite() {
    for system in [System::MacOS, System::Windows] {
        for same in [true, false] {
            let mut b = Fake::default();
            b.session(1, Binding::Local(system), NOW);
            b.show(Some(1), NOW);
            let scope = opened(&mut b, true);
            let (mut op, steps) =
                Batch::begin(&mut b, scope, Change::Copy(vec!["/s/ONE".into()]), NOW).unwrap();
            assert!(matches!(perform(&steps).action, Action::CheckAlias { .. }));
            let next = op.reply(&mut b, perform(&steps).id, Answer::Alias(same), NOW);
            assert_eq!(matches!(next.last(), Some(Step::Ask { .. })), same);
        }
    }
}

fn listing(entries: &[(&str, bool, bool, i64)]) -> page::Listing {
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
        entries: entries
            .iter()
            .map(|&(name, is_dir, is_link, size)| page::Entry {
                path: format!("/home/u/{name}"),
                name: name.into(),
                is_link,
                is_dir,
                size,
                mtime: 10,
                permissions: String::new(),
                mode: Some(if is_link {
                    0o120777
                } else if is_dir {
                    0o040755
                } else {
                    0o100600
                }),
            })
            .collect(),
    }
}

#[test]
fn two_windows_cannot_replay_each_others_serials() {
    let mut a = local();
    let mut b = local();
    let s = opened(&mut a, true);
    let t = opened(&mut b, true);
    let change = || Change::Create {
        name: "new".into(),
        folder: false,
    };
    let first = Batch::begin(&mut a, s, change(), NOW).unwrap().1;
    let next = Batch::begin(&mut b, t, change(), NOW).unwrap().1;
    assert!(perform(&next).id > perform(&first).id);
}

#[test]
fn a_link_keeps_its_original_path_and_deletion_type() {
    let (mut b, _) = remote();
    b.refresh_now(1, NOW);
    let scope = b.visible().unwrap();
    b.remote_listing(
        scope,
        listing(&[
            ("current", true, true, 12),
            ("bad/entry", false, false, 2),
            ("..", false, true, 1),
        ]),
        NOW,
    );
    let list = b.listing(scope).unwrap();
    assert_eq!(list.rows().len(), 1);
    let row = list.rows().next().unwrap();
    assert!(row.directory());
    assert_eq!(row.icon, moke_domain::files::Icon::Folder);
    assert_eq!(row.kind, EntryKind::Symlink);
    assert_eq!(
        b.paths(scope, &[key("current")]).unwrap(),
        vec![Path::Remote("/home/u/current".into())]
    );
    assert!(Viewer::open(&mut b, scope, &key("current"), NOW).is_err());
    let (mut op, steps) =
        Batch::begin(&mut b, scope, Change::Delete(vec![key("current")]), NOW).unwrap();
    let Step::Ask { id, .. } = steps[0] else {
        panic!()
    };
    let steps = op.reply(&mut b, id, Answer::Decision(Decision::Delete), NOW);
    let Step::Perform(r) = &steps[0] else {
        panic!()
    };
    assert_eq!(r.context(), Context::Remove);
    assert!(matches!(
        r.remote_change().unwrap().change,
        page::Change::Delete {
            mode: Some(0o120777),
            ..
        }
    ));
}

#[test]
fn remote_name_collisions_keep_the_draft_and_tree_failures_are_uncertain() {
    let (mut b, _) = remote();
    b.refresh_now(1, NOW);
    let scope = b.visible().unwrap();
    b.remote_listing(
        scope,
        listing(&[("a", false, false, 4), ("b", true, false, 0)]),
        NOW,
    );
    let mut edit = Edit::begin(&mut b, scope, Some(key("a")), false, NOW).unwrap();
    assert!(matches!(
        edit.submit(&mut b, "b".into(), NOW),
        Some(Err("files.exists"))
    ));
    assert_eq!(edit.draft, "b");
    assert!(matches!(edit.submit(&mut b, "c".into(), NOW), Some(Ok(_))));
    let mut req = Request {
        id: 4,
        scope,
        binding: session(10),
        directory: b.directory(scope).unwrap().clone(),
        action: Action::Remove(b.item(scope, &key("b")).unwrap()),
    };
    let failure = Err(FileError::operation(SshError::Sftp { status: 3 }));
    assert!(matches!(
        req.classify(&failure),
        Answer::Uncertain {
            cause: "files.deleteIncomplete",
            ..
        }
    ));
    req.action = Action::Create {
        name: "new".into(),
        folder: false,
    };
    assert!(matches!(req.classify(&failure), Answer::Uncertain { .. }));
}

#[test]
fn an_incomplete_remote_delete_has_one_warning_and_still_invalidates_the_listing() {
    let (mut b, _) = remote();
    b.refresh_now(1, NOW);
    let scope = b.visible().unwrap();
    let rows = || listing(&[("folder", true, false, 0), ("log", false, false, 1)]);
    b.remote_listing(scope, rows(), NOW);
    let (mut op, start) = Batch::begin(
        &mut b,
        scope,
        Change::Delete(vec![key("folder"), key("log")]),
        NOW,
    )
    .unwrap();
    let Step::Ask { id, .. } = start[0] else {
        panic!()
    };
    let steps = op.reply(&mut b, id, Answer::Decision(Decision::Delete), NOW);
    let Step::Perform(request) = &steps[0] else {
        panic!()
    };
    let done = op.reply(
        &mut b,
        request.id,
        Answer::Uncertain {
            removed: 0,
            cause: "files.deleteIncomplete",
        },
        NOW,
    );
    assert!(done.iter().any(|step| matches!(step,Step::End(outcome) if outcome.notice() == Some("files.deleteIncomplete"))));
    assert!(!b.can_change(scope));
    assert_eq!(reads(&b.wake(LATER)), 1);
    let new = b.visible().unwrap();
    let events = b.remote_listing(new, rows(), LATER);
    assert!(b.can_change(new));
    assert!(!events.iter().any(|event| matches!(
        event,
        Event::Status(_, Some("files.unknownReloaded" | "files.unknownPending"))
    )));
}

#[test]
fn a_preview_error_binary_and_changed_image_survive_redisplay() {
    for (read, expected) in [
        (
            Err("files.fileDenied"),
            PreviewAction::Error("files.fileDenied"),
        ),
        (Ok(Sample::Binary), PreviewAction::Display(Content::Info)),
    ] {
        let (b, mut v) = preview(3, "code", false);
        let Some(PreviewAction::Read { id, .. }) = v.show() else {
            panic!()
        };
        assert_eq!(v.receive(&b, id, read), Some(expected.clone()));
        assert_eq!(v.show(), Some(expected));
    }
    let (mut b, mut v) = preview(2, "photo.png", false);
    let Some(PreviewAction::Read { id, .. }) = v.show() else {
        panic!()
    };
    b.refresh_now(1, NOW);
    opened(&mut b, true);
    assert_eq!(
        v.stored(&b, id, 5),
        vec![PreviewAction::Release(5), PreviewAction::Changed]
    );
    assert_eq!(v.show(), Some(PreviewAction::Changed));
}

#[test]
fn reads_use_actual_bytes_for_virtual_files_and_split_utf8_tails() {
    let (b, mut viewer) = preview(0, "status", false);
    let Some(PreviewAction::Read { id, .. }) = viewer.show() else {
        panic!()
    };
    assert!(
        matches!(viewer.receive(&b,id,Ok(sample(b"running",0))),Some(PreviewAction::Display(Content::Text{bytes,..})) if &*bytes==b"running")
    );
    assert!(viewer.changed);
    let (b, mut v) = preview(2_000_000, "log", false);
    let Some(PreviewAction::Read { id, .. }) = v.show() else {
        panic!()
    };
    let raw = &"日志\n下一行".as_bytes()[1..];
    let result = v.receive(&b, id, Ok(sample(raw, 2_000_000)));
    assert!(
        matches!(result,Some(PreviewAction::Display(Content::Text{bytes,encoding:"UTF-8",..})) if &*bytes=="下一行".as_bytes())
    );
}

#[test]
fn external_copy_uses_the_current_object_across_refresh() {
    let (mut b, scope) = remote();
    let v = Viewer::open(&mut b, scope, &key("a b"), NOW).unwrap();
    let (mut copies, _) = Copies::start();
    let CopyAction::ExportReadOnly { id, .. } = copies.export(&mut b, &v.file).unwrap() else {
        panic!()
    };
    b.refresh_now(1, NOW);
    b.remote_listing(
        b.visible().unwrap(),
        listing(&[("a b", false, false, 8)]),
        NOW,
    );
    assert!(matches!(
        copies.received(&b, id, Ok(77)),
        Some(CopyAction::Launch { .. })
    ));
    assert!(copies.export(&mut b, &v.file).is_ok());
}

#[tokio::test]
async fn a_generic_refusal_only_means_a_collision_after_a_positive_inspection() {
    let (b, scope) = remote();
    let request = Request::<u64, Identity<u64>> {
        id: 1,
        scope,
        binding: session(10),
        directory: b.directory(scope).unwrap().clone(),
        action: Action::Create {
            name: "arrived".into(),
            folder: true,
        },
    };
    let failure = Err(FileError::operation(SshError::Sftp { status: 4 }));
    for exists in [true, false] {
        let answer = request
            .resolve(&failure, |dir, name, server| async move {
                assert_eq!(
                    (dir.path.as_str(), name.as_str(), server.target.as_str()),
                    ("/home/u", "arrived", "server key")
                );
                Ok(exists.then_some(moke_ssh::SftpAttrs {
                    size: None,
                    mtime: None,
                    mode: None,
                    uid: None,
                    gid: None,
                }))
            })
            .await;
        assert_eq!(matches!(answer, Answer::Refused("files.exists")), exists);
    }
}

#[cfg(unix)]
#[test]
fn non_text_paths_distinguish_copy_and_terminal_input() {
    use std::os::unix::ffi::OsStrExt;
    let mut b = local();
    let s = b.visible().unwrap();
    let name = Key::from(OsStr::from_bytes(b"x\xff"));
    b.update(s, Update::Opened(dir(1, true)), NOW);
    b.update(
        s,
        Update::Names(vec![(name.clone(), EntryKind::Regular)]),
        NOW,
    );
    assert_eq!(
        b.path_text(s, std::slice::from_ref(&name), None, false),
        Err("files.pathNotCopyable")
    );
    assert_eq!(
        b.path_text(
            s,
            &[name],
            Some(&moke_domain::local_shell::PasteShell::Posix),
            true
        ),
        Err("files.pathNotInsertable")
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Log {
    number: u64,
    size: u64,
}
impl SameFile for Log {
    fn same_file(&self, other: &Self) -> bool {
        self.number == other.number
    }
}

fn log_listing(browser: &mut Browser<u64, Log>, number: u64, size: u64, kind: EntryKind) -> Scope {
    browser.refresh_now(1, NOW);
    let scope = browser.visible().unwrap();
    browser.update(scope, Update::Opened(dir(1, true)), NOW);
    browser.update(scope, Update::Names(vec![(key("app.log"), kind)]), NOW);
    browser.update(
        scope,
        Update::Details(vec![(
            key("app.log"),
            Ok((Log { number, size }, detail(size))),
        )]),
        NOW,
    );
    browser.update(scope, Update::Listed { watching: true }, NOW);
    scope
}

const LOG_CHANGES: [(u64, EntryKind, bool); 3] = [
    (1, EntryKind::Regular, true),
    (2, EntryKind::Regular, false),
    (1, EntryKind::Symlink, false),
];

fn listed_log() -> (Browser<u64, Log>, Scope) {
    let mut browser = Browser::default();
    browser.session(1, Binding::Local(System::Linux), NOW);
    browser.show(Some(1), NOW);
    let scope = log_listing(&mut browser, 1, 10, EntryKind::Regular);
    (browser, scope)
}

#[test]
fn renaming_a_growing_log_checks_its_object_and_type() {
    for (number, kind, accepted) in LOG_CHANGES {
        let (mut browser, scope) = listed_log();
        let mut edit = Edit::begin(&mut browser, scope, Some(key("app.log")), false, NOW).unwrap();
        log_listing(&mut browser, number, 20, kind);
        let reply = edit.submit(&mut browser, "old.log".into(), NOW).unwrap();
        if accepted {
            assert!(matches!(
                perform(&reply.unwrap().1).action,
                Action::Rename { .. }
            ));
        } else {
            assert!(matches!(reply, Err("files.stale")));
        }
    }
}

#[test]
fn permanent_deletion_of_a_growing_log_stays_bound_to_the_selected_object() {
    for (number, kind, accepted) in LOG_CHANGES {
        let (mut browser, scope) = listed_log();
        let (mut batch, steps) = Batch::begin(
            &mut browser,
            scope,
            Change::Delete(vec![key("app.log")]),
            NOW,
        )
        .unwrap();
        assert!(matches!(perform(&steps).action, Action::Check(_)));
        log_listing(&mut browser, 1, 20, EntryKind::Regular);
        let steps = batch.reply(&mut browser, perform(&steps).id, Answer::Checked, NOW);
        assert!(matches!(perform(&steps).action, Action::Trash(_)));
        let steps = batch.reply(&mut browser, perform(&steps).id, Answer::NoTrash, NOW);
        let id = ask(&steps);
        log_listing(&mut browser, number, 30, kind);
        let steps = batch.reply(&mut browser, id, Answer::Decision(Decision::Delete), NOW);
        if accepted {
            assert!(matches!(perform(&steps).action, Action::Remove(_)));
        } else {
            assert!(matches!(
                steps.first(),
                Some(Step::End(Outcome {
                    error: Some("files.stale"),
                    ..
                }))
            ));
        }
    }
}

#[test]
fn overwriting_a_growing_log_requires_the_confirmed_version() {
    let (mut browser, scope) = listed_log();
    let (mut batch, steps) = Batch::begin(
        &mut browser,
        scope,
        Change::Copy(vec!["elsewhere/app.log".into()]),
        NOW,
    )
    .unwrap();
    log_listing(&mut browser, 1, 20, EntryKind::Regular);
    let steps = batch.reply(
        &mut browser,
        ask(&steps),
        Answer::Decision(Decision::Overwrite),
        NOW,
    );
    assert!(matches!(
        steps.first(),
        Some(Step::End(Outcome {
            error: Some("files.stale"),
            ..
        }))
    ));
}

#[test]
fn arriving_in_the_manually_chosen_folder_only_hides_the_return_button() {
    let mut b = local();
    opened(&mut b, true);
    let source = Binding::Local(System::Linux);
    b.navigate(dir(2, true).path(), NOW);
    let s = b.visible().unwrap();
    b.update(s, Update::Opened(dir(2, true)), NOW);
    b.update(s, Update::Listed { watching: true }, NOW);
    for (id, here) in [(2, true), (3, false)] {
        let events = b.terminal(1, &source, Some(dir(id, true).path()), NOW);
        assert!(
            matches!(&events[..],[Event::Location{at_terminal,following:false,..}] if *at_terminal==here)
        );
        assert_eq!(b.directory(s), Some(&dir(2, true)));
    }
    b.refresh_now(1, LATER);
    let events = b.update(
        b.visible().unwrap(),
        Update::Finished(Err("files.folderMissing")),
        LATER,
    );
    assert!(matches!(
        events.last(),
        Some(Event::Status(_, Some("files.folderMissing")))
    ));
}
