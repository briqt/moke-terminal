// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn source() -> Vec<Source> {
    vec![Source {
        path: "new.txt".into(),
        grant: Some("grant".into()),
        directory: false,
    }]
}
fn navigate(w: &mut Window) {
    command(w, json!({"action":"navigate","path":"/new"}));
    let scope = w.browser.visible().unwrap();
    let mut other = remote_listing();
    other.directory.path = "/new".into();
    other.directory.own = "/new".into();
    other.directory.leads = Some("/new".into());
    w.apply(Input::Remote(scope, Ok(other)), NOW);
}
fn disconnect() -> Input {
    session(
        7,
        Binding::Remote {
            host: "server".into(),
            link: Link::Disconnected,
        },
    )
}

#[test]
fn foreground_refresh_does_not_reject_files_or_the_destination() {
    for operation in ["import", "download", "drop"] {
        let mut w = remote();
        let scope = w.browser.visible().unwrap();
        let d = match operation {
            "import" => command(&mut w, json!({"action":"import"})),
            "download" => command(
                &mut w,
                json!({"action":"download","keys":["log"],"choose":true}),
            ),
            _ => w.apply(
                Input::Drop {
                    scope,
                    into: None,
                    sources: source(),
                },
                NOW,
            ),
        };
        let [Work::Native { id, .. } | Work::Inspect { id, .. }] = d.work.as_slice() else {
            panic!()
        };
        let refresh = w.apply(Input::Refresh(7), LATER);
        assert!(matches!(refresh.work.last(), Some(Work::Read { .. })));
        let id = if operation == "import" {
            let d = w.apply(Input::Reply(*id, Reply::Sources(Ok(source()))), LATER);
            let [Work::Inspect { id, .. }] = d.work.as_slice() else {
                panic!("{:?}", d.events)
            };
            *id
        } else {
            *id
        };
        let reply = if operation == "download" {
            Reply::Destination(Ok("save".into()))
        } else {
            Reply::Inspected(Ok([("new.txt".into(), None)].into()))
        };
        let d = w.apply(Input::Reply(id, reply), LATER);
        assert_eq!(
            w.app.prepare_close([7].into(), false).unwrap().count(),
            1,
            "{operation} {:?}",
            d.events
        );
    }
}

#[test]
fn one_stop_token_survives_the_native_move_and_disk_recheck() {
    for verifying in [false, true] {
        let mut w = local();
        let d = command(&mut w, json!({"action":"delete","keys":["log"]}));
        let seen = last(&d, "progress")["request"].clone();
        let [Work::Mutate(check)] = d.work.as_slice() else {
            panic!()
        };
        let d = w.apply(Input::Reply(check.id, Reply::Change(Answer::Checked)), NOW);
        let [Work::Trash { id, .. }] = d.work.as_slice() else {
            panic!()
        };
        let active = if verifying {
            let d = w.apply(Input::Reply(*id, Reply::Trash(Trash::Reported)), NOW);
            let [Work::VerifyTrash { id, .. }] = d.work.as_slice() else {
                panic!()
            };
            *id
        } else {
            *id
        };
        let stop = command(&mut w, json!({"action":"stop","request":seen}));
        assert_eq!(stop.completed, Some((1, Ok(()))));
        assert!(matches!(stop.work.as_slice(),[Work::Cancel(id)] if *id==active));
    }
}
#[test]
fn showing_before_session_does_not_break_another_panes_deadline() {
    let mut w = local();
    let id = trash(&mut w);
    w.apply(Input::Show(Some(8)), NOW);
    let at = w.pending[&id].1.deadline().unwrap();
    let result = w.apply(Input::Wake, at);
    assert!(matches!(result.work.last(), Some(Work::VerifyTrash { .. })));
    let d = w.apply(session(8, Binding::Local(local_system())), at);
    assert!(matches!(d.work.last(), Some(Work::Read { .. })));
}

