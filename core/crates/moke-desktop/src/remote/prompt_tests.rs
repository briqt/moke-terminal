// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drive the same questions and store as a connection. Stop at the
//! credential handoff so a stale answer can never reach the transport.
use super::*;
use crate::control::Desktop;
use moke_kernel::{
    control::{ReplyKind, RequestId},
    platform::{HostAnswer, HostRequest},
    store::{StoreBytes, StoreCall, StoreReply},
};
use std::{collections::HashMap, time::Duration};

fn desktop(trust: Value) -> Desktop {
    with_trust_write(trust, Write::Reply(StoreReply::Refused))
}

#[derive(Clone)]
enum Write {
    Reply(StoreReply),
    Winner(Value),
    Refreshed(Value),
    Cancel(Arc<AtomicBool>),
}

fn with_trust_write(trust: Value, outcome: Write) -> Desktop {
    Desktop::new(Catalog::open, move || {
        let outcome = outcome.clone();
        let mut disk: HashMap<Block, (u64, StoreBytes)> =
            [(Block::Trust, (1, trust.to_string().into_bytes().into()))].into();
        Some(Box::new(move |call, claim| match call {
            StoreCall::Read { name, .. } => {
                let reply = match disk.get(&name) {
                    Some((v, bytes)) => StoreReply::Present {
                        version: *v,
                        bytes: bytes.clone(),
                    },
                    None => StoreReply::Missing { version: 0 },
                };
                if name == Block::Trust
                    && let Write::Refreshed(winner) = &outcome
                {
                    disk.insert(name, (2, winner.to_string().into_bytes().into()));
                }
                reply
            }
            StoreCall::Write {
                name,
                expected,
                bytes: Some(bytes),
                waiter: None,
                ..
            } => {
                let version = disk.get(&name).map_or(0, |row| row.0);
                if expected != version {
                    return StoreReply::Conflict;
                }
                disk.insert(name, (version + 1, bytes));
                StoreReply::Durable {
                    version: version + 1,
                }
            }
            StoreCall::Write {
                name: Block::Trust,
                waiter: Some(waiter),
                expected,
                ..
            } => {
                let current = disk.get_mut(&Block::Trust).unwrap();
                assert_eq!(current.0, expected);
                if let Write::Winner(winner) = &outcome {
                    // A second process won the version check before the claim.
                    *current = (expected + 1, winner.to_string().into_bytes().into());
                    return StoreReply::Conflict;
                }
                assert!(claim(waiter));
                if let Write::Cancel(cancel) = &outcome {
                    cancel.store(true, Ordering::Release);
                    return StoreReply::TrustRolledBack;
                }
                let Write::Reply(reply) = &outcome else {
                    unreachable!()
                };
                reply.clone()
            }
            StoreCall::Seal { .. } => StoreReply::Sealed,
            _ => StoreReply::Refused,
        }))
    })
}

fn request(d: &Desktop) -> RequestId {
    RequestId {
        owner: OperationId {
            instance: d.port.instance(),
            serial: 1,
        },
        generation: 1,
        expected: ReplyKind::Handle,
    }
}

