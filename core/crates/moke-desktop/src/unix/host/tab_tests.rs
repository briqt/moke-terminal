// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::super::choices::tests::{alone, answer, command, open, remote};
use super::*;

fn split(revision: u64, target: u64) -> Value {
    json!({"revision":revision,"target":target,"side":"right","bounds":[0,0,1600,900],
               "scale":1.0,"cell":[8,16],"chrome":[0,4]})
}

#[test]
fn a_split_has_a_size_before_launch_and_cancel_retires_its_binding() {
    alone(async |w| {
        open(w, 1).await;
        let focus = Focus {
            view: 2,
            binding: 2,
            ..Focus::default()
        };
        w.show(focus, INITIAL_SIZE).await;
        w.select(focus).await;
        assert_eq!(w.layout.selected, Some(1));
        let start = command(w.shared, 1, Op::Open, 2, json!({"split":split(1,1)}));
        let cancel = start.cancel.clone();
        w.begin(start).await.unwrap();
        w.arrange();
        let size = w.starting[&2].size;
        assert_eq!(
            (size.cols, size.rows, size.cell_width, size.cell_height),
            (99, 56, 8, 16)
        );
        assert_eq!(w.surface(2).unwrap().size.cols, size.cols);
        assert_eq!(w.layout.selected, Some(2));
        cancel.store(true, Ordering::Release);
        w.give_up().await;
        w.assert_members();
        assert!(w.surface(2).is_none());
        assert_eq!(w.current.view, 0);
        assert_eq!(w.layout.selected, Some(1));
        assert_eq!(w.workspace.revision(), 3);
        assert_eq!(answer(w.shared, 1).unwrap()["status"], "cancelled");

        let stale = command(w.shared, 2, Op::Open, 3, json!({"split":split(1,1)}));
        w.begin(stale).await.unwrap();
        let reply = answer(w.shared, 2).unwrap();
        assert_eq!(reply["code"], "stale");
        assert_eq!(reply["revision"], 3);
        assert!(w.starting.is_empty());
        let failed = command(w.shared, 3, Op::Open, 4, json!({"split":split(3,1)}));
        w.begin(failed).await.unwrap();
        w.found(4, 3, Err("missing")).await;
        w.arrange();
        assert!(w.failed.contains_key(&4));
        assert_eq!(w.workspace.tabs()[0].panes(), [1, 4]);
        w.remove(4, "closed").await;
        w.show(focus, INITIAL_SIZE).await;
        w.select(focus).await;
        assert_eq!(w.current.view, 0);
        assert_eq!(w.layout.selected, Some(1));
    });
}

#[test]
fn only_an_admitted_close_can_hide_a_session_and_only_a_visible_pane_can_take_focus() {
    alone(async |w| {
        open(w, 1).await;
        open(w, 2).await;
        let close = |id| command(w.shared, id, Op::Close, 2, json!({"requireUndo":true}));
        let attempt = w.panes[&2].attempt;
        // Without a complete sidebar the workspace cannot choose a neighbor.
        assert_eq!(w.close_tab(close(1)).await.err(), Some("missing"));
        assert_eq!(w.panes[&2].attempt, attempt);
        assert!(w.hidden.is_empty());
        assert_eq!(w.workspace.revision(), 2);
        w.arrange();
        let mut place = split(2, 1);
        place["kind"] = "move".into();
        place["view"] = 2.into();
        w.handle(Work::Command(command(w.shared, 2, Op::Layout, 2, place)))
            .await;
        assert_eq!(answer(w.shared, 2).unwrap()["status"], "ok");
        assert_eq!(w.workspace.tabs()[0].panes(), [1, 2]);
        let focus = Focus {
            view: 1,
            binding: 1,
            ..Focus::default()
        };
        w.show(focus, INITIAL_SIZE).await;
        w.select(focus).await;
        w.withdraw(focus).await;
        assert_eq!(w.layout.selected, Some(1));
        assert_eq!(w.current.view, 0);
        w.show(focus, INITIAL_SIZE).await;
        w.select(focus).await;
        let zoom = json!({"revision":3,"kind":"zoom","view":2,"enabled":true});
        w.handle(Work::Command(command(w.shared, 3, Op::Layout, 2, zoom)))
            .await;
        w.show(focus, INITIAL_SIZE).await;
        w.select(focus).await;
        assert_eq!(w.layout.selected, Some(2));
        assert_eq!(w.current.view, 0);
        w.arrange();
        w.close_tab(close(4)).await.unwrap();
        assert_eq!(w.layout.selected, Some(1));
        w.arrange();
        w.undo_close(2).unwrap();
        assert_eq!(w.layout.selected, Some(2));
        assert_eq!(w.workspace.tabs()[0].zoomed(), Some(2));
        assert_eq!(w.panes[&2].attempt, attempt);
        w.assert_members();
    });
}

