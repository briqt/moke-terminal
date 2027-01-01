// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Stop at each side of a refresh. The worker has requested the next
//! directory, but the shell still displays the previous rows.
use super::*;

fn finish(w: &mut Window, mut next: page::Listing) -> Delivery {
    let folder = page::Entry {
        name: "folder".into(),
        path: "/dir/folder".into(),
        is_dir: true,
        mode: Some(0o040755),
        ..next.entries[0].clone()
    };
    next.entries.push(folder);
    w.apply(Input::Remote(w.browser.visible().unwrap(), Ok(next)), LATER)
}

fn ready() -> Window {
    let mut w = remote();
    command(&mut w, json!({"action":"refresh"}));
    finish(&mut w, remote_listing());
    w
}

fn rejected(d: &Delivery, code: &str) {
    assert_eq!(d.completed, Some((1, Err(code))));
    assert_eq!(last(d, "notice")["reason"]["code"], code);
    assert!(d.work.is_empty());
}

#[test]
fn stale_view_state_during_navigation_is_silent_but_an_action_still_explains_the_refusal() {
    let mut w = ready();
    let revision = w.browser.displayed(7).unwrap().revision;
    let pending = command(&mut w, json!({"action":"enter","key":"folder"}));
    assert!(matches!(pending.work.last(), Some(Work::Read { .. })));
    for mut args in [
        json!({"action":"select","keys":["log"],"selected":true}),
        json!({"action":"selectAll","count":2,"selected":true,"hidden":false,"filter":""}),
        json!({"action":"anchor","key":"log","offset":1}),
        json!({"action":"interaction","reason":"menu","active":true}),
    ] {
        args["revision"] = json!(revision);
        let d = command(&mut w, args);
        assert_eq!(d.completed, Some((1, Err(STALE))));
        assert!(d.events.is_empty() && d.work.is_empty());
    }
    rejected(
        &command(
            &mut w,
            json!({"action":"delete","keys":["log"],"revision":revision}),
        ),
        STALE,
    );
}

#[test]
fn bulk_selection_is_bound_to_the_complete_view_and_copy_uses_display_order() {
    let mut w = ready();
    let all = |count, selected| json!({"action":"selectAll","count":count,"selected":selected,"hidden":false,"filter":""});
    let copy = |count| json!({"action":"copySelection","count":count});
    assert_eq!(
        command(&mut w, all(1, true)).completed,
        Some((1, Err(STALE)))
    );
    let mut filtered = all(2, true);
    filtered["filter"] = "log".into();
    assert_eq!(command(&mut w, filtered).completed, Some((1, Err(STALE))));
    assert_eq!(
        last(&command(&mut w, all(2, true)), "rows")["block"]["all"],
        true
    );
    rejected(&command(&mut w, copy(1)), "files.itemChanged");
    let d = command(&mut w, copy(2));
    assert!(
        matches!(d.work.last(),Some(Work::Native { action:Native::Copy(text),.. }) if text=="/dir/folder\n/dir/log")
    );
    command(&mut w, all(2, false));
    rejected(&command(&mut w, copy(0)), "files.itemChanged");
}

#[test]
fn a_click_on_unchanged_rows_survives_both_sides_of_a_refresh() {
    for delivered in [false, true] {
        for mut args in [
            json!({"action":"enter","key":"folder"}),
            json!({"action":"preview","key":"log"}),
            json!({"action":"copyPath","keys":["log"]}),
            json!({"action":"import"}),
            json!({"action":"create","folder":true}),
            json!({"action":"rename","key":"log"}),
            json!({"action":"delete","keys":["log"]}),
            json!({"action":"open","key":"log"}),
            json!({"action":"download","keys":["log"],"choose":true}),
        ] {
            let mut w = ready();
            let shown = w.browser.visible().unwrap();
            args["revision"] = shown.revision.into();
            let pending = command(&mut w, json!({"action":"refresh"}));
            let current = w.browser.visible().unwrap();
            assert!(current.revision > shown.revision);
            assert_eq!(last(&pending, "location")["revision"], shown.revision);
            assert_eq!(last(&pending, "location")["writable"], true);
            if delivered {
                let mut updated = remote_listing();
                updated.entries[0].mtime += 1;
                updated.entries[0].size += 1;
                let d = finish(&mut w, updated);
                assert_eq!(last(&d, "end")["revision"], current.revision);
            }
            let d = command(&mut w, args.clone());
            assert_eq!(
                d.completed,
                Some((1, Ok(()))),
                "{args} delivered={delivered}"
            );
            match args["action"].as_str().unwrap() {
                "enter" => assert!(
                    matches!(d.work.last(),Some(Work::Read{path:Path::Remote(p),..}) if p=="/dir/folder")
                ),
                "preview" => assert!(matches!(d.work.last(), Some(Work::Preview { .. }))),
                "copyPath" => assert!(matches!(
                    d.work.last(),
                    Some(Work::Native {
                        action: Native::Copy(_),
                        ..
                    })
                )),
                "import" => assert!(matches!(
                    d.work.last(),
                    Some(Work::Native {
                        action: Native::ChooseSources,
                        ..
                    })
                )),
                "download" => assert!(matches!(
                    d.work.last(),
                    Some(Work::Native {
                        action: Native::SaveAs(_),
                        ..
                    })
                )),
                "open" => assert!(matches!(d.work.last(), Some(Work::Export { .. }))),
                "create" | "rename" => {
                    assert!(last(&d, "edit")["field"].is_object());
                    let submit = command(
                        &mut w,
                        json!({"action":"submit","text":"new","revision":shown.revision}),
                    );
                    assert!(matches!(submit.work.last(), Some(Work::Mutate(_))));
                }
                "delete" => assert!(last(&d, "ask")["request"].is_u64()),
                _ => unreachable!(),
            }
        }
    }
}