#[test]
fn rejected_rename_cannot_leave_an_editor_in_the_next_directory() {
    let mut w = remote();
    command(&mut w, json!({"action":"rename","key":"log"}));
    let d = command(&mut w, json!({"action":"submit","text":"other"}));
    let [Work::Mutate(req)] = d.work.as_slice() else {
        panic!()
    };
    navigate(&mut w);
    let result = w.apply(
        Input::Reply(req.id, Reply::Change(Answer::Refused("files.exists"))),
        NOW,
    );
    assert!(last(&result, "edit")["field"].is_null());
    assert_eq!(last(&result, "result")["notice"]["code"], "files.exists");
    assert_eq!(
        command(&mut w, json!({"action":"create","folder":true})).completed,
        Some((1, Ok(())))
    );
}
#[test]
fn opening_a_copy_outlives_navigation_growth_and_disconnect_until_remove() {
    for grow in [false, true] {
        let mut w = remote();
        let d = command(&mut w, json!({"action":"open","key":"log","handler":42}));
        let [Work::Export { id, .. }] = d.work.as_slice() else {
            panic!()
        };
        if grow {
            w.apply(Input::Refresh(7), LATER);
            let mut changed = remote_listing();
            changed.entries[0].size += 1;
            w.apply(
                Input::Remote(w.browser.visible().unwrap(), Ok(changed)),
                LATER,
            );
        } else {
            navigate(&mut w);
        }
        let d = w.apply(Input::Reply(*id, Reply::Export(Ok(83))), LATER);
        let [
            Work::Native {
                id,
                action: Native::Launch(83, Some(42)),
                ..
            },
        ] = d.work.as_slice()
        else {
            panic!()
        };
        w.apply(Input::Reply(*id, Reply::Native(Ok(()))), LATER);
        let offline = w.apply(disconnect(), LATER);
        assert!(!offline.work.iter().any(|v| matches!(v, Work::Release(83))));
        let removed = w.apply(Input::Remove(7), LATER);
        assert!(removed.work.iter().any(|v| matches!(v, Work::Release(83))));
    }
}
#[test]
fn removing_an_unknown_pane_acknowledges_it_and_reopening_cancels_retirement() {
    let mut w = local();
    assert!(matches!(
        &w.apply(Input::Remove(9), NOW).work[..],
        [Work::Retired(9)]
    ));
    let id = trash(&mut w);
    w.apply(Input::Remove(7), NOW);
    w.apply(session(7, Binding::Local(local_system())), NOW);
    w.apply(Input::Show(Some(7)), NOW);
    let end = w.apply(Input::Reply(id, Reply::Trash(Trash::Cancelled)), NOW);
    assert!(!end.work.iter().any(|e| matches!(e, Work::Retired(7))));
}

#[test]
fn disconnect_dismisses_prompts_and_identifies_the_row_being_edited() {
    let mut w = remote();
    let d = command(&mut w, json!({"action":"rename","key":"log"}));
    assert_eq!(last(&d, "edit")["field"]["key"], "log");
    let d = command(&mut w, json!({"action":"submit","text":"x"}));
    assert!(matches!(d.work.as_slice(), [Work::Mutate(_)]));
    let again = command(&mut w, json!({"action":"submit","text":"x"}));
    assert!(again.work.is_empty());
    assert_eq!(again.completed, Some((1, Ok(()))));
    assert!(last(&w.apply(disconnect(), NOW), "edit")["field"].is_null());
    let mut w = remote();
    let d = command(&mut w, json!({"action":"delete","keys":["log"]}));
    let id = last(&d, "ask")["request"].clone();
    assert_eq!(last(&w.apply(disconnect(), NOW), "dismiss")["request"], id);
}

