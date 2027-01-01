// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Numbers of rows with the same title. No connection is made.
use super::*;
use moke_desktop::{
    control::Desktop,
    remote::Catalog,
    window::{Open, Pane, Remote, Window},
    windows::storage::Storage,
};

fn hub() -> Hub {
    Hub::new(Shared::new(Wake(0)))
}

fn titles(hub: &mut Hub) -> Vec<String> {
    hub.publish_groups();
    let shown = hub.views.iter().filter(|v| v.expires.is_none());
    shown
        .map(|v| v.last["title"].as_str().unwrap().to_owned())
        .collect()
}

fn local(hub: &mut Hub, id: u64, shell: &str, directory: &str) {
    let i = hub.fixture(id);
    let v = &mut hub.views[i];
    v.item = json!({"id":shell,"name":shell});
    v.status.directory = directory.into();
    v.phase = "ready";
}

/// Saves one host in a profile of its own and resolves it.
fn with_host(card: Value, run: impl AsyncFnOnce(&Kernel, moke_desktop::remote::Host)) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("moke-rows-{}-{own}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let profile = dir.clone();
    let desktop = Kernel(Desktop::new(Catalog::open, move || {
        let store = Storage::open_profile(&profile).ok()?;
        Some(Box::new(move |call, claim| store.answer(call, claim).reply))
    }));
    desktop.handle().block_on(async {
        desktop.port.tmux_start().await.unwrap();
        let catalog = &desktop.catalog;
        catalog.save(&card, &AtomicBool::new(false)).await.unwrap();
        let list = catalog.list().await.unwrap();
        let host = catalog.resolve(&list["hosts"][0]).await.unwrap();
        run(&desktop, host).await;
        catalog.finish().await;
    });
    drop(desktop);
    let _ = std::fs::remove_dir_all(dir);
}

async fn connected(hub: &mut Hub, id: u64, desktop: &Desktop, host: &moke_desktop::remote::Host) {
    let link = desktop.sessions.first(host.clone()).await.unwrap();
    let login = Login::new(
        desktop.port.clone(),
        host.clone(),
        id,
        desktop.catalog.clone(),
        Default::default(),
        |_, _| (),
    );
    let i = hub.fixture(id);
    let v = &mut hub.views[i];
    v.item = host.card.clone();
    if v.item["name"] == "" {
        v.item["name"] = v.item["address"].clone();
    }
    v.phase = "starting";
    v.stage = "connecting";
    v.login = Some(login);
    v.link = Some(link);
}

#[test]
fn a_restored_tab_is_numbered_the_same_before_and_after_it_connects() {
    for (name, own, title) in [
        ("Cedar", "", "Cedar"),
        ("Cedar", "Review", "Review"),
        ("", "", "192.0.2.1"),
    ] {
        let card = json!({"name":name,"address":"192.0.2.1","port":22,"user":"dev"});
        with_host(card, async |desktop, host| {
            let mut hub = hub();
            let link = desktop.sessions.first(host.clone()).await.unwrap();
            for id in 1..=3 {
                let i = hub.fixture(id);
                let v = &mut hub.views[i];
                v.item = host.card.clone();
                v.custom = own.into();
                v.phase = "failed";
                v.stage = "disconnected";
                v.restore = Some(Pane {
                    open: Open::Host(Remote::capture(&link)),
                    title: own.into(),
                    dir: String::new(),
                });
            }
            let want = [
                title.to_owned(),
                format!("{title} (2)"),
                format!("{title} (3)"),
            ];
            assert_eq!(titles(&mut hub), want, "restored");
            for id in [2, 1, 3] {
                connected(&mut hub, id, desktop, &host).await;
                assert_eq!(titles(&mut hub), want, "{id} connected");
            }
        });
    }
}