fn local_rows(w: &mut Window, log: Option<u128>) {
    let scope = w.browser.visible().unwrap();
    let mut rows = disk::fake_list(OsStr::new("other"), 11);
    if let Some(number) = log {
        rows.splice(
            3..3,
            disk::fake_list(OsStr::new("log"), number)
                .into_iter()
                .skip(1)
                .take(2),
        );
    }
    for update in rows {
        w.apply(Input::Local(scope, update), LATER);
    }
}

#[test]
fn old_rows_never_gain_the_replacement_number_or_target_another_file() {
    for missing in [false, true] {
        let mut w = local();
        command(&mut w, json!({"action":"refresh"}));
        local_rows(&mut w, Some(2));
        let old = w.browser.visible().unwrap().revision;
        let refresh = command(&mut w, json!({"action":"refresh"}));
        assert_eq!(last(&refresh, "location")["revision"], old);
        let replay = command(&mut w, json!({"action":"show"}));
        for (_, e) in &replay.events {
            if e.get("revision").is_some() {
                assert_eq!(e["revision"], old)
            }
        }
        let next = w.browser.visible().unwrap().revision;
        rejected(
            &command(
                &mut w,
                json!({"action":"delete","revision":next,"keys":["log"]}),
            ),
            STALE,
        );
        local_rows(&mut w, (!missing).then_some(3));
        command(&mut w, json!({"action":"refresh"}));
        local_rows(&mut w, Some(2));
        for cmd in [
            json!({"action":"delete","keys":["other","log"],"revision":old}),
            json!({"action":"rename","key":"log","revision":old}),
        ] {
            rejected(&command(&mut w, cmd), "files.itemChanged");
        }
        let drop = w.apply(
            Input::Drop {
                scope: Scope {
                    pane: 7,
                    revision: old,
                },
                into: Some(OsStr::new("log").into()),
                sources: vec![],
            },
            LATER,
        );
        assert_eq!(last(&drop, "notice")["reason"]["code"], "files.itemChanged");
        let read = command(
            &mut w,
            json!({"action":"preview","key":"log","revision":old}),
        );
        if missing {
            rejected(&read, "files.itemChanged");
        } else {
            assert!(matches!(read.work.last(), Some(Work::Preview { .. })));
        }
    }
}

#[test]
fn a_replaced_file_can_still_be_read_by_name_but_cannot_be_mutated() {
    for action in ["preview", "copyPath", "open", "reveal", "delete", "rename"] {
        let mut w = local();
        let revision = w.browser.visible().unwrap().revision;
        command(&mut w, json!({"action":"refresh"}));
        listing(&mut w, 3);
        let args = if matches!(action, "copyPath" | "delete") {
            json!({"action":action,"keys":["log"],"revision":revision})
        } else {
            json!({"action":action,"key":"log","revision":revision})
        };
        let d = command(&mut w, args);
        if matches!(action, "delete" | "rename") {
            rejected(&d, "files.itemChanged");
        } else {
            assert_eq!(d.completed, Some((1, Ok(()))));
            assert!(!d.work.is_empty());
        }
    }
}

#[test]
fn navigation_follow_reconnection_and_backtracking_end_the_old_directory() {
    for action in ["navigate", "follow", "reconnect", "failed"] {
        let mut w = ready();
        let old = w.browser.visible().unwrap().revision;
        let stale = json!({"action":"import","revision":old});
        match action {
            "follow" => {
                let binding = w.browser.binding(7).unwrap().clone();
                w.apply(
                    Input::Terminal {
                        pane: 7,
                        binding,
                        path: Some(Path::Remote("/new".into())),
                    },
                    LATER,
                );
            }
            "reconnect" => {
                w.apply(
                    session(
                        7,
                        Binding::Remote {
                            host: "server".into(),
                            link: Link::Ready(OperationId {
                                instance: 1,
                                serial: 7,
                            }),
                        },
                    ),
                    LATER,
                );
            }
            _ => {
                command(&mut w, json!({"action":"navigate","path":"/new"}));
            }
        }
        rejected(&command(&mut w, stale.clone()), STALE);
        if action == "failed" {
            let scope = w.browser.visible().unwrap();
            let d = w.apply(Input::FailedRead(scope, "files.folderMissing"), LATER);
            assert_eq!(last(&d, "navigationError")["revision"], scope.revision);
        } else {
            let mut next = remote_listing();
            if action != "reconnect" {
                next.directory.path = "/new".into();
            }
            finish(&mut w, next);
        }
        rejected(&command(&mut w, stale), STALE);
        rejected(
            &command(
                &mut w,
                json!({"action":"delete","keys":["log"],"revision":old}),
            ),
            STALE,
        );
    }
}

