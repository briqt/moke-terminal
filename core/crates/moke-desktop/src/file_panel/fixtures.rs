// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drive the same commands and receipts used by the native hosts. The
//! synthetic disk, page and clock never touch a user directory or service.
use super::*;
use moke_domain::files::local_system;
use moke_kernel::control::OperationId;
use std::ffi::OsStr;

const NOW: Duration = Duration::ZERO;
const LATER: Duration = Duration::from_secs(2);

fn session(pane: PaneId, binding: Binding) -> Input {
    Input::Session {
        pane,
        binding: binding.clone(),
        connection: None,
        label: "example".into(),
        home: None,
        shell: Some(if cfg!(windows) && matches!(&binding, Binding::Local(_)) {
            PasteShell::PowerShell
        } else {
            PasteShell::Posix
        }),
    }
}
fn app() -> Arc<Application> {
    let registry = Arc::new(Registry::default());
    let run = registry.start_queue("").unwrap();
    Application::new(registry, run)
}
fn listing(w: &mut Window, number: u128) {
    let scope = w.browser.visible().unwrap();
    for update in disk::fake_list(OsStr::new("log"), number) {
        w.apply(Input::Local(scope, update), NOW);
    }
}
fn local() -> Window {
    let mut w = Window::new(app(), true);
    w.apply(session(7, Binding::Local(local_system())), NOW);
    let result = w.apply(Input::Show(Some(7)), NOW);
    assert!(matches!(result.work.as_slice(), [Work::Read { .. }]));
    listing(&mut w, 2);
    w
}
fn command(w: &mut Window, mut v: Value) -> Delivery {
    let scope = w
        .browser
        .displayed(w.browser.visible().unwrap().pane)
        .unwrap();
    v["view"] = scope.pane.into();
    v["op"] = "files".into();
    if v.get("revision").is_none() {
        v["revision"] = scope.revision.into();
    }
    w.apply(
        Input::Command {
            id: 1,
            view: scope.pane,
            args: v,
        },
        NOW,
    )
}
fn last(d: &Delivery, kind: &str) -> Value {
    d.events
        .iter()
        .rev()
        .find(|(_, v)| v["kind"] == kind)
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| panic!("no {kind} in {:?}", d.events))
}
fn trash(w: &mut Window) -> u64 {
    let change = command(w, json!({"action":"delete","keys":["log"]}));
    let [Work::Mutate(check)] = change.work.as_slice() else {
        panic!("{:?}", change.completed)
    };
    assert!(matches!(
        local_change(check),
        Some(disk::Operation::Check(_))
    ));
    let wrong = w.apply(
        Input::Reply(check.id, Reply::Change(Answer::Done { removed: 1 })),
        NOW,
    );
    assert!(wrong.work.is_empty() && wrong.events.is_empty());
    let move_it = w.apply(Input::Reply(check.id, Reply::Change(Answer::Checked)), NOW);
    let [Work::Trash { id, .. }] = move_it.work.as_slice() else {
        panic!()
    };
    *id
}