#[test]
fn an_open_question_rechecks_the_destination_and_each_credential_source() {
    let d = desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            let cat = &d.catalog;
            let flag = AtomicBool::new(false);
            for (via, jump, trust, change, error) in [
                (
                    false,
                    false,
                    false,
                    json!({"name":"renamed","group":"group"}),
                    None,
                ),
                (
                    false,
                    false,
                    false,
                    json!({"auth":"agent"}),
                    Some("conflict"),
                ),
                (false, false, true, json!({"port":2222}), Some("conflict")),
                (false, false, false, Value::Null, Some("missing")),
                (true, true, false, Value::Null, Some("jumpMissing")),
                (true, false, true, Value::Null, Some("jumpMissing")),
                (
                    true,
                    false,
                    false,
                    json!({"user":"other"}),
                    Some("conflict"),
                ),
                (
                    true,
                    false,
                    false,
                    json!({"auth":"agent"}),
                    Some("conflict"),
                ),
            ] {
                let mut edit = json!({"user":"tester","address":"outer"});
                let first = cat.save(&edit, &flag).await.unwrap();
                let card = if via {
                    cat.save(
                        &json!({"user":"inner","address":"target","jumpHostId":first["id"]}),
                        &flag,
                    )
                    .await
                    .unwrap()
                } else {
                    first.clone()
                };
                let host = cat.resolve(&card).await.unwrap();
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                let login = Login::new(
                    d.port.clone(),
                    host,
                    1,
                    cat.clone(),
                    Default::default(),
                    move |event, data| {
                        if event == "ask" {
                            tx.send(data).unwrap();
                        }
                    },
                );
                let question = if trust {
                    HostRequest::Verify {
                        jump,
                        algorithm: "ssh-ed25519".into(),
                        fingerprint: "new".into(),
                        legacy: None,
                    }
                } else {
                    HostRequest::Authenticate { jump }
                };
                let reply = login.reply(request(&d), question, u64::MAX);
                let answer = async {
                    let ask = rx.recv().await.unwrap();
                    assert_eq!(ask["jump"], jump);
                    assert_eq!(
                        &ask["address"],
                        if jump {
                            &first["address"]
                        } else {
                            &card["address"]
                        }
                    );
                    if change.is_null() {
                        cat.delete(&first, &flag).await.unwrap();
                    } else {
                        for k in ["id", "source", "revision"] {
                            edit[k] = first[k].clone();
                        }
                        edit.as_object_mut()
                            .unwrap()
                            .extend(change.as_object().unwrap().clone());
                        cat.save(&edit, &flag).await.unwrap();
                    }
                    let prompt = || {
                        if trust {
                            Prompt::Trust(true)
                        } else {
                            Prompt::Password("answer".to_string().into())
                        }
                    };
                    assert_eq!(login.answer(2, 1, prompt()), Err("stale"));
                    assert_eq!(login.answer(1, 2, prompt()), Err("stale"));
                    login.answer(1, 1, prompt()).unwrap();
                };
                let (result, ()) = tokio::join!(reply, answer);
                if let Some(error) = error {
                    assert!(matches!(result, HostAnswer::Failed));
                    assert_eq!(login.failure(None), error);
                } else {
                    assert!(matches!(result,HostAnswer::Password{value} if value=="answer"));
                    assert!(cat.reconnect(&login.host).await.is_ok());
                    assert!(matches!(cat.resolve(&card).await, Err("conflict")));
                }
            }
            cat.finish().await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn clear_only_the_record_shown_for_the_rejected_hop() {
    let d = desktop(json!({"outer:22":"a","inner:22":"b"}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let cat = &d.catalog;
            let flag = AtomicBool::new(false);
            let via = cat
                .save(&json!({"address":"outer","user":"user"}), &flag)
                .await
                .unwrap();
            let card = cat
                .save(
                    &json!({"address":"inner","user":"user","jumpHostId":via["id"]}),
                    &flag,
                )
                .await
                .unwrap();
            let host = cat.resolve(&card).await.unwrap();
            let changed = async |jump: bool| {
                let login = Login::new(
                    d.port.clone(),
                    host.clone(),
                    1,
                    cat.clone(),
                    Default::default(),
                    |_, _| panic!("changed host"),
                );
                let verify = HostRequest::Verify {
                    jump,
                    algorithm: "ssh-ed25519".into(),
                    fingerprint: "new".into(),
                    legacy: None,
                };
                let reply = login.reply(request(&d), verify, u64::MAX).await;
                assert!(matches!(
                    reply,
                    HostAnswer::Verified {
                        changed: true,
                        trusted: false,
                        ..
                    }
                ));
                login.stop();
                login
            };
            let outer = changed(true).await;
            let inner = changed(false).await;
            for (attempt, jump, saved) in [(2, true, "a"), (1, false, "a"), (1, true, "b")] {
                assert_eq!(
                    outer.clear_fingerprint(attempt, jump, saved, &flag).await,
                    Err("stale")
                );
            }
            outer.clear_fingerprint(1, true, "a", &flag).await.unwrap();
            assert!(outer.change().is_none());
            let (bytes, _) = cat.read(Block::Trust).await.unwrap();
            assert_eq!(parse(bytes.as_ref()).unwrap(), json!({"inner:22":"b"}));
            inner.clear_fingerprint(1, false, "b", &flag).await.unwrap();
            let (bytes, _) = cat.read(Block::Trust).await.unwrap();
            assert_eq!(parse(bytes.as_ref()).unwrap(), json!({}));
            cat.finish().await;
        })
        .await
        .unwrap()
    })
}