#[test]
fn batch_success_never_fills_the_terminal_command_queue() {
    let mut w = remote();
    command(&mut w, json!({"action":"refresh"}));
    let scope = w.browser.visible().unwrap();
    let mut many = remote_listing();
    let entry = many.entries.pop().unwrap();
    let names = (0..2000).map(|i| format!("f{i}")).collect::<Vec<_>>();
    many.entries = names
        .iter()
        .map(|name| page::Entry {
            name: name.clone(),
            path: format!("/dir/{name}"),
            ..entry.clone()
        })
        .collect();
    w.apply(Input::Remote(scope, Ok(many)), NOW);
    let d = command(&mut w, json!({"action":"delete","keys":names}));
    let mut d = command(
        &mut w,
        json!({"action":"answer","request":last(&d,"ask")["request"],"choice":"delete"}),
    );
    let mut events = 0;
    let mut n = 0;
    while let Some(Work::Mutate(r)) = d.work.first() {
        events += d.events.len();
        n += 1;
        assert!(n <= 2000);
        d = w.apply(
            Input::Reply(r.id, Reply::Change(Answer::Done { removed: 1 })),
            NOW,
        );
    }
    assert_eq!(n, 2000);
    assert_eq!(last(&d, "result")["removed"], 2000);
    assert_eq!(events, 1);
}

#[test]
fn a_refused_trash_request_keeps_the_actual_disk_reason() {
    let mut w = local();
    let id = trash(&mut w);
    let d = w.apply(
        Input::Reply(id, Reply::Trash(Trash::Refused(disk::Error::InUse))),
        NOW,
    );
    let notice = last(&d, "result")["notice"].clone();
    assert_eq!(notice["code"], "files.inUse");
    assert_eq!(notice["button"]["action"], "retry");
}

#[test]
fn the_unknown_move_is_not_counted_when_a_new_object_has_taken_the_name() {
    for reported in [false, true] {
        let mut w = local();
        let id = trash(&mut w);
        let d = w.apply(
            if reported {
                Input::Reply(id, Reply::Trash(Trash::Reported))
            } else {
                Input::Timeout(id)
            },
            NOW,
        );
        let [Work::VerifyTrash { id, .. }] = d.work.as_slice() else {
            panic!()
        };
        let end = w.apply(
            Input::Reply(*id, Reply::Verified(Ok(disk::Presence::Replaced))),
            NOW,
        );
        let value = last(&end, "result");
        assert_eq!(value["uncertain"], !reported);
        assert_eq!(value["removed"], usize::from(reported));
    }
}

#[test]
fn a_late_move_refreshes_once_without_replaying_the_outcome() {
    let mut w = local();
    let id = trash(&mut w);
    let d = w.apply(Input::Timeout(id), NOW);
    let [Work::VerifyTrash { id: check, .. }] = d.work.as_slice() else {
        panic!()
    };
    w.apply(
        Input::Reply(*check, Reply::Verified(Ok(disk::Presence::Here))),
        NOW,
    );
    let late = || Input::Reply(id, Reply::Trash(Trash::Reported));
    let d = w.apply(late(), LATER);
    assert!(d.work.iter().any(|w| matches!(w, Work::Read { .. })));
    assert!(d.events.iter().all(|(_, v)| v["kind"] != "result"));
    assert!(w.apply(late(), LATER).work.is_empty());
}

#[test]
fn dropping_in_the_same_directory_survives_a_staged_refresh() {
    let mut w = remote();
    let scope = w.browser.visible().unwrap();
    w.apply(Input::Refresh(7), LATER);
    let drop = || Input::Drop {
        scope,
        into: None,
        sources: source(),
    };
    assert!(matches!(
        w.apply(drop(), LATER).work.as_slice(),
        [Work::Inspect { .. }]
    ));
    let current = w.browser.visible().unwrap();
    w.apply(Input::Remote(current, Ok(remote_listing())), LATER);
    assert!(matches!(
        w.apply(drop(), LATER).work.as_slice(),
        [Work::Inspect { .. }]
    ));
    navigate(&mut w);
    assert_eq!(
        last(&w.apply(drop(), LATER), "notice")["reason"]["code"],
        STALE
    );
}