#[test]
fn both_a_reported_move_and_a_lost_reply_require_independent_disk_evidence() {
    use disk::Presence::{Gone, Here};
    for timeout in [false, true] {
        for observation in [
            Ok(Gone),
            Ok(Here),
            Err(disk::Error::Denied),
            Err(disk::Error::Changed),
        ] {
            let mut w = local();
            let id = trash(&mut w);
            let callback = || Input::Reply(id, Reply::Trash(Trash::Reported));
            let checked = w.apply(
                if timeout {
                    Input::Timeout(id)
                } else {
                    callback()
                },
                NOW,
            );
            assert!(checked.events.iter().all(|(_, v)| v["kind"] != "result"));
            let [Work::VerifyTrash { id: check, item }] = checked.work.as_slice() else {
                panic!()
            };
            assert_ne!(id, *check);
            assert_eq!(item.name(), "log");
            let duplicate = w.apply(callback(), NOW);
            assert!(duplicate.events.is_empty() && duplicate.work.is_empty());
            let wrong = w.apply(Input::Reply(*check, Reply::Native(Ok(()))), NOW);
            assert!(wrong.events.is_empty());
            let d = w.apply(Input::Reply(*check, Reply::Verified(observation)), NOW);
            let result = last(&d, "result");
            let moved = usize::from(observation == Ok(Gone));
            assert_eq!(result["removed"], moved);
            assert_eq!(result["recycled"], moved);
            assert_eq!(result["moved"].is_string(), observation == Ok(Gone));
            assert_eq!(result["uncertain"], observation.is_err());
            if observation == Ok(Here) {
                assert_eq!(result["notice"]["code"], "files.trashUnchanged");
            }
            assert!(w.pending.is_empty());
            assert!(w.apply(Input::Timeout(*check), NOW).events.is_empty());
            assert_eq!(
                w.apply(Input::Wake, LATER)
                    .work
                    .iter()
                    .filter(|e| matches!(e, Work::Read { .. }))
                    .count(),
                usize::from(timeout || observation != Ok(Here))
            );
        }
    }
}

#[test]
fn a_timeout_check_is_not_a_permanent_delete_offer() {
    let mut w = local();
    let id = trash(&mut w);
    let d = w.apply(Input::Timeout(id), NOW);
    let [Work::VerifyTrash { id: check, .. }] = d.work.as_slice() else {
        panic!()
    };
    let d = w.apply(Input::Timeout(*check), NOW);
    assert_eq!(last(&d, "result")["uncertain"], true);
    assert!(d.events.iter().all(|(_, v)| v["kind"] != "ask"));
}
#[test]
fn only_a_native_refusal_can_offer_permanent_deletion_and_a_swap_invalidates_it() {
    let mut w = local();
    let id = trash(&mut w);
    let d = w.apply(Input::Reply(id, Reply::Trash(Trash::Unavailable)), NOW);
    let request = last(&d, "ask")["request"].clone();
    let bad = command(
        &mut w,
        json!({"action":"answer","request":request,"choice":"delete","path":"new"}),
    );
    assert_eq!(bad.completed, Some((1, Err(INVALID))));
    assert!(bad.work.is_empty());
    command(&mut w, json!({"action":"refresh"}));
    listing(&mut w, 3);
    let d = command(
        &mut w,
        json!({"action":"answer","request":request,"choice":"delete"}),
    );
    assert!(d.work.is_empty());
    assert_eq!(last(&d, "result")["notice"]["code"], STALE);
    assert_eq!(
        command(
            &mut w,
            json!({"action":"answer","request":request,"choice":"delete"})
        )
        .completed,
        Some((1, Err(STALE)))
    );
}

#[test]
fn stopping_and_changing_panes_do_not_drop_a_late_success() {
    let mut w = local();
    let id = trash(&mut w);
    let batch = w.batches[&7].serial;
    let d = w.apply(Input::Reply(id, Reply::Trash(Trash::Unavailable)), NOW);
    let d = command(
        &mut w,
        json!({"action":"answer","request":last(&d,"ask")["request"],"choice":"delete"}),
    );
    let [Work::Mutate(request)] = d.work.as_slice() else {
        panic!()
    };
    let id = request.id;
    assert!(matches!(
        local_change(request),
        Some(disk::Operation::Remove(_))
    ));
    let stop = command(&mut w, json!({"action":"stop","request":batch}));
    assert!(matches!(stop.work.as_slice(),[Work::Cancel(n)] if *n==id));
    w.apply(Input::Show(None), NOW);
    let d = w.apply(
        Input::Reply(id, Reply::Change(Answer::Done { removed: 1 })),
        LATER,
    );
    assert_eq!(last(&d, "result")["removed"], 1);
    assert!(d.work.is_empty());
    assert!(w.apply(Input::Timeout(id), LATER).events.is_empty());
}