#[test]
fn a_restored_tab_is_titled_by_its_remote_session_before_it_connects() {
    for (name, title) in [("tools", "tools"), ("", "Cedar")] {
        let remote = json!({"mode":"attached","route":"a".repeat(64),"targetKey":"key","jumpKey":null,
            "id":"$4","name":name,"created":10,"server":{"pid":40,"started":10,"path":"/tmp/server",
            "boot":"00000000-0000-0000-0000-000000000001","ticks":17,"device":3,"inode":4}});
        let open = json!({"host":{"source":"saved","id":"a"},"remote":remote});
        let raw = json!({"v":1,"active":0,"tabs":[{"pinned":false,"focus":0,"zoom":null,
            "root":{"pane":{"title":"","dir":"","open":open}}}]});
        let mut saved = Window::decode(raw.to_string().as_bytes()).unwrap();
        let mut hub = hub();
        let i = hub.fixture(1);
        let v = &mut hub.views[i];
        v.item = json!({"source":"saved","id":"a","name":"Cedar","address":"192.0.2.1"});
        v.phase = "failed";
        v.stage = "disconnected";
        v.restore = saved.tabs.pop();
        assert_eq!(titles(&mut hub), [title]);
    }
}

#[test]
fn deleting_a_host_keeps_its_last_name_and_session_titles() {
    let card = json!({"name":"Cedar","address":"192.0.2.1","user":"dev"});
    with_host(card, async |desktop, host| {
        let catalog = &desktop.catalog;
        let mut hub = hub();
        connected(&mut hub, 1, desktop, &host).await;
        connected(&mut hub, 2, desktop, &host).await;
        hub.views[1].custom = "Review".into();
        let id = &host.target.host.id;
        hub.directory = catalog.directory().borrow().clone();
        assert_eq!(titles(&mut hub), ["Cedar", "Review"]);

        let cancel = AtomicBool::new(false);
        let rename = json!({"id":id,"source":"saved","revision":host.card["revision"],
            "name":"Oak","address":"192.0.2.1","user":"dev"});
        let renamed = catalog.save(&rename, &cancel).await.unwrap();
        hub.directory = catalog.directory().borrow().clone();
        assert_eq!(titles(&mut hub), ["Oak", "Review"]);
        catalog.delete(&renamed, &cancel).await.unwrap();
        hub.directory = catalog.directory().borrow().clone();
        assert_eq!(titles(&mut hub), ["Oak", "Review"]);
        assert_eq!(hub.sections.name(id), Some("Oak"));
        assert!(hub.directory.changed(&host));
    });
}

#[test]
fn choosing_a_remote_session_takes_no_number_from_the_other_rows() {
    let card = json!({"name":"Cedar","address":"192.0.2.1","port":22,"user":"dev","tmux":true});
    with_host(card, async |desktop, host| {
        let mut hub = hub();
        connected(&mut hub, 1, desktop, &host).await;
        let mut plain = host.clone();
        plain.card["tmux"] = false.into();
        connected(&mut hub, 2, desktop, &plain).await;
        connected(&mut hub, 3, desktop, &plain).await;
        hub.views[0].stage = "selecting";
        hub.views[0].phase = "ready";
        assert_eq!(titles(&mut hub)[1..], ["Cedar", "Cedar (2)"]);
        assert_eq!(hub.views[0].destination, "pending");
    });
}

#[test]
fn a_connecting_tab_keeps_its_previous_number() {
    let card = json!({"name":"Cedar","address":"192.0.2.1","user":"dev","tmux":true});
    with_host(card, async |desktop, host| {
        let mut hub = hub();
        let mut shell = host.clone();
        shell.card["tmux"] = false.into();
        for id in 1..=3 {
            connected(&mut hub, id, desktop, &shell).await;
        }
        assert_eq!(titles(&mut hub), ["Cedar", "Cedar (2)", "Cedar (3)"]);
        connected(&mut hub, 2, desktop, &host).await;
        assert_eq!(titles(&mut hub)[1], "Cedar (2)");
        assert_eq!(hub.views[1].destination, "pending");
        connected(&mut hub, 4, desktop, &shell).await;
        assert_eq!(titles(&mut hub)[3], "Cedar (4)");
        connected(&mut hub, 2, desktop, &shell).await;
        assert_eq!(titles(&mut hub)[1], "Cedar (2)");
    });
}

