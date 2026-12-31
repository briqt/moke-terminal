// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::super::{card, draft, json, route_host};
use super::*;
use moke_domain::{
    EffectiveTarget, SessionTmuxPresence, TmuxBinding, TmuxSessionRef, TmuxSnapshot,
    TmuxWireClientId, TmuxWireKind, TmuxWireObservation, TmuxWireOwner, TmuxWirePane,
    TmuxWireServer, TmuxWireSession,
};
use moke_kernel::{Kernel, control::Notice};

fn host(enabled: bool) -> Host {
    let saved = draft(
        &json!({"address":"node","user":"test","tmux":enabled}),
        "saved".into(),
        None,
    )
    .unwrap();
    Host {
        restoring: false,
        target: EffectiveTarget {
            host: route_host(&saved.record),
            jump: None,
            network: None,
        },
        epoch: 0,
        lineage: 0,
        card: card(&saved, &[]),
        config: None,
        remembered: None,
    }
}
pub(crate) fn object() -> TmuxSessionRef {
    TmuxSessionRef {
        server: TmuxWireServer {
            pid: 40,
            started: 10,
            socket_path: "/tmp/server".into(),
            boot_id: "00000000-0000-0000-0000-000000000001".into(),
            started_ticks: 17,
            socket_device: 3,
            socket_inode: 4,
        },
        id: "$2".into(),
        name: "same".into(),
        created: 28,
    }
}
fn observe(link: &Link, target: &TmuxSessionRef, revision: i64) {
    let mut v = (*link.state().unwrap()).clone();
    v.phase = TmuxPhase::Ready;
    v.presence = SessionTmuxPresence::Shell;
    v.snapshot = Some(TmuxSnapshot {
        scope: link.scope.clone(),
        generation: revision,
        verified: true,
        observation: TmuxWireObservation {
            kind: TmuxWireKind::Ready,
            server: Some(target.server.clone()),
            sessions: vec![TmuxWireSession {
                id: target.id.clone(),
                created: target.created,
                name: target.name.clone(),
                clients: 1,
                windows: 1,
                doing: None,
            }],
            clients: vec![],
            owner: None,
            peer_boot_id: Some(target.server.boot_id.clone()),
            default_socket_path: None,
            error: None,
            term: None,
        },
    });
    *link.observed.lock().unwrap() = Some(Arc::new(v));
}

fn binding(link: &Link, session: TmuxSessionRef) -> TmuxBinding {
    TmuxBinding {
        scope: link.scope.clone(),
        owner: TmuxWireOwner {
            nonce: "0".repeat(32),
            pid: 8,
            uid: 1,
            started_ticks: 2,
            tty: "/dev/pts/0".into(),
        },
        client: TmuxWireClientId {
            pid: 9,
            created: 7,
            tty: "/dev/pts/0".into(),
        },
        session,
    }
}

fn with_sessions<F: AsyncFnOnce(&Arc<Sessions>)>(run: F) {
    run_sessions(false, run)
}

fn run_sessions<F: AsyncFnOnce(&Arc<Sessions>)>(answer_shell: bool, run: F) {
    let kernel = Kernel::new();
    let port = &kernel.port;
    let catalog = Catalog::open(&kernel);
    let sessions = Sessions::new(port.clone(), catalog.clone());
    kernel.handle().block_on(async {
        port.tmux_start().await.unwrap();
        let read = async {
            loop {
                let batch = port.next_control().await.unwrap();
                for item in &batch.items {
                    if let Notice::Tmux { sequence } = item {
                        let mut delivery = port.tmux_delivery(*sequence).await.unwrap().unwrap();
                        if answer_shell {
                            for task in delivery.tasks.drain(..) {
                                answer_observation(port, task).await;
                            }
                        }
                        sessions.deliver(delivery);
                    }
                }
                assert_eq!(port.ack(batch.instance, batch.sequence).await, Ok(true));
            }
        };
        let work = async {
            run(&sessions).await;
            assert!(sessions.finish().await);
        };
        tokio::time::timeout(std::time::Duration::from_secs(8), async {
            tokio::select! {_=read=>unreachable!(),_=work=>()}
        })
        .await
        .unwrap();
    });
}

