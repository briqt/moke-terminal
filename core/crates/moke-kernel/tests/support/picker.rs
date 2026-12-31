// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::store::{Block, StoreCall, StoreEdit, StoreReply};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Case {
    UnrelatedWrite,
    ClearedPin { after_open: bool },
    ChangedRoute,
    DifferentServer,
    Disconnected,
}

// Exercise the real login, not just the ticket exchange. Create uses its own
// connection, so a successful checkout costs two logins in total.
pub(super) async fn pick(kernel: &Kernel, case: Case) {
    let port = &kernel.port;
    let op = |serial| OperationId {
        instance: port.instance(),
        serial,
    };
    let (cut, stop) = tokio::sync::watch::channel(());
    let mut host = target();
    if case == Case::Disconnected {
        let (_, leads) = tokio::sync::watch::channel(env::var("MOKE_SSH_IT").unwrap());
        host.host.endpoint.port = front_with_cut(leads, Some(stop)).await.into();
    }
    let stamp = tmux_target_stamp(&host.host, None, None);
    let scope = |id: &str| TmuxScope {
        connection_id: id.into(),
        target_stamp: stamp.clone(),
        network_epoch: 0,
    };
    let claim = || {
        Some(TmuxClaimRoute {
            target: TmuxRoute {
                stamp: stamp.clone(),
                epoch: 0,
            },
            lineage: 0,
        })
    };
    let open = async |id: &str, serial, intent, ticket, server| {
        let mut start = spec(serial);
        start.id = id.into();
        start.target = host.clone();
        start.observe_default = true;
        start.suppress_login = true;
        start.observer = Some(format!("{serial:032x}"));
        start.server = server;
        start.startup = match &intent {
            TmuxIntent::Open { target, .. } => {
                moke_domain::tmux_plan::open(target, false, None, false)
            }
            _ => None,
        };
        let connection = TmuxRegistration {
            scope: scope(id),
            host_id: host.host.id.clone(),
            network_id: None,
            intent,
            ready: None,
            ticket,
            persistent: true,
            uses_mosh: false,
            ssh_fallback: false,
            desktop: true,
        };
        assert!(
            port.tmux_fact(TmuxInput::Register { connection })
                .await
                .unwrap()
                .accepted
        );
        if serial == 2 {
            // The first observation may precede the actual attachment.
            port.tmux_fact(TmuxInput::Visibility {
                scope: scope(id),
                visible: true,
                panel: true,
                close_unknown: false,
                plain_shell: false,
            })
            .await
            .unwrap();
        }
        assert_eq!(
            port.open_ssh(op(serial), kernel.ssh.clone(), start)
                .await
                .unwrap(),
            Admission::Accepted
        );
    };
    port.tmux_start().await.unwrap();
    assert_eq!(kernel.store.open(port, op(8)), Admission::Accepted);
    open("picker", 1, TmuxIntent::None, 0, None).await;
    let name = format!("pick-{}", port.instance());
    let mut creating = false;
    let mut pin = String::new();
    let mut removed = case == Case::ClearedPin { after_open: false };
    let mut logins = 0;
    let mut checks = 0;
    let mut attached = false;
    let mut failed = false;
    while !attached && !failed {
        let batch = port.next_control().await.unwrap();
        for notice in batch.items {
            match notice {
                Notice::Request { id, source } => {
                    let Some((req, _)) = port.host_request(id).await.unwrap() else {
                        continue;
                    };
                    let answer = match req {
                        HostRequest::Prepare => HostAnswer::Commands {
                            startup: None,
                            login: String::new(),
                            trust_wait: false,
                        },
                        HostRequest::Route { .. } => {
                            let mut target = host.clone();
                            if source == 2 {
                                checks += 1;
                                if checks == 1 {
                                    match case {
                                        Case::Disconnected => {
                                            cut.send(()).unwrap();
                                            cut.closed().await;
                                        }
                                        Case::ChangedRoute => {
                                            target.host.endpoint.username.push('x')
                                        }
                                        Case::UnrelatedWrite => {
                                            // Queue a write ahead of the first trust read.
                                            let edit = StoreEdit::HostPut {
                                                entry: br#"{"id":"other"}"#.to_vec().into(),
                                                editing: false,
                                                base: None,
                                            };
                                            assert_eq!(
                                                kernel.store.submit(op(8), op(9), edit),
                                                Admission::Accepted
                                            );
                                        }
                                        _ => (),
                                    }
                                }
                            }
                            HostAnswer::Route {
                                lineage: 0,
                                target,
                                epoch: 0,
                            }
                        }
                        HostRequest::Storage { call } => HostAnswer::Storage {
                            reply: match call {
                                StoreCall::Read {
                                    name: Block::Trust, ..
                                } if !removed => {
                                    let key = moke_kernel::port::route_fingerprint_key(
                                        &host, false, None,
                                    )
                                    .unwrap();
                                    let pins = serde_json::json!({key:pin});
                                    StoreReply::Present {
                                        version: 1,
                                        bytes: pins.to_string().into_bytes().into(),
                                    }
                                }
                                StoreCall::Read { .. } => StoreReply::Missing { version: 0 },
                                StoreCall::Write {
                                    name: Block::Trust, ..
                                } => {
                                    removed = true;
                                    StoreReply::Durable { version: 2 }
                                }
                                StoreCall::Write { .. } => StoreReply::Durable { version: 1 },
                                _ => panic!("unexpected storage call"),
                            },
                        },
                        HostRequest::Verify { .. } => HostAnswer::Verified {
                            trusted: true,
                            changed: false,
                            notice: None,
                        },
                        HostRequest::Authenticate { .. } => {
                            logins += 1;
                            HostAnswer::Password {
                                value: env::var("MOKE_SSH_IT_PASS").unwrap(),
                            }
                        }
                        HostRequest::Authenticated { .. } => HostAnswer::Done,
                        _ => panic!("unexpected host request"),
                    };
                    let reply = port.host_answer(id, answer).await.unwrap();
                    if case != Case::Disconnected {
                        assert_eq!(reply, Decision::Accepted);
                    }
                }
                Notice::Tmux { sequence } => {
                    let d = port.tmux_delivery(sequence).await.unwrap().unwrap();
                    for v in d.views {
                        if v.scope == scope("picker") && !creating && v.verified().is_some() {
                            creating = true;
                            let action = TmuxAction::Create { name: name.clone() };
                            assert_eq!(
                                port.tmux_submit(op(3), scope("picker"), action)
                                    .await
                                    .unwrap(),
                                Admission::Accepted
                            );
                        }
                        if v.scope == scope("destination") {
                            attached |= v.current().is_some_and(|b| b.session.name == name);
                        }
                    }
                    for task in d.tasks {
                        match task.effect {
                            TmuxEffect::Operate { .. } => assert_eq!(
                                port.tmux_write(task.id, op(4), claim()).await.unwrap(),
                                TmuxWrite::Accepted
                            ),
                            TmuxEffect::OpenSession { target, ticket, .. } => {
                                let TmuxClaim::Claimed {
                                    execution,
                                    server: Some(mut keys),
                                } = port.tmux_claim(task.id, claim()).await.unwrap()
                                else {
                                    panic!("not claimed")
                                };
                                if case == Case::DifferentServer {
                                    keys.target.push('x');
                                }
                                pin = keys.target.clone();
                                let intent = TmuxIntent::Open {
                                    target,
                                    take_over: false,
                                };
                                open("destination", 2, intent, ticket, Some(keys)).await;
                                let answer = TmuxAnswer::Opened {
                                    connection_id: Some("destination".into()),
                                };
                                assert!(
                                    port.tmux_answer(task.id, Some(execution), answer)
                                        .await
                                        .unwrap()
                                );
                                port.cancel(op(1)).await.unwrap();
                            }
                            _ => panic!("unexpected effect"),
                        }
                    }
                }
                Notice::Terminal { op: id, .. } if id == op(2) => failed = true,
                _ => (),
            }
        }
        port.ack(batch.instance, batch.sequence).await.unwrap();
    }
    assert_eq!(attached, case != Case::DifferentServer, "{case:?}");
    if failed {
        let session = port.session(op(2)).await.unwrap().unwrap();
        assert_eq!(session.next(0).await.unwrap().failure_key, "OtherServer");
    }
    if case == Case::UnrelatedWrite {
        assert!(checks >= 2);
    }
    let redial = matches!(
        case,
        Case::ClearedPin { .. } | Case::ChangedRoute | Case::Disconnected
    );
    assert_eq!(logins, if redial { 3 } else { 2 }, "{case:?}");
    port.cancel(op(2)).await.unwrap();
}