#[test]
fn no_old_listing_can_publish_after_navigation_or_hiding() {
    let mut w = local();
    let original = w.browser.visible().unwrap();
    let d = command(&mut w, json!({"action":"home"}));
    assert!(matches!(d.work.last(), Some(Work::Read { .. })));
    let old = command(
        &mut w,
        json!({"action":"delete","keys":["log"],"revision":original.revision}),
    );
    assert_eq!(old.completed, Some((1, Err(STALE))));
    for block in disk::fake_list(OsStr::new("late"), 9) {
        let d = w.apply(Input::Local(original, block), NOW);
        assert!(d.work.is_empty() && d.events.is_empty());
    }
    let d = w.apply(Input::Wake, Duration::from_millis(400));
    assert_eq!(last(&d, "status")["reason"]["code"], "files.loading");
    let scope = w.browser.visible().unwrap();
    w.apply(Input::Show(None), LATER);
    assert!(
        w.apply(Input::FailedRead(scope, "files.listRead"), LATER)
            .events
            .is_empty()
    );
    assert!(w.apply(Input::Refresh(7), LATER).work.is_empty());
}

#[test]
fn preview_redisplay_is_not_a_second_read_and_late_resources_return() {
    let mut w = local();
    let d = command(&mut w, json!({"action":"preview","key":"log"}));
    let [Work::Preview { id, .. }] = d.work.as_slice() else {
        panic!()
    };
    let id = *id;
    assert!(command(&mut w, json!({"action":"show"})).work.is_empty());
    let d = w.apply(
        Input::Reply(
            id,
            Reply::Preview(Ok(Sample::Bytes {
                bytes: Arc::from(b"content".as_slice()),
                offset: 0,
                size: 7,
                changed: false,
            })),
        ),
        NOW,
    );
    let token = last(&d, "preview")["content"].as_u64().unwrap();
    assert!(matches!(
        w.app.content(7, token),
        Some(Content::Text { .. })
    ));
    command(&mut w, json!({"action":"back"}));
    assert!(w.app.content(7, token).is_none());
    let d = w.apply(
        Input::Reply(
            id,
            Reply::Stored {
                token: 42,
                changed: false,
            },
        ),
        NOW,
    );
    assert!(matches!(d.work.as_slice(), [Work::Release(42)]));
}

#[test]
fn raw_names_round_trip_but_an_invented_key_is_never_a_path() {
    #[cfg(unix)]
    let raw = json!([255, 120]);
    #[cfg(windows)]
    let raw = json!([55296, 120]);
    let name: command::Name = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(events::key(&name.key()), raw);
    let mut w = local();
    for key in [json!("../other"), raw] {
        let d = command(&mut w, json!({"action":"delete","keys":[key]}));
        assert_eq!(d.completed, Some((1, Err("files.itemChanged"))));
        assert!(d.work.is_empty());
    }
}

#[test]
fn a_reconnected_pane_rejects_an_old_reply_and_forged_disk_results() {
    let mut w = Window::new(app(), true);
    let binding = |serial| Binding::Remote {
        host: "example".into(),
        link: Link::Ready(OperationId {
            instance: 1,
            serial,
        }),
    };
    w.apply(session(7, binding(1)), NOW);
    w.apply(Input::Show(Some(7)), NOW);
    let scope = w.browser.visible().unwrap();
    w.apply(session(7, binding(2)), NOW);
    let d = w.apply(Input::FailedRead(scope, "files.remoteDenied"), NOW);
    assert!(d.events.is_empty());
    let d = command(
        &mut w,
        json!({"action":"answer","request":1,"choice":"delete","removed":1}),
    );
    assert_eq!(d.completed, Some((1, Err(INVALID))));
}