#[test]
fn duplicate_picker_and_batched_exits_publish_only_the_latest_trees() {
    alone(async |w| {
        w.arrange();
        assert_eq!(w.delivered, None);
        open(w, 1).await;
        let link = remote(w, 1).await;
        let host = w.panes[&1].remote.as_ref().unwrap().0.host.clone();
        w.arrange();
        let first = command(
            w.shared,
            1,
            Op::Open,
            2,
            json!({"host":host.card,"split":split(1,1)}),
        );
        w.begin(first).await.unwrap();
        w.arrange();
        w.found(2, 1, Ok(open::Found::Host(Box::new(host)))).await;
        assert_eq!(answer(w.shared, 1).unwrap()["data"]["view"], 1);
        assert_eq!(w.layout.selected, Some(1));
        assert!(link.pending());
        w.arrange();
        for id in 3..=5 {
            open(w, id).await;
            w.arrange();
        }
        w.close_tab(command(w.shared, 2, Op::Close, 4, json!({})))
            .await
            .unwrap();
        w.arrange();
        let rev = w.workspace.revision();
        for id in [5, 4, 3] {
            w.remove(id, "ROUTE_CHANGED").await;
            w.assert_members();
        }
        assert_eq!(w.workspace.revision(), rev + 2);
        assert_eq!(w.layout.selected, Some(1));
        assert_eq!(w.undo_close(4).err(), Some("expired"));
        w.arrange();
        let mut names = Vec::new();
        let (mut bytes, mut n) = ([0; 16384], 0);
        while w.shared.events.poll(&mut bytes, &mut n) == OK {
            let e: Value = serde_json::from_slice(&bytes[..n]).unwrap();
            match e["event"].as_str() {
                Some("tabs") => {
                    assert_eq!(e["value"]["revision"], rev + 2);
                    assert_eq!(e["value"]["tabs"][0]["root"]["pane"], 1);
                    names.push("tabs");
                }
                Some("sections") => names.push("sections"),
                _ => (),
            }
        }
        assert_eq!(names, ["tabs", "sections"]);
        w.shared.events.stop(false);
        w.remove(1, "closed").await;
        w.send_tabs();
        assert_eq!(w.delivered, Some(rev + 2));
    });
}

#[test]
fn interleaved_destinations_are_saved_in_sidebar_order_even_during_a_retry() {
    use crate::window::Open;
    alone(async |w| {
        for view in 1..=3 {
            open(w, view).await;
            w.panes.get_mut(&view).unwrap().row.custom = view.to_string();
        }
        remote(w, 2).await;
        w.layout.selected = Some(2);
        w.arrange();
        let before = w.snapshot().unwrap();
        let titles: Vec<_> = before.tabs.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["1", "3", "2"]);
        assert_eq!(before.active, 2);
        assert!(matches!(before.tabs[2].open, Open::Host(_)));
        // Hold the previous destination while the next login has no result.
        w.panes.get_mut(&2).unwrap().stage = Stage::Ended;
        let launch = w.launch(&json!({})).await.unwrap();
        let Ok(replacement) = Pane::open(
            w,
            2,
            INITIAL_SIZE,
            (0, Flag::default()),
            open::Found::Shell(launch),
            None,
        )
        .await
        else {
            panic!("no shell")
        };
        w.install(replacement).await;
        w.change(
            Change::Open {
                view: 4,
                after: None,
            },
            &Value::Null,
        )
        .unwrap();
        w.failed.insert(4, Value::Null);
        w.layout.selected = Some(2);
        w.arrange();
        let pending = w.snapshot().unwrap();
        assert_eq!(pending.tabs.len(), 3);
        assert!(pending.tabs[pending.active] == before.tabs[2]);
    });
}