#[test]
fn deleting_a_key_rechecks_users_including_hosts_behind_a_jump() {
    let d = desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let cat = &d.catalog;
            let flag = AtomicBool::new(false);
            let input = KeyInput::take(&mut json!({"method":"ed25519","name":"one"})).unwrap();
            let mut key = cat.save_key(input, &flag).await.unwrap();
            let preview = cat.delete_key(&key, &flag).await.unwrap();
            assert_eq!(preview, json!({"deleted":false,"users":[]}));
            let jump = cat
                .save(
                    &json!({"user":"u","address":"outer","auth":"key","keyId":key["id"]}),
                    &flag,
                )
                .await
                .unwrap();
            let inner = cat
                .save(
                    &json!({"user":"u","address":"inner","jumpHostId":jump["id"]}),
                    &flag,
                )
                .await
                .unwrap();
            key["confirm"] = true.into();
            let reply = cat.delete_key(&key, &flag).await.unwrap();
            assert_eq!(reply["deleted"], false);
            assert_eq!(reply["users"][0]["address"], "outer");
            assert_eq!(reply["users"][1]["address"], "inner");
            assert!(cat.resolve(&inner).await.is_ok());
            cat.delete(&inner, &flag).await.unwrap();
            cat.delete(&jump, &flag).await.unwrap();
            let mut stale = key.clone();
            stale["fingerprint"] = "another".into();
            assert_eq!(cat.delete_key(&stale, &flag).await, Err("keyChanged"));
            assert_eq!(cat.delete_key(&key, &flag).await.unwrap()["deleted"], true);
            assert_eq!(cat.list_keys().await.unwrap()["keys"], json!([]));
            cat.finish().await;
        })
        .await
        .unwrap()
    });
}