#[test]
fn a_pending_row_tracks_edits_and_releases_its_number_on_selection() {
    let card = json!({"name":"Cedar","address":"192.0.2.1","user":"dev","tmux":true});
    with_host(card, async |desktop, host| {
        let mut hub = hub();
        let mut plain = host.clone();
        plain.card["tmux"] = false.into();
        for id in 1..=3 {
            connected(&mut hub, id, desktop, &plain).await;
        }
        assert_eq!(titles(&mut hub), ["Cedar", "Cedar (2)", "Cedar (3)"]);
        connected(&mut hub, 2, desktop, &host).await;
        hub.views[1].custom = "deploy".into();
        assert_eq!(titles(&mut hub)[1], "deploy");
        hub.views[1].custom.clear();
        assert_eq!(titles(&mut hub)[1], "Cedar (2)");
        hub.views[1].stage = "selecting";
        hub.views[1].phase = "ready";
        connected(&mut hub, 4, desktop, &plain).await;
        assert_eq!(titles(&mut hub)[3], "Cedar (2)");
        assert_eq!(hub.views[1].last["title"], "Cedar");
    });
}

#[test]
fn undoing_a_close_brings_the_number_back() {
    let mut hub = hub();
    for id in 1..=3 {
        local(&mut hub, id, "pwsh", r"C:\work\api");
    }
    assert_eq!(titles(&mut hub), ["api", "api (2)", "api (3)"]);
    hub.change(
        Change::Close {
            view: 2,
            keep: true,
        },
        &Value::Null,
    )
    .unwrap();
    hub.views[1].expires = Some(Instant::now() + Duration::from_secs(5));
    assert_eq!(titles(&mut hub), ["api", "api (3)"]);
    local(&mut hub, 4, "pwsh", r"C:\work\api");
    assert_eq!(titles(&mut hub), ["api", "api (3)", "api (4)"]);
    hub.change(Change::Reopen(2), &Value::Null).unwrap();
    hub.views[1].expires = None;
    hub.views[1].last = Value::Null;
    assert_eq!(titles(&mut hub), ["api", "api (2)", "api (3)", "api (4)"]);
    // Only a session that is gone frees its number.
    hub.depart(1);
    hub.publish_groups();
    local(&mut hub, 5, "pwsh", r"C:\work\api");
    hub.publish_groups();
    assert_eq!(hub.views[4].last["title"], "api (2)");
}

#[test]
fn local_shells_in_the_same_directory_are_numbered_together() {
    let mut hub = hub();
    local(&mut hub, 1, "pwsh", r"C:\work\api");
    local(&mut hub, 2, "gitBash", r"D:\api");
    assert_eq!(titles(&mut hub), ["api", "api (2)"]);
}

#[test]
fn a_connection_waits_until_the_look_of_the_window_is_known() {
    let kernel = Kernel::new();
    let mut hub = hub();
    let shared = hub.shared.clone();
    let flag = shared.events.accept(1).unwrap();
    let i = hub.ensure(1);
    hub.views[i].opening = Some((1, flag));
    let start = Start {
        retry: Default::default(),
        view: 1,
        id: 1,
        result: Err("missing"),
    };
    assert!(hub.starts.send(start).is_ok());
    let (tx, rx) = mpsc::unbounded_channel();
    let answered = async |id: u64| {
        loop {
            let events = crate::tests::drain(&shared.events);
            if let Some(answer) = events.iter().find(|e| e["id"].is_u64()) {
                break assert_eq!(answer["id"], id);
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let drive = async {
        // Everything else is served in the meantime.
        for id in 2..30 {
            let flag = shared.events.accept(id).unwrap();
            let ask = Message::Command(0, id, Op::Info, flag, json!({}));
            assert!(tx.send(ask).is_ok());
            answered(id).await;
        }
        assert!(tx.send(Message::Appearance(Look::Light)).is_ok());
        answered(1).await;
        assert!(tx.send(Message::Shutdown).is_ok());
    };
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(hub.run(&kernel, rx), drive)
        })
        .await
        .unwrap()
    });
}