#[test]
fn disconnection_preserves_preview_bytes_but_cancels_an_unfinished_external_copy() {
    let mut w = remote();
    let d = command(&mut w, json!({"action":"preview","key":"log"}));
    let [Work::Preview { id, .. }] = d.work.as_slice() else {
        panic!()
    };
    w.apply(
        Input::Reply(
            *id,
            Reply::Preview(Ok(Sample::Bytes {
                bytes: Arc::from(b"old data".as_slice()),
                offset: 0,
                size: 8,
                changed: false,
            })),
        ),
        NOW,
    );
    let copy = command(&mut w, json!({"action":"open","key":"log"}));
    let [Work::Export { id, .. }] = copy.work.as_slice() else {
        panic!()
    };
    let d = w.apply(disconnect(), NOW);
    assert_eq!(last(&d, "notice")["reason"]["code"], "files.disconnected");
    let preview = last(&d, "preview");
    assert_eq!(preview["change"]["code"], "files.disconnected");
    assert!(
        matches!(w.app.content(7,preview["content"].as_u64().unwrap()),Some(Content::Text{bytes,..}) if &*bytes==b"old data")
    );
    assert!(matches!(
        w.apply(Input::Reply(*id, Reply::Export(Ok(32))), NOW)
            .work
            .as_slice(),
        [Work::Release(32)]
    ));
}

#[test]
fn removing_a_partial_file_requires_the_kernel_to_own_that_exact_entry() {
    use moke_kernel::files::queue::{Command as QueueCommand, Discarded, Removal, Row, Version};
    let r = Arc::new(Registry::default());
    let run = r.start_queue("download:").unwrap();
    let mut w = Window::new(Application::new(r.clone(), run), true);
    w.apply(session(7, Binding::Local(local_system())), NOW);
    w.apply(Input::Show(Some(7)), NOW);
    for (id, uri) in [("a", "download:20"), ("b", "/selected/path")] {
        let row = Row {
            id: id.into(),
            host: "host".into(),
            label: "name".into(),
            upload: false,
            path: "/file".into(),
            name: "file".into(),
            uri: uri.into(),
            tree: String::new(),
            actual_tree: None,
            total: Some(100),
            done: 30,
            state: moke_domain::CheckpointState::Failed,
            error: None,
            size: Some(100),
            modified: None,
            verified: Some(true),
            uid: None,
            gid: None,
            append: true,
            created: 1,
            destination: None,
            server: None,
            folder: None,
            restart: None,
            saved_as: None,
            left: Some(Version {
                length: 30,
                modified: 1,
            }),
        };
        r.enqueue(run, vec![(row, None)], None).unwrap();
    }
    r.command(run, QueueCommand::Interrupt);
    let remove = |w: &mut Window, id: &str| {
        command(
            w,
            json!({"action":"transfer","operation":"remove","task":id}),
        )
    };
    let d = remove(&mut w, "a");
    let [Work::Discard { id, task, .. }] = d.work.as_slice() else {
        panic!()
    };
    let held = r.begin_discard(run, task).unwrap();
    let outcome = r.settle_discard(held, Removal::Stuck);
    assert_eq!(outcome, Discarded::Failed);
    let d = w.apply(Input::Reply(*id, Reply::Discarded(outcome)), NOW);
    assert_eq!(last(&d, "notice")["reason"]["code"], "files.removeFailed");
    let d = remove(&mut w, "b");
    assert_eq!(last(&d, "notice")["reason"]["code"], "files.partialKept");
    assert!(d.work.is_empty());
    let rows = r.snapshot(run).unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "a");
}