#[test]
fn admission_and_late_selection_do_not_change_the_target() {
    with_sessions(async |sessions| {
        let plain = sessions.first(host(false)).await.unwrap();
        let options = plain.options().unwrap();
        assert!(options.observer.is_none() && !options.suppress_login && !plain.pending());
        let link = sessions.first(host(true)).await.unwrap();
        let options = link.options().unwrap();
        assert!(options.suppress_login && options.observe_default && options.startup.is_none());
        assert!(moke_domain::tmux_valid_nonce(&options.observer.unwrap()));
        let state = sessions
            .port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(state.can_open && link.pending());
        let mut t = object();
        let token = projection::token(&projection::key(&t));
        observe(&link, &t, 1);
        assert_eq!(link.selection(1, &token).unwrap().session, t);
        assert_eq!(
            link.project(true, true).default_name("sa\u{345}me"),
            "sa-me"
        );
        assert_eq!(link.project(true, true).default_name("same"), "same-2");
        t.name = "renamed".into();
        observe(&link, &t, 2);
        assert_eq!(link.selection(1, &token), Err("stale"));
        assert_eq!(link.selection(2, &token).unwrap().session, t);
        t.created += 1;
        observe(&link, &t, 3);
        assert_eq!(link.selection(3, &token), Err("stale"));
        let mut v = (*link.state().unwrap()).clone();
        v.can_create = true;
        v.can_manage = true;
        *link.observed.lock().unwrap() = Some(Arc::new(v));
        assert!(matches!(link.management(3, "renamed", None), Err("exists")));
        assert!(matches!(
            link.management(3, "bad.name", None),
            Err("invalid")
        ));
        assert!(matches!(
            link.management(3, "new", Some(&token)),
            Err("stale")
        ));
        assert!(matches!(
            link.management(3, "new", None),
            Ok(Operation::Create(_))
        ));
        let frozen = sessions
            .issue(
                1,
                link.clone(),
                Operation::Refresh,
                false,
                Default::default(),
            )
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&link, frozen.source()));
        assert!(Arc::ptr_eq(&link, &sessions.get(&link.scope).unwrap()));
        assert!(matches!(
            sessions
                .issue(
                    2,
                    link.clone(),
                    Operation::Refresh,
                    false,
                    Default::default()
                )
                .await,
            Err("busy")
        ));
        sessions.cancel(&frozen).await;
        assert!(matches!(sessions.answer(&frozen).await, Err("cancelled")));
        sessions.directory_changed(&Directory::default()).await;
        let latest = sessions
            .port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(latest.target_changed);
        assert!(matches!(
            sessions.restart(host(true), &link).await,
            Err("conflict")
        ));
    });
}

#[test]
fn an_unsupported_observer_offers_only_a_plain_shell() {
    use crate::list::{Member, Sections};
    with_sessions(async |sessions| {
        let link = sessions.first(host(true)).await.unwrap();
        let mut state = sessions
            .port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        state.phase = TmuxPhase::Error;
        state.problem = Some(TmuxProblem::PlatformUnsupported);
        *link.observed.lock().unwrap() = Some(Arc::new(state));
        let member = Member {
            view: 1,
            host: "saved".into(),
            projection: Some(link.project(true, true)),
            ..Default::default()
        };
        let (lists, sections) = Sections::default().arrange(&[member], 1, true);
        assert_eq!(lists[0]["state"], "unsupported");
        assert_eq!(sections.unwrap()[0]["remote"]["state"], "unsupported");
        assert_eq!(lists[0]["shell"], true);
        assert_eq!(lists[0]["canCreate"], false);
        assert!(
            sessions
                .open_link(host(true), Some(&link), Some("remoteUnsupported"))
                .await
                .is_err()
        );
        let keys = HostKeys {
            target: "one-time".into(),
            jump: None,
        };
        assert!(link.server.set(keys.clone()).is_ok());
        let plain = sessions
            .open_link(host(true), Some(&link), Some("remoteUnsupported"))
            .await
            .unwrap();
        assert_eq!(plain.verified_keys(), Some(&keys));
        assert!(plain.options().unwrap().observer.is_none());
        assert_eq!(plain.ready_stage(), "ready");
        assert!(sessions.first(host(true)).await.unwrap().pending());
    });
}