#[test]
fn menu_and_drag_can_end_after_leaving_the_original_directory() {
    for reason in ["menu", "drag"] {
        let mut w = ready();
        let old = w.browser.visible().unwrap().revision;
        command(
            &mut w,
            json!({"action":"interaction","reason":reason,"active":true}),
        );
        command(&mut w, json!({"action":"navigate","path":"/new"}));
        let mut next = remote_listing();
        next.directory.path = "/new".into();
        finish(&mut w, next);
        let end = command(
            &mut w,
            json!({"action":"interaction","reason":reason,"active":false,"revision":old}),
        );
        assert_eq!(end.completed, Some((1, Ok(()))));
        assert!(matches!(
            command(&mut w, json!({"action":"follow"})).work.last(),
            Some(Work::Read { .. })
        ));
    }
}

#[test]
fn a_type_change_breaks_read_history_and_missing_rows_cannot_shift_the_anchor() {
    let mut w = ready();
    let old = w.browser.visible().unwrap().revision;
    command(&mut w, json!({"action":"anchor","key":"folder","offset":2}));
    command(&mut w, json!({"action":"refresh"}));
    let mut next = remote_listing();
    next.entries[0].is_dir = true;
    finish(&mut w, next);
    rejected(
        &command(&mut w, json!({"action":"enter","revision":old,"key":"log"})),
        "files.itemChanged",
    );
    for args in [
        json!({"action":"select","revision":old,"keys":["missing","folder"],"selected":true}),
        json!({"action":"anchor","revision":old,"key":"missing","offset":10}),
    ] {
        assert_eq!(command(&mut w, args).completed, Some((1, Ok(()))));
    }
    let rows = w.browser.listing(w.browser.visible().unwrap()).unwrap();
    assert_eq!(rows.selection().len(), 1);
    assert_eq!(rows.anchor().unwrap().offset, 2);
}

fn leaving(state: &str) -> Window {
    let mut w = ready();
    if state == "slow" {
        command(&mut w, json!({"action":"navigate","path":"/slow/next"}));
    } else {
        for _ in 0..if state == "gone" { 3 } else { 1 } {
            if state == "gone" {
                command(&mut w, json!({"action":"refresh"}));
            } else {
                w.apply(
                    session(
                        7,
                        Binding::Remote {
                            host: "server".into(),
                            link: Link::Ready(OperationId {
                                instance: 1,
                                serial: 7,
                            }),
                        },
                    ),
                    LATER,
                );
            }
            let scope = w.browser.visible().unwrap();
            let d = w.apply(Input::FailedRead(scope, "files.folderMissing"), LATER);
            assert_eq!(
                last(&d, "location")["revision"],
                w.browser.displayed(7).unwrap().revision
            );
            assert_eq!(last(&d, "location")["writable"], false);
        }
    }
    w
}

#[test]
fn a_slow_or_missing_folder_never_traps_navigation() {
    for state in ["slow", "gone", "reconnected"] {
        for action in ["home", "navigate", "parent", "refresh", "follow"] {
            let mut w = leaving(state);
            let mut args = json!({"action":action});
            if action == "navigate" {
                args["path"] = "/other".into();
            }
            if action != "parent" {
                args["revision"] = 0.into();
            }
            let d = command(&mut w, args);
            assert_eq!(d.completed, Some((1, Ok(()))), "{state} {action}");
            let Some(Work::Read { path, .. }) = d.work.last() else {
                panic!("{state} {action}")
            };
            if action == "parent" {
                assert_eq!(path, &Path::Remote("/".into()));
            }
            if state == "slow" && action == "refresh" {
                assert_eq!(path, &Path::Remote("/slow/next".into()));
            }
        }
    }
    let mut w = local();
    command(&mut w, json!({"action":"home"}));
    assert!(matches!(
        command(&mut w, json!({"action":"roots","revision":0}))
            .work
            .last(),
        Some(Work::Read {
            path: Path::Roots,
            ..
        })
    ));
}

#[test]
fn a_failed_read_leaves_the_displayed_rows_readable_but_cannot_authorize_changes() {
    for state in ["gone", "reconnected"] {
        let mut w = leaving(state);
        rejected(
            &command(&mut w, json!({"action":"delete","keys":["log"]})),
            STALE,
        );
        assert!(matches!(
            command(&mut w, json!({"action":"preview","key":"log"}))
                .work
                .last(),
            Some(Work::Preview { .. })
        ));
        let mut w = leaving(state);
        assert!(
            matches!(command(&mut w,json!({"action":"enter","key":"folder"})).work.last(),Some(Work::Read{path:Path::Remote(p),..}) if p=="/dir/folder")
        );
    }
}