/// What an attempt found out goes with it. One that never began has only its reason to tell.
#[test]
fn a_session_that_is_not_tried_again_says_only_why() {
    let refusing = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = refusing.local_addr().unwrap().port();
    drop(refusing);
    let card = json!({"address":"127.0.0.1","port":port,"user":"dev","tmux":false});
    with_host(card, async |kernel, host| {
        let mut hub = hub();
        let shared = hub.shared.clone();
        let (tx, rx) = mpsc::unbounded_channel();
        let ask = |id: u64, op, args| {
            let flag = shared.events.accept(id).unwrap();
            assert!(tx.send(Message::Command(1, id, op, flag, args)).is_ok());
        };
        // The answer, and what is told of the session after it.
        let answered = async |id: u64| {
            let mut answer = None;
            loop {
                for mut event in crate::tests::drain(&shared.events) {
                    if event["id"] == id {
                        answer = Some(event["code"].take());
                    } else if event["event"] == "session"
                        && event["value"]["phase"] == "failed"
                        && let Some(answer) = answer.take()
                    {
                        return (answer, event["value"].take());
                    }
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        let drive = async {
            assert!(tx.send(Message::Appearance(Look::Light)).is_ok());
            ask(1, Op::Open, json!({"host":host.card.clone()}));
            let (code, first) = answered(1).await;
            assert_eq!(code, "hostRefused");
            assert!(first["failureDetail"].is_string(), "{first}");
            let flag = AtomicBool::new(false);
            kernel.catalog.delete(&host.card, &flag).await.unwrap();
            ask(2, Op::Restart, json!({}));
            let (code, told) = answered(2).await;
            assert_eq!(
                (&code, &told["reason"], &told["attempt"]),
                (&json!("missing"), &json!("missing"), &first["attempt"])
            );
            assert!(told["failureDetail"].is_null(), "{told}");
            assert!(tx.send(Message::Shutdown).is_ok());
        };
        tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(hub.run(kernel, rx), drive)
        })
        .await
        .unwrap();
    });
}

#[test]
fn remote_uploads_discard_queued_return() {
    use crate::{
        attachment::Attachment,
        image::Image,
        worker::tests::{FILES, shown},
    };
    use moke_desktop::transfer::Delivery;

    let kernel = Kernel::new();
    let card = json!({"address":"example.org","user":"dev","tmux":false});
    with_host(card, async |desktop, host| {
        tokio::time::timeout(Duration::from_secs(15), async {
            // A console session identifies a Windows server and refuses uploads.
            let mut view =
                shown(async |size| Shell::sample(&kernel, 1, size, b"ready".to_vec()).await).await;
            view.shell.as_mut().unwrap().local = None;
            view.stage = "ready";
            view.login = Some(Login::new(
                desktop.port.clone(),
                host,
                1,
                desktop.catalog.clone(),
                Default::default(),
                |_, _| (),
            ));
            for attachment in [
                Attachment::Files(vec![
                    std::env::current_exe().unwrap().to_str().unwrap().into(),
                ]),
                Attachment::Image(Image::Png(vec![1])),
            ] {
                view.uploads = Some(Uploads::new(&kernel, Arc::new(|_| {})));
                FILES.set(Some(attachment));
                view.start_transfer(Action::Paste(1), 0, Default::default())
                    .await
                    .unwrap();
                let enter = Key {
                    message: 0x100,
                    vk: 13,
                    scan_flags: 1,
                    modifiers: 0,
                };
                let stroke = input::Keys::default().claim(enter, false).unwrap();
                let enter = Message::Key(stroke, view.shared.input_epoch.stamp());
                view.action(&kernel, enter).await.unwrap();
                assert_eq!(view.early.len(), 1);
                let result = transfer::next(&mut view.transfer).await;
                assert_eq!(result, Ok(Delivery::Upload));
                view.finish_input(End::Complete(result)).await;
                assert!(view.early.is_empty());
                view.uploads.take().unwrap().stop();
            }
            view.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn a_remote_pane_change_keeps_the_copy_of_the_old_selection() {
    use crate::worker::tests::{begin_copy, finish_copy, shown};
    let card = json!({"address":"example.org","user":"dev","tmux":true});
    with_host(card, async |kernel, host| {
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            let mut v =
                shown(async |size| Shell::sample(kernel, 1, size, b"ready".to_vec()).await).await;
            let link = kernel.sessions.first(host).await.unwrap();
            let sample = link.pane_sample();
            assert!(link.enabled);
            v.link = Some(link);
            v.shell
                .as_mut()
                .unwrap()
                .bind_pane(sample + 1)
                .await
                .unwrap();
            begin_copy(&mut v).await;
            v.sync_pane().await;
            assert_eq!(v.pane_sample(), sample);
            finish_copy(&mut v).await;
            v.close(kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
#[cfg(debug_assertions)]
#[ignore = "requires an isolated MOKE_TEST_HOME"]
fn a_failed_lookup_only_returns_space_if_the_open_reserved_it() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        let mut hub = hub();
        local(&mut hub, 1, "cmd", "");
        hub.publish_groups();
        for view in [2, 3] {
            let mut args = json!({"after":1,"host":{"source":"saved","id":"absent"}});
            if view == 3 {
                args["split"] = json!({
                    "revision":1,"target":1,"side":"bottom","bounds":[0,0,1600,900],
                    "chrome":[28,20],"cell":[8,18],"scale":1
                });
            }
            let cancel = hub.shared.events.accept(view).unwrap();
            hub.request(
                &kernel,
                Job {
                    id: view,
                    view,
                    op: Op::Open,
                    args,
                    cancel,
                },
            )
            .await
            .unwrap();
            hub.publish_groups();
            assert_eq!(hub.workspace.tree.tab(view).is_some(), view == 3);
            let start = tokio::time::timeout(Duration::from_secs(6), hub.started.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(start.result.is_err());
            hub.start_ssh(&kernel, start).await;
            hub.settle(&kernel, true).await;
            assert_eq!(hub.workspace.tree.tabs()[0].panes(), [1]);
            assert_eq!(hub.workspace.selected, Some(1));
            assert_eq!(hub.workspace.tree.revision(), if view == 3 { 3 } else { 1 });
            assert!(hub.index(view).is_none());
        }
        hub.close(&kernel).await;
    });
}

#[test]
fn a_pending_login_keeps_its_destination_and_allows_undo_of_its_neighbor() {
    with_host(
        json!({"name":"Cedar","address":std::net::Ipv4Addr::LOCALHOST.to_string(),"user":"dev"}),
        async |kernel, host| {
            let mut hub = hub();
            local(&mut hub, 1, "cmd", "");
            connected(&mut hub, 2, kernel, &host).await;
            hub.views[1].opening = Some((0, Default::default()));
            hub.publish_groups();
            let saved = hub.snapshot().unwrap();
            let job = |op| Job {
                op,
                id: 1,
                view: 1,
                args: json!({"requireUndo":true}),
                cancel: Default::default(),
            };
            let result = hub.command(kernel, job(Op::Close)).await;
            assert_eq!(
                (
                    saved.tabs.len(),
                    saved.active,
                    result.as_ref().err().copied()
                ),
                (2, 1, None)
            );
            assert!(matches!(saved.tabs[1].open, Open::Host(_)));
            let closed = result.unwrap().unwrap();
            assert_eq!(closed["undo"], true);
            hub.command(kernel, job(Op::Undo)).await.unwrap();
            assert_eq!(hub.workspace.selected, Some(1));
        },
    );
}

#[test]
fn a_late_default_lookup_and_a_cancellation_leave_the_selected_row_alone() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        let mut hub = hub();
        local(&mut hub, 1, "cmd", "");
        local(&mut hub, 2, "cmd", "");
        hub.current = 2;
        let i = hub.ensure(3);
        hub.high = 3;
        hub.views[i].item = json!({"source":"saved","id":"missing","default":{"host":"missing"}});
        hub.views[i].opening = Some((0, Default::default()));
        hub.start_ssh(
            &kernel,
            Start {
                view: 3,
                id: 0,
                result: Err("missing"),
                retry: Default::default(),
            },
        )
        .await;
        hub.publish_groups();
        assert_eq!(hub.workspace.selected, Some(2));
        let i = hub.fixture(4);
        hub.views[i].phase = "starting";
        hub.views[i].opening = Some((0, Arc::new(AtomicBool::new(true))));
        // Put the cancellation in a clean frame, with nothing else to publish.
        for v in &mut hub.views {
            v.status.changed = false;
        }
        hub.publish_groups();
        hub.settle(&kernel, false).await;
        assert!(hub.index(4).is_none());
        assert_eq!(hub.sections.last()[0]["views"], json!([1, 2]));
        assert_eq!(hub.workspace.delivered, Some(hub.workspace.tree.revision()));
        hub.close(&kernel).await;
    });
}