#[test]
fn reconnect_requires_the_same_object_and_a_verified_binding() {
    with_sessions(async |sessions| {
        let target = object();
        let link = sessions
            .register(
                host(true),
                TmuxIntent::Open {
                    target: target.clone(),
                    take_over: false,
                },
                Some(HostKeys {
                    target: "pin".into(),
                    jump: None,
                }),
                None,
                false,
            )
            .await
            .unwrap();
        sessions
            .port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        observe(&link, &target, 4);
        assert_eq!(link.ready_stage(), "opening");
        assert_eq!(link.attachment(), Ok(false));
        let mut v = (*link.state().unwrap()).clone();
        let mut binding = binding(&link, target);
        binding.session.created += 1;
        v.presence = SessionTmuxPresence::Attached {
            binding: binding.clone(),
        };
        *link.observed.lock().unwrap() = Some(Arc::new(v.clone()));
        assert_eq!(link.attachment(), Err("stale"));
        binding.session.created -= 1;
        v.presence = SessionTmuxPresence::Attached {
            binding: binding.clone(),
        };
        *link.observed.lock().unwrap() = Some(Arc::new(v));
        assert_eq!(link.attachment(), Ok(true));
        assert_eq!(link.ready_stage(), "ready");
        let proof = link.close_proof(true, false).unwrap();
        let shown = proof.report();
        assert_eq!(shown["action"], "ask");
        let own = projection::token(&projection::key(&binding.session));
        assert_eq!(link.project(true, true).own_token.as_ref(), Some(&own));
        assert!(link.project(false, false).own_token.is_none());
        let token = shown["closeToken"].as_str().unwrap();
        assert!(proof.accepts(token, &link));
        assert!(!proof.accepts("late", &link));
        let mut changed = (*link.state().unwrap()).clone();
        if let SessionTmuxPresence::Attached { binding } = &mut changed.presence {
            binding.client.created += 1;
        }
        *link.observed.lock().unwrap() = Some(Arc::new(changed));
        assert!(!proof.accepts(token, &link));
        let retry = sessions.restart(host(true), &link).await.unwrap();
        assert_ne!(retry.scope.connection_id, link.scope.connection_id);
        assert_eq!(retry.intent, link.intent);
        assert_eq!(retry.server.get(), link.server.get());
        assert_eq!(retry.ready_stage(), "opening");
        assert!(!proof.accepts(token, &retry));
    });
}

#[test]
fn what_a_pane_does_with_the_mouse_is_known_only_while_it_is_current() {
    with_sessions(async |sessions| {
        let link = sessions.first(host(true)).await.unwrap();
        let scope = link.scope.clone();
        let port = &sessions.port;
        port.tmux_snapshot(scope.clone()).await.unwrap().unwrap();
        observe(&link, &object(), 1);
        let mut v = (*link.state().unwrap()).clone();
        let mut show = |wants_mouse: Option<Option<bool>>, generation, sample| {
            v.pane = wants_mouse.map(|wants_mouse| TmuxPaneSample {
                binding: binding(&link, object()),
                generation,
                pane: TmuxWirePane {
                    id: "%1".into(),
                    title: String::new(),
                    path: None,
                    command: None,
                    in_mode: false,
                    window_panes: 1,
                    wants_mouse,
                    full_screen: Some(false),
                },
            });
            link.tell(&v, sample);
        };
        show(Some(Some(false)), 3, 7);
        let read = Instant::now();
        let quiet = Some(MousePane {
            wants_mouse: false,
            panes: 1,
        });
        // It may be a session that the user went to from a plain shell.
        sessions.track(&link, true).await;
        assert_eq!(link.mouse_pane(7, read), None);
        link.confirmed.store(true, Ordering::Release);
        // With the setting off, the screen alone counts as anywhere else.
        sessions.track(&link, false).await;
        assert_eq!(link.mouse_pane(7, read), None);
        sessions.track(&link, true).await;
        assert_eq!(link.mouse_pane(7, read), quiet);
        // Turned off later, tmux still has the mouse.
        sessions.track(&link, false).await;
        assert_eq!(link.mouse_pane(7, read), quiet);
        // The terminal shows another pane than was read.
        assert_eq!(link.mouse_pane(8, read), None);
        // Reads have stopped, and publishing the last one again is no read.
        show(Some(Some(false)), 3, 7);
        assert_eq!(link.mouse_pane(7, read + CURRENT), None);
        show(Some(Some(true)), 4, 7);
        let program = link.mouse_pane(7, Instant::now()).unwrap();
        assert!(program.wants_mouse);
        // Not told is not a no.
        show(Some(None), 5, 7);
        assert_eq!(link.mouse_pane(7, Instant::now()), None);
        show(Some(Some(false)), 6, 7);
        assert_eq!(link.mouse_pane(7, Instant::now()), quiet);
        // A failed read or the end of the connection withdraws the pane.
        show(None, 6, 7);
        assert_eq!(link.mouse_pane(7, Instant::now()), None);
    });
}