#[test]
fn the_native_protocol_accepts_only_the_original_action_and_never_disk_evidence() {
    let events = Arc::new(Events::new(Probe));
    let sink = events.clone();
    let (tx, rx) = mpsc::channel();
    let panel = Panel::spawn(app(), true, move |d| {
        tx.send(d.publish(&sink).0).unwrap();
    })
    .unwrap();
    let take = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let send = |input| {
        panel.submit(input).unwrap();
        take()
    };
    assert!(matches!(
        take().as_slice(),
        [Job {
            work: Work::CleanAbandoned,
            ..
        }]
    ));
    send(session(7, Binding::Local(local_system())));
    let shown = send(Input::Show(Some(7)));
    let [
        Job {
            work: Work::Read { scope, .. },
            ..
        },
    ] = shown.as_slice()
    else {
        panic!()
    };
    for update in disk::fake_list(OsStr::new("log"), 2) {
        send(Input::Local(*scope, update));
    }
    let submit = |mut value: Value, id: u64| {
        value["op"] = "files".into();
        value["view"] = 7.into();
        value["revision"] = scope.revision.into();
        events.accept(id).unwrap();
        send(Input::Command {
            id,
            view: 7,
            args: value,
        })
    };
    let mut jobs = submit(json!({"action":"delete","keys":["log"]}), 1);
    jobs.pop()
        .unwrap()
        .receipt
        .unwrap()
        .reply(Reply::Change(Answer::Checked))
        .unwrap();
    let mut trash = take().pop().unwrap().native().unwrap();
    trash.publish(&events);
    trash.publish(&events);
    let body = std::iter::from_fn(|| poll(&events))
        .filter(|v| v["value"]["kind"] == "native")
        .collect::<Vec<_>>();
    assert_eq!(body.len(), 1);
    assert_eq!(body[0]["value"]["operation"], "trash");
    let report = |request: u64, result: Value| json!({"op":"files","view":7,"action":"nativeReply","request":request,"result":result});
    let id = trash.id();
    for forged in [
        json!({"status":"moved","removed":1}),
        json!({"status":"ok"}),
        json!({"status":"sources","paths":[]}),
        json!({"status":"verified"}),
    ] {
        assert!(trash.decode(report(id, forged)).is_err());
    }
    assert!(
        trash
            .decode(report(id + 1, json!({"status":"moved"})))
            .is_err()
    );
    let NativeResult::Reply(refused) = trash
        .decode(report(id, json!({"status":"refused","code":"files.inUse"})))
        .unwrap()
    else {
        panic!()
    };
    trash.complete(refused).unwrap();
    assert!(take().is_empty());
    let end = std::iter::from_fn(|| poll(&events))
        .find(|m| m["value"]["kind"] == "result")
        .unwrap();
    assert_eq!(end["value"]["notice"]["code"], "files.inUse");
    let mut picker = submit(json!({"action":"import"}), 2)
        .pop()
        .unwrap()
        .native()
        .unwrap();
    picker.publish(&events);
    let path = std::env::temp_dir().join("choice");
    let result = json!({"status":"sources","paths":[events::key(path.as_os_str())]});
    assert!(
        matches!(picker.decode(report(picker.id(),result)),Ok(NativeResult::Sources(paths)) if paths==[path])
    );
    assert!(
        picker
            .decode(report(
                picker.id(),
                json!({"status":"sources","paths":["../other"]})
            ))
            .is_err()
    );
    assert!(
        picker
            .decode(report(
                picker.id(),
                json!({"status":"sources","paths":[],"grant":"unverified"})
            ))
            .is_err()
    );
    drop(picker);
    assert!(take().is_empty());
}

#[test]
fn multiple_removals_waiting_on_one_batch_each_get_a_receipt() {
    let mut w = local();
    let id = trash(&mut w);
    w.apply(Input::Remove(7), NOW);
    w.apply(Input::Remove(7), NOW);
    let end = w.apply(Input::Reply(id, Reply::Trash(Trash::Cancelled)), NOW);
    assert!(matches!(
        end.work.as_slice(),
        [Work::Retired(7), Work::Retired(7)]
    ));
}