#[test]
fn silence_at_the_native_boundary_triggers_one_recheck_without_a_second_shell_callback() {
    let mut w = local();
    let id = trash(&mut w);
    let at = w.pending[&id].1.deadline().unwrap();
    let early = w.apply(Input::Wake, at - Duration::from_millis(1));
    assert_eq!(early.deadline, Some(w.app.start + at));
    assert!(early.work.is_empty());
    let d = w.apply(Input::Wake, at);
    let [Work::Cancel(cancelled), Work::VerifyTrash { id: check, .. }] = d.work.as_slice() else {
        panic!()
    };
    assert_eq!(*cancelled, id);
    assert!(w.apply(Input::Wake, at).work.is_empty());
    let d = w.apply(
        Input::Reply(*check, Reply::Verified(Ok(disk::Presence::Gone))),
        at,
    );
    assert_eq!(last(&d, "result")["recycled"], 1);
}

struct Probe;
impl Wake for Probe {
    fn signal(&self) {}
}
fn poll(events: &Events<Probe>) -> Option<Value> {
    let mut bytes = 0;
    let code = events.poll(&mut [], &mut bytes);
    if code == crate::protocol::EMPTY {
        return None;
    }
    assert_eq!(code, crate::protocol::MORE);
    let mut buffer = vec![0; bytes];
    assert_eq!(events.poll(&mut buffer, &mut bytes), crate::protocol::OK);
    Some(serde_json::from_slice(&buffer).unwrap())
}

#[test]
fn the_bridge_keeps_delta_order_and_one_completion() {
    let mut w = local();
    let events = Events::new(Probe);
    events.accept(1).unwrap();
    let d = command(&mut w, json!({"action":"show"}));
    let (work, _) = d.publish(&events);
    assert!(work.is_empty());
    let mut stream = std::iter::from_fn(|| poll(&events)).collect::<Vec<_>>();
    assert_eq!(stream.pop().unwrap(), json!({"id":1,"status":"ok"}));
    assert!(stream.iter().all(|e| e["event"] == "files"));
    let row = stream
        .iter()
        .position(|e| e["value"]["kind"] == "rows")
        .unwrap();
    let end = stream
        .iter()
        .position(|e| e["value"]["kind"] == "end")
        .unwrap();
    assert!(row < end);
    assert_eq!(stream[row]["view"], 7);
    assert_eq!(stream[row]["value"]["block"]["insert"][0][1]["key"], "log");
    events.finish(1, Ok(()));
    assert!(poll(&events).is_none());
}