#[test]
fn a_recreated_name_is_selectable_but_never_preselected_after_a_missing_restore() {
    with_sessions(async |sessions| {
        let mut saved = host(true);
        let old = object();
        saved.remembered = Some(old.name.clone());
        let link = sessions
            .register(
                saved.clone(),
                TmuxIntent::Open {
                    target: old.clone(),
                    take_over: false,
                },
                Some(HostKeys {
                    target: "pin".into(),
                    jump: None,
                }),
                None,
                false,
            )
            .await
            .unwrap();
        sessions
            .port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        let previous = projection::token(&projection::key(&old));
        let mut replacement = old;
        replacement.created += 1;
        observe(&link, &replacement, 5);
        let mut v = (*link.state().unwrap()).clone();
        v.restore_missing = true;
        v.can_manage = true;
        v.presence = SessionTmuxPresence::Ended {
            last_binding: None,
            remote_ended: true,
        };
        *link.observed.lock().unwrap() = Some(Arc::new(v));
        assert_eq!(link.attachment(), Ok(true));
        let p = link.project(true, true);
        assert!(p.ended && link.pending());
        assert!(p.remembered.is_none());
        assert!(p.can_manage && !p.can_create && p.own_token.is_none());
        let token = projection::token(&projection::key(&replacement));
        assert_eq!(link.selection(5, &token).unwrap().session, replacement);
        assert!(matches!(
            link.management(5, "other", Some(&previous)),
            Err("stale")
        ));
        assert!(matches!(
            link.management(5, "other", Some(&token)),
            Ok(Operation::Rename(selection, _)) if selection.session == replacement
        ));
        let retry = sessions.restart(saved, &link).await.unwrap();
        assert!(retry.pending() && retry.project(true, true).remembered.is_none());
    })
}

#[test]
fn display_edits_leave_the_route_live_but_disabling_persistence_revokes_it() {
    with_sessions(async |sessions| {
        let link = sessions.first(host(true)).await.unwrap();
        let mut edited = draft(
            &json!({"address":"node","user":"test","tmux":true,"name":"renamed","group":"new group"}),
            "saved".into(),
            None,
        )
        .unwrap();
        let mut directory = Directory::default();
        directory.remember(&edited);
        sessions.directory_changed(&directory).await;
        let current = sessions
            .port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(current.can_open && !current.target_changed);
        edited.record.persistence = super::super::RestoreSessionPersistence::None;
        directory.remember(&edited);
        sessions.directory_changed(&directory).await;
        let current = sessions
            .port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(!current.can_open && current.target_changed);
    })
}

#[test]
fn a_live_mosh_picker_survives_disabling_multiplexing_for_future_logins() {
    with_sessions(async |sessions| {
        let mut original = host(true);
        original.target.host.use_mosh = true;
        original.card["protocol"] = "mosh".into();
        let link = sessions.first(original).await.unwrap();
        let mut edited = draft(
            &json!({"address":"node","user":"test","protocol":"mosh","tmux":false}),
            "saved".into(),
            None,
        )
        .unwrap();
        let mut directory = Directory::default();
        for (port, changed) in [(22, false), (2222, true)] {
            edited.record.port = port;
            directory.remember(&edited);
            sessions.directory_changed(&directory).await;
            let current = sessions
                .port
                .tmux_snapshot(link.scope.clone())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(current.target_changed, changed);
        }
    })
}

#[test]
fn closing_before_the_first_layout_releases_the_registered_connection() {
    with_sessions(async |sessions| {
        let link = sessions.first(host(false)).await.unwrap();
        sessions.adopt(&link);
        sessions.order(Vec::new()).await;
        assert!(sessions.get(&link.scope).is_none());
        assert!(
            sessions
                .port
                .tmux_snapshot(link.scope.clone())
                .await
                .unwrap()
                .is_none()
        );
    });
}