// Use a real session request so the store sees the kernel's single-use proof.
fn verify_write(trust: Value, outcome: Write) -> (bool, bool, Vec<Value>, Value) {
    use moke_kernel::session::{Membership, Seed, Text};
    let first = trust["node:22"].is_null();
    let refresh = matches!(outcome, Write::Refreshed(_));
    let cancel = if let Write::Cancel(flag) = &outcome {
        flag.clone()
    } else {
        Arc::default()
    };
    let d = with_trust_write(trust, outcome);
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let card = d.catalog.save(&json!({"address":"node","user":"user"}), &cancel).await.unwrap();
            let host = d.catalog.resolve(&card).await.unwrap();
            let op = request(&d).owner;
            let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
            let login = Login::new(d.port.clone(), host, op.serial, d.catalog.clone(), cancel,
                move |event, body| tx.send((event, body)).unwrap());
            d.register(login.clone());
            let seed = Seed {
                id: "verify".into(), target: login.host.target.clone(), epoch: 0,
                text: Text {
                    connecting: String::new(), failed: String::new(), errors: Default::default(),
                    disconnected: String::new(), normal: String::new(), interrupted: String::new(),
                    command_exit: String::new(),
                },
                size: moke_vt::Size { cols: 80, rows: 24, cell_width: 8, cell_height: 16 },
                cursor: 0, palette: None, history: 100, forwards: vec![],
            };
            let (tx, mut answer) = tokio::sync::oneshot::channel();
            let admitted = d.port.open_session(op, seed, Membership::Absent, Box::new(move |opening| {
                Box::pin(async move {
                    let reply = opening.platform.ask(HostRequest::Verify {
                        jump: false, algorithm: "ssh-ed25519".into(), fingerprint: "new".into(),
                        legacy: Some("legacy".into()),
                    }).await;
                    let _ = tx.send(reply);
                    Err(moke_ssh::SshError::Cancelled.into())
                })
            })).await.unwrap();
            assert_eq!(admitted, Admission::Accepted);
            let mut warnings = vec![];
            let mut asked = false;
            let result = loop {
                tokio::select! {
                    biased;
                    Some((event, data)) = events.recv() => match event {
                        "ask" => {
                            assert!(!asked);
                            asked = true;
                            if refresh {
                                // Another reader refreshes the kernel cache while the prompt is open.
                                d.catalog.read(Block::Trust).await.unwrap();
                            }
                            login.answer(op.serial, data["ask"].as_u64().unwrap(), Prompt::Trust(true)).unwrap();
                        }
                        "trustNotSaved" => warnings.push(data),
                        "dismiss" => (),
                        _ => panic!("unexpected event"),
                    },
                    reply = &mut answer => break reply.unwrap(),
                }
            };
            assert_eq!(asked, first);
            let trusted = matches!(result, Ok(HostAnswer::Verified { trusted: true, changed: false, .. }));
            let changed = matches!(result, Ok(HostAnswer::Verified { trusted: false, changed: true, .. }));
            if changed {
                assert_eq!(login.change(), Some(("other".into(), "new".into())));
            }
            let (raw, _) = d.catalog.read(Block::Trust).await.unwrap();
            d.unregister(op.serial);
            d.catalog.finish().await;
            (trusted, changed, warnings, parse(raw.as_ref()).unwrap())
        }).await.unwrap()
    })
}

#[test]
fn first_use_warns_and_only_trusts_this_handshake_after_rollback() {
    let (trusted, changed, notices, saved) =
        verify_write(json!({}), Write::Reply(StoreReply::TrustRolledBack));
    assert!(trusted && !changed);
    assert_eq!(notices, [json!({"attempt":1,"jump":false})]);
    assert_eq!(saved, json!({}));
    let legacy = json!({"node:22":"legacy"});
    assert_eq!(
        verify_write(legacy.clone(), Write::Reply(StoreReply::TrustRolledBack)),
        (true, false, vec![], legacy)
    );
    assert_eq!(
        verify_write(json!({}), Write::Cancel(Arc::default())),
        (false, false, vec![], json!({}))
    );
    for error in [StoreReply::Io, StoreReply::Refused, StoreReply::Unreadable] {
        assert_eq!(
            verify_write(json!({}), Write::Reply(error)),
            (false, false, vec![], json!({}))
        );
    }
}

#[test]
fn a_competing_fingerprint_is_rechecked_without_overwriting_it() {
    // A change elsewhere in the same file consumed the proof but did not
    // confirm this host. It must not become a one-time trust decision.
    let unrelated = json!({"elsewhere:22":"pin"});
    assert_eq!(
        verify_write(json!({}), Write::Winner(unrelated.clone())),
        (false, false, vec![], unrelated)
    );
    for fp in ["other", "new"] {
        let winner = json!({"node:22":fp});
        for race in [
            Write::Winner(winner.clone()),
            Write::Refreshed(winner.clone()),
        ] {
            assert_eq!(
                verify_write(json!({}), race),
                (fp == "new", fp == "other", vec![], winner.clone())
            );
        }
    }
}