#[test]
fn the_same_startup_gate_protects_the_protocol_and_worker() {
    let visible = std::env::var("MOKE_FILES").as_deref() == Ok("1");
    let request = crate::protocol::Request::parse(br#"{"op":"files","view":7,"action":"show"}"#);
    assert_eq!(request.is_some(), visible);
    let panel = Panel::start(app(), false, |_| {}).unwrap();
    assert_eq!(panel.is_some(), visible);
    assert!(
        crate::protocol::Request::parse(br#"{"op":"files","view":0,"action":"show"}"#).is_none()
    );
}

fn remote_listing() -> page::Listing {
    page::Listing {
        directory: page::Directory {
            path: "/dir".into(),
            own: "/dir".into(),
            leads: Some("/dir".into()),
        },
        server: moke_ssh::HostKeys {
            target: "server key".into(),
            jump: None,
        },
        entries: vec![page::Entry {
            path: "/dir/log".into(),
            name: "log".into(),
            is_dir: false,
            is_link: false,
            size: 8,
            mtime: 1,
            mode: Some(0o100644),
            permissions: String::new(),
        }],
    }
}

fn remote() -> Window {
    use moke_domain::{EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost};
    let mut w = Window::new(app(), false);
    let id = OperationId {
        instance: 1,
        serial: 3,
    };
    let link = Link::Ready(id);
    let mut ready = session(
        7,
        Binding::Remote {
            host: "server".into(),
            link: link.clone(),
        },
    );
    let Input::Session { connection, .. } = &mut ready else {
        unreachable!()
    };
    *connection = Some(Box::new(Connection {
        pane: 7,
        link,
        server: remote_listing().server,
        target: EffectiveTarget {
            host: RouteHost {
                id: "server".into(),
                telnet: false,
                use_mosh: false,
                auth: RouteAuth::Password,
                network_id: String::new(),
                jump_id: String::new(),
                endpoint: RouteEndpoint {
                    address: "example".into(),
                    port: 22,
                    username: "user".into(),
                },
            },
            jump: None,
            network: None,
        },
        label: "example".into(),
        binding: OperationId {
            instance: 1,
            serial: 1,
        },
        epoch: 1,
    }));
    w.apply(ready, NOW);
    w.apply(Input::Show(Some(7)), NOW);
    let scope = w.browser.visible().unwrap();
    w.apply(Input::Remote(scope, Ok(remote_listing())), NOW);
    w
}

#[test]
fn a_queued_download_survives_cancelled_quit_and_never_silently_discards_unsaved_progress() {
    let mut w = remote();
    let d = command(
        &mut w,
        json!({"action":"download","keys":["log"],"choose":false}),
    );
    assert_eq!(d.completed, Some((1, Ok(()))));
    let mut updates = w.app.take_updates().unwrap();
    assert!(w.app.take_updates().is_none());
    let (batch, _) = updates.update().unwrap();
    let d = w.apply(Input::Transfers(batch), NOW);
    assert_eq!(last(&d, "transfer")["state"], "queued");
    let close = w.app.prepare_close([7].into(), true).unwrap();
    assert_eq!(close.count(), 1);
    w.app.confirm_close(&close).unwrap();
    assert!(matches!(
        w.app.close_state(&close).unwrap(),
        CloseState::UnsavedDownloads
    ));
    w.app.reopen(&close);
    assert_eq!(
        command(
            &mut w,
            json!({"action":"download","keys":["log"],"choose":false})
        )
        .completed,
        Some((1, Ok(())))
    );
}

#[test]
fn a_lost_export_reply_cannot_launch_a_late_copy() {
    let mut w = remote();
    let d = command(&mut w, json!({"action":"open","key":"log"}));
    let [Work::Export { id, .. }] = d.work.as_slice() else {
        panic!()
    };
    let id = *id;
    w.apply(Input::Timeout(id), NOW);
    let late = w.apply(Input::Reply(id, Reply::Export(Ok(832))), NOW);
    assert!(matches!(late.work.as_slice(), [Work::Release(832)]));
}

#[test]
fn a_chooser_and_its_native_grant_cannot_follow_the_user_to_a_new_directory() {
    let mut w = remote();
    let d = command(
        &mut w,
        json!({"action":"download","keys":["log"],"choose":true}),
    );
    let [
        Work::Native {
            id,
            action: Native::SaveAs(_),
            ..
        },
    ] = d.work.as_slice()
    else {
        panic!()
    };
    let id = *id;
    command(&mut w, json!({"action":"navigate","path":"/new"}));
    let scope = w.browser.visible().unwrap();
    let mut other = remote_listing();
    other.directory.path = "/new".into();
    w.apply(Input::Remote(scope, Ok(other)), NOW);
    let d = w.apply(
        Input::Reply(id, Reply::Destination(Ok("grant".into()))),
        NOW,
    );
    assert_eq!(last(&d, "notice")["reason"]["code"], STALE);
    let close = w.app.prepare_close([7].into(), true).unwrap();
    assert_eq!(close.count(), 0);
}

#[test]
fn removing_the_pane_waits_for_the_pending_trash_check() {
    let mut w = local();
    let id = trash(&mut w);
    let d = w.apply(Input::Reply(id, Reply::Trash(Trash::Reported)), NOW);
    let [Work::VerifyTrash { id, .. }] = d.work.as_slice() else {
        panic!()
    };
    let closing = w.apply(Input::Remove(7), NOW);
    assert!(
        !closing
            .work
            .iter()
            .any(|work| matches!(work, Work::Retired(_)))
    );
    let d = w.apply(
        Input::Reply(*id, Reply::Verified(Ok(disk::Presence::Here))),
        LATER,
    );
    assert!(matches!(d.work.as_slice(), [Work::Retired(7)]));
    assert!(w.pending.is_empty());
    assert!(matches!(
        w.apply(Input::Remove(7), LATER).work.as_slice(),
        [Work::Retired(7)]
    ));
}

#[test]
fn an_upload_answer_cannot_target_a_later_connection_or_approve_another_operation() {
    let mut w = remote();
    let scope = w.browser.visible().unwrap();
    let drop = w.apply(
        Input::Drop {
            scope,
            into: None,
            sources: vec![
                Source {
                    path: "directory".into(),
                    grant: Some("root".into()),
                    directory: true,
                },
                Source {
                    path: "log".into(),
                    grant: Some("readable".into()),
                    directory: false,
                },
            ],
        },
        NOW,
    );
    assert!(!drop.events.iter().any(|(_, e)| e["kind"] == "notice"));
    let [Work::Inspect { id, names, .. }] = drop.work.as_slice() else {
        panic!()
    };
    assert_eq!(names, &["directory", "log"]);
    let attrs = moke_ssh::SftpAttrs {
        mode: Some(0o100644),
        size: Some(8),
        mtime: Some(1),
        uid: None,
        gid: None,
    };
    let asked = w.apply(
        Input::Reply(
            *id,
            Reply::Inspected(Ok([
                ("directory".into(), None),
                ("log".to_owned(), Some(attrs)),
            ]
            .into())),
        ),
        NOW,
    );
    let request = last(&asked, "ask")["request"].clone();
    let attempt = |w: &mut Window, choice: &str| {
        command(
            w,
            json!({"action":"answer","request":request,"choice":choice}),
        )
    };
    assert_eq!(attempt(&mut w, "delete").completed, Some((1, Err(INVALID))));
    w.apply(
        session(
            7,
            Binding::Remote {
                host: "server".into(),
                link: Link::Disconnected,
            },
        ),
        NOW,
    );
    assert_eq!(
        attempt(&mut w, "overwrite").completed,
        Some((1, Err(STALE)))
    );
    assert_eq!(w.app.prepare_close([7].into(), true).unwrap().count(), 0);
}

#[test]
fn late_home_and_input_changes_reissue_the_current_header_without_a_read() {
    let mut w = remote();
    let scope = w.browser.displayed(7).unwrap();
    let binding = w.browser.binding(7).unwrap().clone();
    let mut next = session(7, binding.clone());
    let Input::Session { home, shell, .. } = &mut next else {
        unreachable!()
    };
    *home = Some("/dir".into());
    *shell = None;
    let d = w.apply(next, NOW);
    assert!(d.work.is_empty());
    let header = last(&d, "location");
    assert_eq!(header["revision"], scope.revision);
    assert_eq!(header["segments"], json!([{"title":"~","path":"/dir"}]));
    assert_eq!(header["insertable"], false);
    let changed = w.apply(session(7, binding), NOW);
    assert_eq!(last(&changed, "location")["insertable"], true);
    assert!(changed.work.is_empty());
}

#[test]
fn row_insertion_uses_the_shells_path_rules() {
    let mut w = remote();
    command(&mut w, json!({"action":"refresh"}));
    let mut listing = remote_listing();
    listing.entries[0].name = "a\nb".into();
    listing.entries[0].path = "/dir/a\nb".into();
    let scope = w.browser.visible().unwrap();
    let d = w.apply(Input::Remote(scope, Ok(listing)), NOW);
    let row = d
        .events
        .iter()
        .find_map(|(_, v)| v["block"]["insert"].as_array())
        .unwrap();
    assert_eq!(row[0][1]["insertable"], false);
    assert_eq!(last(&d, "location")["insertable"], true);
    let tried = command(&mut w, json!({"action":"insertPath","keys":["a\nb"]}));
    assert_eq!(tried.completed, Some((1, Err("files.pathNotInsertable"))));
}

#[test]
fn inserts_are_quoted_and_only_the_host_can_supply_the_target_shell() {
    let mut w = local();
    let d = command(
        &mut w,
        json!({"action":"insertPath","keys":["log"],"shell":"cmd"}),
    );
    assert_eq!(d.completed, Some((1, Err(INVALID))));
    let d = command(&mut w, json!({"action":"insertPath","keys":["log"]}));
    let [
        Work::Native {
            pane: 7,
            id,
            action: Native::Insert(text),
            ..
        },
    ] = d.work.as_slice()
    else {
        panic!("{:?}", d.completed)
    };
    assert!(text.contains("log") && !text.contains('\n'));
    w.apply(Input::Reply(*id, Reply::Native(Ok(()))), NOW);
    assert!(w.pending.is_empty());
}

#[test]
fn a_full_command_goes_through_the_shared_worker_and_events() {
    let events = Arc::new(Events::new(Probe));
    let listener = events.clone();
    let (tx, rx) = mpsc::channel();
    let panel = Panel::spawn(app(), true, move |delivery| {
        let (work, _) = delivery.publish(&listener);
        tx.send(work).unwrap();
    })
    .unwrap();
    let receive = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(
        receive().as_slice(),
        [Job {
            work: Work::CleanAbandoned,
            receipt: None
        }]
    ));
    let send = |input| {
        panel.submit(input).unwrap();
        receive()
    };
    send(session(7, Binding::Local(local_system())));
    let open = send(Input::Show(Some(7)));
    let [
        Job {
            work: Work::Read { scope, .. },
            ..
        },
    ] = open.as_slice()
    else {
        panic!()
    };
    for update in disk::fake_list(OsStr::new("log"), 2) {
        send(Input::Local(*scope, update));
    }
    events.accept(5).unwrap();
    let mut jobs = send(Input::Command {
        id: 5,
        view: 7,
        args: json!({"op":"files","view":7,"revision":scope.revision,"action":"delete","keys":["log"]}),
    });
    let Job {
        work: Work::Mutate(_),
        receipt: Some(check),
    } = jobs.pop().unwrap()
    else {
        panic!()
    };
    check.reply(Reply::Change(Answer::Checked)).unwrap();
    let checked = receive();
    assert!(matches!(
        checked.as_slice(),
        [Job {
            work: Work::Trash { .. },
            ..
        }]
    ));
    // Dropping the native job is a lost acknowledgement. Only a disk
    // receipt can count it as a successful move.
    drop(checked);
    let mut verify = receive();
    let Job {
        work: Work::VerifyTrash { .. },
        receipt: Some(checked),
    } = verify.pop().unwrap()
    else {
        panic!()
    };
    checked
        .reply(Reply::Verified(Ok(disk::Presence::Gone)))
        .unwrap();
    assert!(receive().is_empty());
    let messages = std::iter::from_fn(|| poll(&events)).collect::<Vec<_>>();
    assert_eq!(messages.iter().filter(|e| e["id"] == 5).count(), 1);
    let results = messages
        .iter()
        .filter(|e| e["value"]["kind"] == "result")
        .collect::<Vec<_>>();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["value"]["recycled"], 1);
}

mod refresh;
mod regressions;

#[cfg(unix)]
#[test]
fn native_breadcrumbs_preserve_raw_local_components() {
    use std::os::unix::ffi::OsStrExt;
    let mut w = local();
    let d = command(&mut w, json!({"action":"navigate","path":[47,120,255]}));
    assert!(
        matches!(d.work.last(),Some(Work::Read{path:Path::Local(path),..}) if path.as_os_str().as_bytes()==[47,120,255])
    );
    for path in [json!([120, 255]), json!([47, 0])] {
        let invalid = command(&mut w, json!({"action":"navigate","path":path}));
        assert!(invalid.work.is_empty());
    }
    let mut r = remote();
    let invalid = command(&mut r, json!({"action":"navigate","path":[47,120,255]}));
    assert!(invalid.work.is_empty());
}