#[test]
fn shutdown_waits_for_workers_and_declines_late_registrations() {
    with_sessions(async |sessions| {
        let _active = sessions.first(host(true)).await.unwrap();
        let worker = sessions.working.subscribe();
        let mut closing = std::pin::pin!(sessions.finish());
        tokio::select! {
            biased;
            _=&mut closing=>panic!("worker still owns a receipt"),
            _=tokio::task::yield_now()=>{}
        }
        assert!(matches!(sessions.first(host(true)).await, Err("closed")));
        drop(worker);
        assert!(closing.await);
    });
}

#[test]
fn a_local_close_confirmation_expires_when_the_binding_becomes_unknown() {
    with_sessions(async |sessions| {
        let link = sessions.first(host(true)).await.unwrap();
        sessions
            .port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        observe(&link, &object(), 1);
        link.plain.store(true, Ordering::Release);
        let proof = link.close_proof(true, false).unwrap();
        let report = proof.report();
        assert_eq!(report["action"], "close");
        assert_eq!(
            link.close_proof(true, true).unwrap().report()["action"],
            "ask"
        );
        let token = report["closeToken"].as_str().unwrap();
        assert!(proof.accepts(token, &link));
        let mut v = (*link.state().unwrap()).clone();
        v.target_changed = true;
        *link.observed.lock().unwrap() = Some(Arc::new(v.clone()));
        assert!(!proof.accepts(token, &link));
        v.target_changed = false;
        v.has_observer = true;
        v.presence = SessionTmuxPresence::Unknown;
        *link.observed.lock().unwrap() = Some(Arc::new(v));
        assert!(!proof.accepts(token, &link));
        assert_eq!(
            link.close_proof(true, false).unwrap().report()["action"],
            "ask"
        );
    });
}

#[test]
fn a_reopened_shell_keeps_the_group_entry_without_starting_a_read() {
    use crate::list::{Member, Sections};
    use crate::restore::Remote;

    with_sessions(async |sessions| {
        let first = sessions.first(host(true)).await.unwrap();
        first.plain.store(true, Ordering::Release);
        let saved = Remote::capture(&first);
        let mut restoring = host(true);
        restoring.restoring = true;
        let restarted = sessions.restart(host(true), &first).await.unwrap();
        let restored = sessions.restore(restoring, &saved).await.unwrap();
        for (link, visible_first) in [(restarted, true), (restored, false)] {
            assert!(!link.pending() && link.options().unwrap().observer.is_none());
            let port = &sessions.port;
            if visible_first {
                link.visibility(port, true, false).await;
            }
            assert!(
                port.tmux_fact(TmuxInput::Ready {
                    scope: link.scope.clone(),
                    ready: TmuxReady {
                        nonce: None,
                        require_owner: false,
                        capability: None
                    },
                })
                .await
                .unwrap()
                .accepted
            );
            link.visibility(port, true, false).await;
            let snapshot = port
                .tmux_snapshot(link.scope.clone())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(snapshot.phase, TmuxPhase::Idle);
            assert!(!snapshot.has_observer && !snapshot.refreshing);
            let proof = link.close_proof(true, false).unwrap();
            let report = proof.report();
            assert_eq!(report["unknown"], false);
            assert_eq!(report["action"], "close");
            assert!(proof.accepts(report["closeToken"].as_str().unwrap(), &link));
            let member = || Member {
                view: 7,
                host: "saved".into(),
                projection: Some(link.project(true, true)),
                ..Default::default()
            };
            let mut sections = Sections::default();
            let (lists, groups) = sections.arrange(&[member()], 7, true);
            assert_eq!(lists[0]["state"], "idle");
            assert_eq!(groups.unwrap()[0]["remote"]["view"], 7);
            observe(&link, &object(), 1);
            let (lists, groups) = sections.arrange(&[member()], 7, true);
            assert_eq!(lists[0]["state"], "known");
            assert_eq!(groups.unwrap()[0]["remote"]["count"], 1);
            let mut state = (*link.state().unwrap()).clone();
            state.presence = SessionTmuxPresence::Unknown;
            *link.observed.lock().unwrap() = Some(Arc::new(state.clone()));
            assert_eq!(
                link.close_proof(true, false).unwrap().report()["unknown"],
                false
            );
            state.last_binding = Some(binding(&link, object()));
            *link.observed.lock().unwrap() = Some(Arc::new(state));
            assert_eq!(
                link.close_proof(true, false).unwrap().report()["unknown"],
                true
            );
        }
    });
}