#[test]
fn cancelled_and_closing_restores_leave_the_workspace_uninstalled() {
    use crate::window::{Open, Pane as Saved, Window as SavedWindow};
    for closing in [false, true] {
        alone(async |w| {
            let home = w.isolated_home.as_ref().unwrap();
            w.options = profile::Options::open(Some(Profile {
                settings: home.join("settings"),
                crashes: home.join("crashes"),
                build: None,
            }));
            let saved = SavedWindow::ordered(
                1,
                [(
                    1,
                    Saved {
                        open: Open::Shell("local".into()),
                        title: "work".into(),
                        dir: String::new(),
                    },
                )],
            );
            let dir = w.options.files.directory().unwrap();
            dir.write("window.json", &saved.encode().unwrap()).unwrap();
            let restore = command(w.shared, 1, Op::RestoreWindow, 0, json!({}));
            if closing {
                w.shared.events.closing.store(true, Ordering::Release);
            } else {
                restore.cancel.store(true, Ordering::Release);
            }
            assert_eq!(w.restore_window(&restore).await.err(), Some("cancelled"));
            w.arrange();
            assert_eq!(w.delivered, None);
            assert_eq!(w.high, 0);
            assert!(!w.layout.loaded());
            assert!(w.layout.kept.is_empty() && w.workspace.tabs().is_empty());
        });
    }
}

#[test]
fn removal_retires_sessions_even_if_their_slots_are_already_gone() {
    alone(async |w| {
        open(w, 1).await;
        open(w, 2).await;
        w.arrange();
        w.close_tab(command(w.shared, 1, Op::Close, 1, json!({})))
            .await
            .unwrap();
        for view in [1, 2] {
            w.change(Change::Remove(view), &Value::Null).unwrap();
            w.remove(view, "closed").await;
            assert!(!w.hidden.contains_key(&view));
            assert!(!w.panes.contains_key(&view));
        }
        w.assert_members();
    });
}

#[test]
fn rebuilding_the_list_reconciles_both_sides_without_replacing_surviving_tabs() {
    alone(async |w| {
        open(w, 1).await;
        w.split(2, &split(1, 1)).unwrap();
        open(w, 2).await;
        open(w, 3).await;
        w.arrange();
        let keep = w.workspace.tabs()[0].clone();
        w.change(Change::Remove(3), &Value::Null).unwrap();
        w.change(
            Change::Open {
                view: 4,
                after: None,
            },
            &Value::Null,
        )
        .unwrap();
        w.layout.selected = Some(1);
        // Exercise the release fallback without the initial test assertion.
        w.arrange_live();
        w.assert_members();
        assert!(w.workspace.tab(4).is_none());
        assert_eq!(w.layout.selected, Some(1));
        assert_eq!(w.workspace.tabs()[0], keep);
        assert_eq!(w.sections.last()[0]["views"], json!([1, 2, 3]));
    });
}

#[test]
fn a_pending_login_keeps_its_destination_and_allows_undo_of_its_neighbor() {
    alone(async |w| {
        open(w, 1).await;
        open(w, 2).await;
        remote(w, 2).await;
        let pending = w.panes.get_mut(&2).unwrap();
        pending.stage = Stage::Asking;
        pending.opening = Some((0, Flag::default()));
        w.arrange();
        let saved = w.snapshot().unwrap();
        let close = command(w.shared, 1, Op::Close, 1, json!({"requireUndo":true}));
        let error = w.close_tab(close).await.err();
        assert_eq!((saved.tabs.len(), saved.active, error), (2, 1, None));
        assert!(matches!(saved.tabs[1].open, crate::window::Open::Host(_)));
        assert!(w.hidden.contains_key(&1));
        w.undo_close(1).unwrap();
        w.assert_members();
    });
}

