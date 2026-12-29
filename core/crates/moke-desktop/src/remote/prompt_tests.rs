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
    Desktop::new(Catalog::open, move || {
        let mut disk: HashMap<Block, (u64, StoreBytes)> =
            [(Block::Trust, (1, trust.to_string().into_bytes().into()))].into();
        Some(Box::new(move |call, _| match call {
            StoreCall::Read { name, .. } => match disk.get(&name) {
                Some((v, bytes)) => StoreReply::Present {
                    version: *v,
                    bytes: bytes.clone(),
                },
                None => StoreReply::Missing { version: 0 },
            },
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