async fn answer_observation(port: &Port, task: TmuxTask) {
    use moke_kernel::tmux::TmuxClaim;
    let TmuxEffect::Observe { plan, .. } = task.effect else {
        panic!("unexpected task")
    };
    let TmuxClaim::Claimed { execution, .. } = port.tmux_claim(task.id, None).await.unwrap() else {
        panic!("unclaimed read")
    };
    let request = plan.request_id;
    let nonce = plan.ready.nonce.unwrap();
    let frame = format!(
        "__MOKE_TMUX_V1__|BEGIN|{request}\n\
        __MOKE_TMUX_V1__|PEER|12345678-1234-1234-1234-123456789abc\n\
        __MOKE_TMUX_V1__|OWNER|{nonce}|70|1000|150|/dev/pts/2\n\
        __MOKE_TMUX_V1__|DEFAULT_SOCKET|/tmp/tmux-1000/default\n\
        __MOKE_TMUX_V1__|KIND|NO_SERVER\n\
        __MOKE_TMUX_V1__|END|{request}|0\n"
    );
    assert!(
        port.tmux_answer(
            task.id,
            Some(execution),
            TmuxAnswer::Output { text: Some(frame) }
        )
        .await
        .unwrap()
    );
}

async fn ready_shell(port: &Port, link: &Link) {
    let ready = TmuxReady {
        nonce: Some(link.options().unwrap().observer.unwrap()),
        require_owner: link.host.uses_mosh(),
        capability: None,
    };
    assert!(
        port.tmux_fact(TmuxInput::Ready {
            scope: link.scope.clone(),
            ready
        })
        .await
        .unwrap()
        .accepted
    );
    let started = port
        .tmux_snapshot(link.scope.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(started.refreshing || started.verified().is_some());
    while !link
        .state()
        .is_some_and(|v| v.verified().is_some() && !v.refreshing)
    {
        tokio::task::yield_now().await;
    }
    assert_eq!(link.state().unwrap().presence, SessionTmuxPresence::Shell);
}

#[test]
fn a_restarted_or_restored_mosh_shell_closes_normally_after_its_first_read() {
    use crate::restore::Remote;
    run_sessions(true, async |sessions| {
        let mut host = host(true);
        host.target.host.use_mosh = true;
        host.card["protocol"] = "mosh".into();
        let original = sessions.first(host.clone()).await.unwrap();
        original.plain.store(true, Ordering::Release);
        let saved = Remote::capture(&original);
        let restart = sessions.restart(host.clone(), &original).await.unwrap();
        host.restoring = true;
        let restore = sessions.restore(host, &saved).await.unwrap();
        for (link, visible) in [(restart, true), (restore, false)] {
            assert!(link.plain_shell());
            link.visibility(&sessions.port, visible, false).await;
            ready_shell(&sessions.port, &link).await;
            let report = link.close_proof(true, false).unwrap().report();
            assert_eq!(report["action"], "close");
            assert_eq!(report["unknown"], false);
        }
    });
}

#[test]
fn undo_keeps_the_shell_listing_but_a_new_network_invalidates_it() {
    use crate::list::{Member, Sections};
    run_sessions(true, async |sessions| {
        let link = sessions.first(host(true)).await.unwrap();
        let port = &sessions.port;
        link.visibility(port, true, true).await;
        ready_shell(port, &link).await;
        link.plain.store(true, Ordering::Release);
        link.visibility(port, true, false).await;
        let list = || {
            let member = Member {
                view: 7,
                host: "saved".into(),
                projection: Some(link.project(true, true)),
                ..Default::default()
            };
            Sections::default().arrange(&[member], 7, true).0.remove(0)
        };
        let before = list();
        assert_eq!(before["state"], "known");
        assert_eq!(before["generation"], 1);
        link.visibility(port, false, false).await;
        link.visibility(port, true, false).await;
        let current = port
            .tmux_snapshot(link.scope.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(!current.refreshing);
        assert_eq!(current.verified().unwrap().generation, 1);
        assert_eq!(list(), before);
        assert!(
            port.tmux_fact(TmuxInput::RouteChanged {
                scope: link.scope.clone(),
                stamp: Some(link.scope.target_stamp.clone()),
                epoch: link.scope.network_epoch + 1,
            })
            .await
            .unwrap()
            .accepted
        );
        while !link.changed() {
            tokio::task::yield_now().await;
        }
        let offline = list();
        assert_eq!(offline["state"], "offline");
        assert!(offline["items"].as_array().unwrap().is_empty());
    });
}