#[test]
fn backup_replacing_a_tailnet_retires_its_pane_and_warns_before_the_restore() {
    use crate::unix::storage::temporary;
    use moke_kernel::store::SyncReply;
    let _binding = crate::network::TEST_BINDING.lock().unwrap();
    alone(async |w| {
        let desktop = w.desktop;
        let data = Access::new(|| Some(ProfileData::Temporary(temporary())));
        desktop.install_backups(
            w.shared.backups.clone(),
            |_| {
                Ok(SyncReply::Exported {
                    values: b"{}".to_vec().into(),
                    language: String::new(),
                })
            },
            |_, _| {},
        );
        let setup = data.clone();
        desktop
            .networks
            .ensure(move || setup.options())
            .await
            .unwrap();
        let cancel = AtomicBool::new(false);
        let network=desktop.catalog.save_network(&desktop.network,&json!({"kind":"TAILSCALE","name":"team","controlUrl":"https://control.invalid","deviceName":"station"}),Default::default(),&cancel).await.unwrap();
        let card=desktop.catalog.save(&json!({"address":"example.invalid","user":"test","networkId":network["id"],"tmux":false}),&cancel).await.unwrap();
        let host = desktop.catalog.resolve(&card).await.unwrap();
        let link = desktop.sessions.first(host.clone()).await.unwrap();
        // The terminal process is local. Its login, route and retirement
        // epoch are real, without connecting to a control server.
        open(w, 1).await;
        let pane = w.panes.get_mut(&1).unwrap();
        let login = Login::new(
            desktop.port.clone(),
            host,
            pane.attempt,
            desktop.catalog.clone(),
            Flag::default(),
            |_, _| {},
        );
        pane.remote = Some((login, link));
        let backups = w.shared.backups.clone();
        let send = async |args: Value, passphrase: Option<&str>| {
            let cmd = crate::backup::Command {
                id: 1,
                args,
                secrets: crate::remote::CommandSecrets {
                    passphrase: passphrase.map(|s| s.to_owned().into()),
                    ..Default::default()
                },
                cancel: Default::default(),
            };
            let setup = data.clone();
            backups
                .run(
                    desktop.catalog.clone(),
                    desktop.networks.clone(),
                    cmd,
                    move || setup.options(),
                    |_| {},
                )
                .await
                .unwrap()
                .unwrap()
        };
        let input =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/android-v1.mokesync");
        let locked = send(json!({"action":"open","path":input}), None).await;
        let ready = send(
            json!({"action":"unlock","token":locked["token"]}),
            Some("fixture-backup"),
        )
        .await;
        let plan=send(json!({"action":"preview","file":ready["file"],"replace":true,"categories":["networks"]}),None).await;
        assert_eq!(plan["dangerous"], true, "{plan}");
        let warning = plan["confirmMessage"].as_str().unwrap();
        assert!(
            warning.contains("team") && warning.contains("Sessions"),
            "{warning}"
        );
        let mut cuts = desktop.networks.cuts();
        let apply = send(
            json!({"action":"apply","preview":plan["preview"],"confirmed":true}),
            None,
        );
        let done = tokio::time::timeout(Duration::from_secs(10), async {
            let (result, ()) = tokio::join!(apply, async {
                cuts.changed().await.unwrap();
                w.evict_networks().await;
            });
            result
        })
        .await
        .expect("network retirement must not hold up a restore");
        assert_eq!(done["outcome"], "full", "{done}");
        assert!(!w.panes.contains_key(&1));
        let mut bytes = vec![0; 65536];
        let mut len = 0;
        let mut exit = false;
        while w.shared.events.poll(&mut bytes, &mut len) == OK {
            let e: Value = serde_json::from_slice(&bytes[..len]).unwrap();
            exit |= e["event"] == "exit" && e["view"] == 1;
        }
        assert!(exit);
        let list = desktop.catalog.network_list().await.unwrap();
        assert!(
            list["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["id"] != network["id"])
        );
    });
}
