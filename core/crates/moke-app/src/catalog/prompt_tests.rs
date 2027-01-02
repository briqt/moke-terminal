// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drive the same questions and store as a connection. Stop at the
//! credential handoff so a stale answer can never reach the transport.
use super::*;
use crate::reader::Desktop;
use moke_kernel::{
    control::{ReplyKind, RequestId},
    platform::{HostAnswer, HostRequest},
    store::{StoreBytes, StoreCall, StoreReply},
};
use std::{collections::HashMap, time::Duration};

pub(crate) mod trust;

impl Login {
    fn describe_connection(&self, row: &mut Value, link: Option<&sessions::Link>, ended: bool) {
        self.publish_connection(std::mem::take(row), link, ended, |snapshot| *row = snapshot);
    }
}

fn desktop(trust: Value) -> Desktop {
    desktop_with_hosts(trust, Value::Null)
}

pub(super) fn desktop_with_hosts(trust: Value, hosts: Value) -> Desktop {
    store_desktop(trust, hosts, Write::Reply(StoreReply::Refused))
}

fn with_trust_write(trust: Value, outcome: Write) -> Desktop {
    store_desktop(trust, Value::Null, outcome)
}

#[derive(Clone)]
enum Write {
    Persist { networks: Value },
    Reply(StoreReply),
    Winner(Value),
    DuringRead(Arc<std::sync::OnceLock<watch::Sender<Directory>>>),
    Refreshed(Value),
    Cancel(Arc<AtomicBool>),
}

fn store_desktop(trust: Value, hosts: Value, outcome: Write) -> Desktop {
    Desktop::new(Catalog::open, move || {
        let outcome = outcome.clone();
        let mut disk: HashMap<Block, (u64, StoreBytes)> =
            [(Block::Trust, (1, trust.to_string().into_bytes().into()))].into();
        if let Write::Persist { networks } = &outcome {
            disk.insert(
                Block::Networks,
                (1, networks.to_string().into_bytes().into()),
            );
        }
        if !hosts.is_null() {
            disk.insert(Block::Hosts, (1, hosts.to_string().into_bytes().into()));
        }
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
                if name == Block::Trust
                    && let Write::DuringRead(sender) = &outcome
                    && let Some(sender) = sender.get()
                {
                    sender.send_if_modified(|d| {
                        if d.pin_revision("node:22") != 0 {
                            return false;
                        }
                        disk.insert(
                            name,
                            (
                                2,
                                json!({"node:22":"latest"}).to_string().into_bytes().into(),
                            ),
                        );
                        d.pin_edits.insert("node:22".into(), 1);
                        true
                    });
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
                bytes: Some(bytes),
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
                if matches!(outcome, Write::Persist { .. }) {
                    *current = (expected + 1, bytes);
                    return StoreReply::Durable {
                        version: expected + 1,
                    };
                }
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
fn an_edited_host_reuses_only_the_same_tmux_destination() {
    let d = desktop(json!({"node:22":"first"}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(8), check_edited_retry(&d))
            .await
            .unwrap();
    });
}

async fn check_edited_retry(d: &Desktop) {
    d.port.tmux_start().await.unwrap();
    let run = AtomicBool::new(false);
    let mut args = json!({"address":"node","user":"test","tmux":true});
    let card = d.catalog.save(&args, &run).await.unwrap();
    let host = d.catalog.resolve(&card).await.unwrap();
    let intent = moke_domain::TmuxIntent::Open {
        target: sessions::tests::object(),
        take_over: false,
    };
    let old = d
        .sessions
        .register(
            host.clone(),
            intent,
            Some(moke_ssh::HostKeys {
                target: "first".into(),
                jump: None,
            }),
            None,
            false,
        )
        .await
        .unwrap();
    for key in ["source", "id", "revision"] {
        args[key] = card[key].clone();
    }
    args["name"] = "new name".into();
    let renamed = d.catalog.save(&args, &run).await.unwrap();
    let retry = Retry::edited(&json!({"host":renamed,"attempt":2}), &card, 2, true).unwrap();
    let edited = d
        .catalog
        .opening(&renamed, Some(&host), retry)
        .await
        .unwrap();
    let same = d
        .sessions
        .open_retry(edited, Some(&old), retry)
        .await
        .unwrap();
    assert_eq!(same.intent, old.intent);
    assert_eq!(same.verified_keys(), old.verified_keys());
    d.sessions.close(&same).await;
    let mut launch = host.clone();
    launch.card["loginCommand"] = "pwd".into();
    let fresh = d
        .sessions
        .open_retry(launch, Some(&old), retry)
        .await
        .unwrap();
    assert!(fresh.pending() && fresh.verified_keys().is_none());
    d.sessions.close(&fresh).await;

    args["revision"] = renamed["revision"].clone();
    args["address"] = "elsewhere".into();
    let moved = d.catalog.save(&args, &run).await.unwrap();
    assert!(matches!(
        d.catalog.opening(&renamed, Some(&host), retry).await,
        Err("conflict")
    ));
    let edited = d.catalog.opening(&moved, Some(&host), retry).await.unwrap();
    let fresh = d
        .sessions
        .open_retry(edited, Some(&old), retry)
        .await
        .unwrap();
    assert!(fresh.pending());
    assert!(fresh.verified_keys().is_none());
    assert!(fresh.options().unwrap().server.is_none());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let login = Login::new(
        d.port.clone(),
        fresh.host.clone(),
        3,
        d.catalog.clone(),
        Default::default(),
        move |event, data| {
            if event == "ask" {
                tx.send(data).unwrap();
            }
        },
    );
    let verify = HostRequest::Verify {
        jump: false,
        algorithm: "ssh-ed25519".into(),
        fingerprint: "first".into(),
        legacy: None,
    };
    let reply = login.reply(request(d), verify, u64::MAX);
    tokio::pin!(reply);
    let ask = tokio::select! {
        _ = &mut reply => panic!("the new address must ask for trust"),
        ask = rx.recv() => ask.unwrap(),
    };
    assert_eq!(ask["kind"], "trust");
    assert_eq!(ask["address"], "elsewhere");
    login
        .answer(3, ask["ask"].as_u64().unwrap(), Prompt::Trust(false))
        .unwrap();
    reply.await;
    d.sessions.close(&fresh).await;
    d.sessions.close(&old).await;
    d.catalog.finish().await;
}

#[test]
fn restoring_an_attachment_requires_the_current_pin() {
    use crate::restore::{Attachment, Destination, Remote};
    for pins in [
        json!({"node:22":"first"}),
        json!({"node:22":"second"}),
        json!({}),
    ] {
        let d = desktop(pins.clone());
        d.handle().block_on(async {
            d.port.tmux_start().await.unwrap();
            let card = d
                .catalog
                .save(
                    &json!({"address":"node","user":"test","tmux":true}),
                    &AtomicBool::new(false),
                )
                .await
                .unwrap();
            let link = d
                .sessions
                .first(d.catalog.resolve(&card).await.unwrap())
                .await
                .unwrap();
            let mut remote = Remote::capture(&link);
            d.sessions.close(&link).await;
            remote.destination = Destination::Attached(Box::new(Attachment {
                session: sessions::tests::object(),
                keys: moke_ssh::HostKeys {
                    target: "first".into(),
                    jump: None,
                },
            }));
            let host = remote.resolve(&d.catalog).await.unwrap();
            let restored = d.sessions.restore(host, &remote).await.unwrap();
            let same = pins["node:22"] == "first";
            let options = restored.options().unwrap();
            assert_eq!(restored.pending(), !same);
            assert_eq!(options.startup.is_some(), same);
            assert_eq!(options.server.is_some(), same);
            d.sessions.close(&restored).await;
            d.catalog.finish().await;
        });
    }
}

#[test]
fn a_pin_published_during_the_read_still_warns_about_the_peer() {
    let sender = Arc::new(std::sync::OnceLock::new());
    let d = with_trust_write(
        json!({"node:22":"saved"}),
        Write::DuringRead(sender.clone()),
    );
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let cat = &d.catalog;
            let card = cat
                .save(
                    &json!({"address":"node","user":"user"}),
                    &AtomicBool::new(false),
                )
                .await
                .unwrap();
            let login = Login::new(
                d.port.clone(),
                cat.resolve(&card).await.unwrap(),
                1,
                cat.clone(),
                Default::default(),
                |_, _| panic!("unexpected prompt"),
            );
            // The competing write becomes visible before the pending read
            // returns. Sampling the revision afterwards alone would be wrong.
            assert!(sender.set(cat.directory.clone()).is_ok());
            login
                .reply(
                    request(&d),
                    HostRequest::Verify {
                        jump: false,
                        algorithm: "ssh-ed25519".into(),
                        fingerprint: "peer".into(),
                        legacy: None,
                    },
                    u64::MAX,
                )
                .await;
            let mut row = json!({"reason":"changed"});
            login.describe_connection(&mut row, None, true);
            assert_eq!(cat.directory.borrow().pin_revision("node:22"), 1);
            assert_eq!(row["reason"], "changed");
            assert_eq!(row["oldFingerprint"], "latest");
            assert_eq!(row["newFingerprint"], "peer");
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
            let keys = moke_ssh::HostKeys {
                target: "b".into(),
                jump: Some("a".into()),
            };
            assert!(cat.still_trusted(&host, &keys).await.unwrap());
            let pinned = Login::new(
                d.port.clone(),
                host.clone(),
                3,
                cat.clone(),
                Default::default(),
                |_, _| panic!("a separate notice can be overwritten by an older session"),
            );
            let mut id = request(&d);
            id.owner.serial = 3;
            assert!(matches!(
                pinned
                    .reply(id, HostRequest::Authenticated { approval: None }, u64::MAX)
                    .await,
                HostAnswer::Done
            ));
            let mut wake = cat.comparison_changes();
            pinned.dialing(true, true);
            let mut before = json!({"jump":pinned.on_jump()});
            pinned.describe_connection(&mut before, None, false);
            // An unrelated update was started before the warning arrived.
            let mut delayed = json!({"title":"renamed"});
            pinned.heard(
                true,
                moke_ssh::hooks::Report::DifferentServer {
                    expected: "a",
                    presented: "new",
                },
            );
            assert!(wake.has_changed().unwrap());
            wake.borrow_and_update();
            pinned.describe_connection(&mut delayed, None, false);
            assert_eq!(delayed["oldFingerprint"], "a");
            assert_eq!(delayed["newFingerprint"], "new");
            assert_eq!(pinned.change(), Some(("a".into(), "new".into())));
            assert!(pinned.on_jump());
            assert_eq!(
                pinned.clear_fingerprint(3, false, "a", &flag).await,
                Err("stale")
            );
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
            let duplicate = changed(true).await;
            wake.borrow_and_update();
            outer.clear_fingerprint(1, true, "a", &flag).await.unwrap();
            assert!(
                wake.has_changed().unwrap(),
                "publish the clearing attempt's own state"
            );
            duplicate
                .clear_fingerprint(1, true, "a", &flag)
                .await
                .unwrap();
            assert!(
                pinned.change().is_none(),
                "a sibling still offers the old pin"
            );
            assert!(inner.change().is_some(), "the other hop must be left alone");
            for (login, reason) in [
                (&outer, "clearedPin"),
                (&pinned, "disconnected"),
                (&inner, "changed"),
            ] {
                let mut state = json!({"reason":"changed"});
                login.describe_connection(&mut state, None, true);
                assert_eq!(state["reason"], reason);
                assert_eq!(state["oldFingerprint"].is_string(), reason == "changed");
            }
            assert!(!cat.still_trusted(&host, &keys).await.unwrap());
            let mut after = json!({"jump":pinned.on_jump()});
            pinned.describe_connection(&mut after, None, false);
            assert_eq!(before, after);
            assert!(after["oldFingerprint"].is_null());
            wake.borrow_and_update();
            pinned.heard(
                false,
                moke_ssh::hooks::Report::DifferentServer {
                    expected: "b",
                    presented: "another",
                },
            );
            assert!(wake.has_changed().unwrap());
            assert_eq!(pinned.change(), Some(("b".into(), "another".into())));
            pinned.describe_connection(&mut after, None, false);
            assert_eq!(after["jump"], false);
            assert_eq!(after["newFingerprint"], "another");
            assert_eq!(
                pinned.clear_fingerprint(3, true, "a", &flag).await,
                Err("stale")
            );
            assert!(outer.change().is_none());
            // Once a later attempt was refused, neither the hop nor the record is told.
            assert!(!pinned.on_jump());
            pinned.forget();
            assert!(!pinned.on_jump());
            let forgotten = changed(false).await;
            forgotten.forget();
            assert!(forgotten.change().is_none());
            assert_eq!(
                forgotten.clear_fingerprint(1, false, "b", &flag).await,
                Err("stale")
            );
            let (bytes, _) = cat.read(Block::Trust).await.unwrap();
            assert_eq!(parse(bytes.as_ref()).unwrap(), json!({"inner:22":"b"}));
            inner.clear_fingerprint(1, false, "b", &flag).await.unwrap();
            let (bytes, _) = cat.read(Block::Trust).await.unwrap();
            assert_eq!(parse(bytes.as_ref()).unwrap(), json!({}));
            cat.delete(&card, &flag).await.unwrap();
            let mut row = json!({"reason":"changed"});
            inner.describe_connection(&mut row, None, true);
            assert_eq!(row["reason"], "missing");
            assert!(row["oldFingerprint"].is_null());
            assert_eq!(row["endpoint"], "user@inner");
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
            let mut key = cat.save_key(input, &flag, |_| async { panic!("unexpected file") }).await.unwrap();
            let preview = cat.delete_key(&key, &flag).await.unwrap();
            assert_eq!(preview["deleted"], false);
            assert_eq!(preview["users"], json!([]));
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
            key["usersRevision"] = preview["usersRevision"].clone();
            let reply = cat.delete_key(&key, &flag).await.unwrap();
            assert_eq!(reply["deleted"], false);
            assert_eq!(reply["users"][0]["address"], "outer");
            assert_eq!(reply["users"][1]["address"], "inner");
            assert!(cat.resolve(&inner).await.is_ok());
            key["usersRevision"] = reply["usersRevision"].clone();
            // Replacing a host with an identical looking one changes the
            // affected set even when the count and display labels match.
            cat.delete(&inner, &flag).await.unwrap();
            let replacement = cat
                .save(
                    &json!({"user":"u","address":"inner","jumpHostId":jump["id"]}),
                    &flag,
                )
                .await
                .unwrap();
            let changed = cat.delete_key(&key, &flag).await.unwrap();
            assert_eq!(changed["deleted"], false);
            assert_eq!(changed["users"], reply["users"]);
            assert_ne!(changed["usersRevision"], reply["usersRevision"]);
            key["usersRevision"] = changed["usersRevision"].clone();
            let mut stale = key.clone();
            stale["fingerprint"] = "another".into();
            assert_eq!(cat.delete_key(&stale, &flag).await, Err("keyChanged"));
            let old = cat.resolve(&replacement).await.unwrap();
            assert_eq!(cat.delete_key(&key, &flag).await.unwrap()["deleted"], true);
            assert_eq!(cat.directory.borrow().problem(&old), Some("conflict"));
            assert!(matches!(cat.reconnect(&old).await, Err("jumpKeyMissing")));
            assert_eq!(cat.list_keys().await.unwrap()["keys"], json!([]));
            assert!(matches!(cat.resolve(&jump).await, Err("keyMissing")));
            assert!(matches!(
                cat.resolve(&replacement).await,
                Err("jumpKeyMissing")
            ));
            assert_eq!(
                cat.list().await.unwrap()["hosts"].as_array().unwrap().len(),
                2
            );
            cat.finish().await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn a_binding_at_commit_returns_a_new_preview_without_repeating_the_delete() {
    let d = Desktop::new(Catalog::open, || {
        let mut bound = false;
        Some(Box::new(move |call, _| match call {
            StoreCall::Read { name, .. } => {
                let records = match name {
                    Block::Keys => {
                        json!([{"id":"one","fingerprint":"fp","name":"key","privateKeyPem":"private"}])
                    }
                    Block::Hosts if bound => {
                        json!([{"id":"a","host":"target","username":"user","authType":"KEY","keyId":"one"}])
                    }
                    _ => return StoreReply::Missing { version: 0 },
                };
                StoreReply::Present {
                    version: 1,
                    bytes: records.to_string().into_bytes().into(),
                }
            }
            StoreCall::Write {
                name: Block::Keys, ..
            } => {
                assert!(!bound, "a conflict must not retry the write");
                bound = true;
                StoreReply::Conflict
            }
            StoreCall::Seal { .. } => StoreReply::Sealed,
            _ => StoreReply::Refused,
        }))
    });
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let flag = AtomicBool::new(false);
            let mut key = json!({"id":"one","name":"key","fingerprint":"fp","confirm":true});
            let before = d.catalog.delete_key(&key, &flag).await.unwrap();
            assert_eq!(before["users"], json!([]));
            assert_eq!(before["deleted"], false);
            key["usersRevision"] = before["usersRevision"].clone();
            let after = d.catalog.delete_key(&key, &flag).await.unwrap();
            assert_eq!(after["deleted"], false);
            assert_eq!(after["users"][0]["address"], "target");
            assert_ne!(after["usersRevision"], before["usersRevision"]);
            d.catalog.finish().await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn transport_edits_and_restored_hosts_keep_their_protocol() {
    let d = desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), transport_checks(&d))
            .await
            .unwrap();
    })
}

async fn transport_checks(d: &Desktop) {
    let cat = &d.catalog;
    let cancel = AtomicBool::new(false);
    let mosh = cat
        .save(
            &json!({"user":"u","address":"example.invalid","protocol":"mosh","tmux":true,
                "startupCommand":"start","loginCommand":"hello","forwardPorts":"1234"}),
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(mosh["port"], 22);
    let previous = cat.resolve(&mosh).await.unwrap();
    assert!(previous.uses_mosh() && !previous.target.host.telnet);
    let connected = Login::new(
        d.port.clone(),
        previous.clone(),
        1,
        cat.clone(),
        Default::default(),
        |_, _| panic!("background prompt"),
    );
    assert!(matches!(
        connected
            .reply(
                request(d),
                HostRequest::Authenticated { approval: None },
                u64::MAX
            )
            .await,
        HostAnswer::Done
    ));
    for background in [connected.guard(), connected] {
        let mut id = request(d);
        id.owner.serial = background.attempt;
        id.generation = 2;
        let answer = background
            .reply(id, HostRequest::Authenticate { jump: false }, u64::MAX)
            .await;
        if background.cleanup {
            assert!(matches!(answer, HostAnswer::Failed));
        } else {
            assert!(matches!(answer, HostAnswer::AuthInput));
        }
    }
    let mut edit = json!({"source":"saved","id":mosh["id"],"revision":mosh["revision"],
                "address":"example.invalid","protocol":"telnet","telnetCharset":"GB18030",
                "telnetBackspace":"CTRL_H","tmux":false,"loginCommand":"manual"});
    let telnet = cat.save(&edit, &cancel).await.unwrap();
    assert_eq!(telnet["port"], 23);
    assert_eq!(telnet["auth"], "none");
    assert_eq!(telnet["user"], "");
    assert_eq!(telnet["startupCommand"], "");
    assert_eq!(telnet["forwardPorts"], "");
    assert!(matches!(cat.reconnect(&previous).await, Err("conflict")));
    let host = cat.resolve(&telnet).await.unwrap();
    assert!(host.target.host.telnet && !host.uses_mosh());
    let link = d.sessions.first(host.clone()).await.unwrap();
    assert!(!link.enabled);
    let coding = host.telnet_coding(&host.card).unwrap();
    assert_eq!(coding.charset, moke_kernel::session::TelnetCharset::Gb18030);
    assert_eq!(
        coding.backspace,
        moke_kernel::session::TelnetBackspace::CtrlH
    );
    let login = Login::new(
        d.port.clone(),
        host,
        1,
        cat.clone(),
        Default::default(),
        |_, _| panic!("unexpected prompt"),
    );
    let answer = login
        .reply(request(d), HostRequest::Prepare, u64::MAX)
        .await;
    assert!(
        matches!(answer,HostAnswer::Commands{startup:None,login,trust_wait:false} if login=="manual")
    );
    assert!(matches!(
        login
            .reply(
                request(d),
                HostRequest::Authenticate { jump: false },
                u64::MAX
            )
            .await,
        HostAnswer::Failed
    ));
    assert_eq!(
        cat.save(
            &json!({"user":"u","address":"target","jumpHostId":telnet["id"]}),
            &cancel
        )
        .await,
        Err("jumpUnsupported")
    );
    edit["revision"] = telnet["revision"].clone();
    edit["telnetCharset"] = "unknown".into();
    assert_eq!(cat.save(&edit, &cancel).await, Err("invalid"));
    cat.finish().await;
}

#[test]
fn live_mosh_rechecks_only_the_route_while_restart_checks_launch_settings() {
    let d = desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), check_live_route(&d))
            .await
            .unwrap();
    })
}

async fn check_live_route(d: &Desktop) {
    let cat = &d.catalog;
    let flag = AtomicBool::new(false);
    let jump = cat
        .save(&json!({"address":"jump","user":"user"}), &flag)
        .await
        .unwrap();
    for (change, live) in [
        (json!({"loginCommand":"run"}), true),
        (json!({"forwardPorts":"8080"}), true),
        (json!({"startupCommand":"hello"}), true),
        (json!({"tmux":true}), true),
        (json!({"address":"elsewhere"}), false),
        (json!({"port":2200}), false),
        (json!({"user":"other"}), false),
        (json!({"auth":"agent"}), false),
        (json!({"jumpHostId":jump["id"]}), false),
        (json!({"protocol":"ssh"}), false),
    ] {
        let mut edit = json!({"address":"node","user":"user","protocol":"mosh"});
        let card = cat.save(&edit, &flag).await.unwrap();
        let original = cat.resolve(&card).await.unwrap();
        for k in ["id", "revision", "source"] {
            edit[k] = card[k].clone();
        }
        edit.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        cat.save(&edit, &flag).await.unwrap();
        let login = Login::new(
            d.port.clone(),
            original.clone(),
            1,
            cat.clone(),
            Default::default(),
            |_, _| panic!("unexpected question"),
        );
        for owner in [login.guard(), login] {
            let mut id = request(d);
            id.owner.serial = owner.attempt;
            let check = owner
                .reply(
                    id,
                    HostRequest::Route {
                        jump: false,
                        approval: None,
                    },
                    u64::MAX,
                )
                .await;
            assert_eq!(matches!(check, HostAnswer::Route { .. }), live, "{change}");
        }
        assert!(
            matches!(cat.reconnect(&original).await, Err("conflict")),
            "{change}"
        );
    }
    cat.finish().await;
}

#[test]
fn rejected_saved_password_prompts_next_time_only_for_the_rejected_hop() {
    let d = desktop_with_hosts(
        json!({}),
        json!([
            {"id":"via","host":"jump","username":"outer","password":"first"},
            {"id":"target","host":"node","username":"inner","password":"second","jumpHostId":"via","useMosh":true}
        ]),
    );
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), check_rejected_password(&d))
            .await
            .unwrap();
    })
}

async fn check_rejected_password(d: &Desktop) {
    let cat = &d.catalog;
    save_passwords(d, &["first", "second"]).await;
    let list = cat.list().await.unwrap();
    let host = cat.resolve(&list["hosts"][1]).await.unwrap();
    let login = Login::new(
        d.port.clone(),
        host.clone(),
        1,
        cat.clone(),
        Default::default(),
        |_, _| panic!("unexpected question"),
    );
    let password = |jump| HostRequest::Authenticate { jump };
    let first = login.reply(request(d), password(true), u64::MAX).await;
    assert!(matches!(first, HostAnswer::Password {value} if value=="first"));
    assert_eq!(login.failure(Some(&moke_ssh::SshError::AuthFailed)), "auth");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let next = Login::new(
        d.port.clone(),
        host,
        2,
        cat.clone(),
        Default::default(),
        move |event, value| {
            if event == "ask" {
                tx.send(value).unwrap();
            }
        },
    );
    let mut id = request(d);
    id.owner.serial = 2;
    let pending = next.reply(id, password(true), u64::MAX);
    tokio::pin!(pending);
    let question = tokio::select! {
        _=&mut pending=>panic!("retried the rejected password"),
        result=rx.recv()=>result.unwrap(),
    };
    assert_eq!(question["jump"], true);
    next.answer(2, id.generation, Prompt::Password("new".to_string().into()))
        .unwrap();
    assert!(matches!(pending.await,HostAnswer::Password{value} if value=="new"));
    id.generation += 1;
    assert!(
        matches!(next.reply(id,password(false),u64::MAX).await,HostAnswer::Password{value} if value=="second")
    );
    let unknown = moke_ssh::SshError::Io {
        kind: moke_ssh::IoKind::UnknownHost,
    };
    assert_eq!(next.open_failure("", Some(&unknown)), "unknownHost");
    id.generation += 1;
    assert!(matches!(
        next.reply(id, HostRequest::Authenticated { approval: None }, u64::MAX)
            .await,
        HostAnswer::FormAnswered
    ));
    assert_eq!(next.open_failure("", Some(&unknown)), "moshResolve");
    assert_eq!(next.open_failure("MoshTimeout", None), "moshTimeout");
    cat.finish().await;
}

#[test]
fn mosh_control_demands_the_right_kind_of_input() {
    let d = desktop_with_hosts(
        json!({}),
        json!([
            {"id":"saved","host":"node","username":"test","password":"one","useMosh":true}
        ]),
    );
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), check_credentials(&d))
            .await
            .unwrap();
    });
}

/// As the form saves them, for the route as it is.
async fn save_passwords(d: &Desktop, passwords: &[&str]) {
    for (host, password) in passwords.iter().enumerate() {
        let card = d.catalog.list().await.unwrap()["hosts"][host].clone();
        let mut fields = json!({"tmux":false});
        for key in ["source", "id", "revision", "address", "port", "user", "auth"] {
            fields[key] = card[key].clone();
        }
        let password = Some(password.to_string().into());
        let flag = AtomicBool::new(false);
        let saved = d.catalog.save_with(&fields, password, &flag).await;
        assert_eq!(saved.unwrap()["passwordSaved"], true);
    }
}

async fn check_credentials(d: &Desktop) {
    let cat = &d.catalog;
    save_passwords(d, &["one"]).await;
    let card = cat.list().await.unwrap()["hosts"][0].clone();
    let host = cat.resolve(&card).await.unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let login = |attempt| {
        let tx = tx.clone();
        Login::new(
            d.port.clone(),
            host.clone(),
            attempt,
            cat.clone(),
            Default::default(),
            move |event, value| {
                if event == "ask" || event == "controlRequired" {
                    tx.send((event, value)).unwrap();
                }
            },
        )
    };
    let auth = HostRequest::Authenticate { jump: false };
    let accepted = HostRequest::Authenticated { approval: None };
    let mut id = request(d);
    let first = login(1);
    assert!(matches!(
        first.reply(id, auth.clone(), u64::MAX).await,
        HostAnswer::Password { .. }
    ));
    first.failure(Some(&moke_ssh::SshError::AuthFailed));
    id.owner.serial = 2;
    let second = login(2);
    let expected = second.reply(id, auth.clone(), u64::MAX);
    tokio::pin!(expected);
    let (event, ask) = tokio::select! {
        _=&mut expected=>panic!("expected a question"),
        some=rx.recv()=>some.unwrap(),
    };
    assert_eq!(event, "ask");
    second
        .answer(
            2,
            ask["ask"].as_u64().unwrap(),
            Prompt::Password("one".to_string().into()),
        )
        .unwrap();
    assert!(matches!(expected.await, HostAnswer::Password { .. }));
    assert!(!cat.rejected_passwords.lock().unwrap().is_empty());
    id.generation += 1;
    assert!(matches!(
        second.reply(id, accepted.clone(), u64::MAX).await,
        HostAnswer::FormAnswered
    ));
    assert!(cat.rejected_passwords.lock().unwrap().is_empty());
    let third = login(3);
    id.owner.serial = 3;
    assert!(
        matches!(third.reply(id,auth.clone(),u64::MAX).await,HostAnswer::Password{value} if value=="one")
    );
    third.failure(Some(&moke_ssh::SshError::AuthFailed));
    {
        let mut guard = cat.writes.lock().await;
        let mut saved = cat.hosts(&guard).await.unwrap().0.remove(0);
        let base = encoded(&saved);
        saved.record.password = "two".into();
        cat.submit(
            &mut guard,
            StoreEdit::HostPut {
                entry: encoded(&saved),
                editing: true,
                base: Some(base),
            },
            &AtomicBool::new(false),
        )
        .await
        .unwrap();
    }
    id.owner.serial = 4;
    let fourth = login(4);
    assert!(
        matches!(fourth.reply(id,auth,u64::MAX).await,HostAnswer::Password{value} if value=="two")
    );
    assert!(cat.rejected_passwords.lock().unwrap().is_empty());
    id.generation += 1;
    assert!(matches!(
        fourth.reply(id, accepted, u64::MAX).await,
        HostAnswer::Done
    ));
    id.generation += 1;
    let verify = HostRequest::Verify {
        jump: false,
        algorithm: "key".into(),
        fingerprint: "unknown".into(),
        legacy: None,
    };
    assert!(matches!(
        fourth.reply(id, verify, u64::MAX).await,
        HostAnswer::Failed
    ));
    assert!(rx.try_recv().is_err());
    fourth.control_login_needed(&moke_ssh::SshError::AuthInput);
    let (event, notice) = rx.try_recv().unwrap();
    assert_eq!(event, "controlRequired");
    assert_eq!(notice["challenge"], true);
    cat.finish().await;
}

// Use a real session request so the store sees the kernel's single-use proof.
fn verify_write(trust: Value, outcome: Write) -> (bool, bool, Vec<Value>, Value) {
    use moke_kernel::session::Membership;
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
            d.control.register(login.clone());
            let seed = trust::seed(&login);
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
            d.control.unregister(op.serial);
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

#[test]
fn a_plain_shell_requires_the_explicit_choice_and_the_original_connection() {
    let d = desktop(json!({"node:22":"original"}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(8), async {
            d.port.tmux_start().await.unwrap();
            let card = d
                .catalog
                .save(
                    &json!({"address":"node","user":"test","tmux":true}),
                    &AtomicBool::new(false),
                )
                .await
                .unwrap();
            let host = d.catalog.resolve(&card).await.unwrap();
            let login = Login::new(
                d.port.clone(),
                host.clone(),
                4,
                d.catalog.clone(),
                Default::default(),
                |_, _| panic!("unexpected prompt"),
            );
            let keys = moke_ssh::HostKeys {
                target: "original".into(),
                jump: None,
            };
            let old = d
                .sessions
                .register(
                    host.clone(),
                    moke_domain::TmuxIntent::None,
                    Some(keys.clone()),
                    None,
                    false,
                )
                .await
                .unwrap();
            let select = |args: Value, reason: &str| {
                Retry::requested(&args, Some(&login), Some(&old), reason)
            };
            let mut row = json!({"reason":"remoteUnsupported"});
            login.describe_connection(&mut row, Some(&old), true);
            assert_eq!(row["alternative"], "shell");
            let use_shell = json!({"useShell":true, "attempt":4});
            assert_eq!(select(use_shell.clone(), "refused"), Err("stale"));
            assert_eq!(
                select(json!({"useShell":true, "attempt":3}), "remoteUnsupported"),
                Err("stale")
            );
            assert_eq!(
                select(json!({"useSsh":true, "attempt":4}), "remoteUnsupported"),
                Err("stale")
            );
            assert_eq!(
                select(
                    json!({"useShell":true, "useSsh":true, "attempt":4}),
                    "remoteUnsupported"
                ),
                Err("invalid")
            );
            for (args, plain) in [(json!({}), false), (use_shell, true)] {
                let retry = select(args, "remoteUnsupported").unwrap();
                let next = d
                    .sessions
                    .open_link(host.clone(), Some(&old), retry.plain_reason())
                    .await
                    .unwrap();
                assert_eq!(next.plain_shell(), plain);
                assert_eq!(next.options().unwrap().observer.is_none(), plain);
                assert_eq!(next.verified_keys(), Some(&keys));
                if plain {
                    let again = d
                        .sessions
                        .open_link(host.clone(), Some(&next), None)
                        .await
                        .unwrap();
                    assert!(
                        again.pending(),
                        "a failed fallback must retry remote sessions"
                    );
                    assert!(again.options().unwrap().observer.is_some());
                    d.sessions.close(&again).await;
                    use crate::restore::{Destination, Remote};
                    assert!(Remote::capture(&next).destination == Destination::Pending);
                    assert!(!next.observe_output(false));
                    assert!(!next.keep_shell());
                    assert!(next.observe_output(true));
                    assert!(!next.observe_output(true));
                    assert!(Remote::capture(&next).destination == Destination::Shell);
                    let again = d
                        .sessions
                        .open_link(host.clone(), Some(&next), None)
                        .await
                        .unwrap();
                    assert!(again.plain_shell());
                    assert!(again.options().unwrap().observer.is_none());
                    d.sessions.close(&again).await;
                }
                d.sessions.close(&next).await;
            }
            let mosh = d
                .catalog
                .save(
                    &json!({"address":"remote","user":"test","protocol":"mosh","tmux":true}),
                    &AtomicBool::new(false),
                )
                .await
                .unwrap();
            let original = d.catalog.resolve(&mosh).await.unwrap();
            let ssh = d
                .catalog
                .opening(&mosh, Some(&original), Retry::Ssh)
                .await
                .unwrap();
            assert!(!ssh.uses_mosh());
            let via_ssh = d
                .sessions
                .register(
                    ssh.clone(),
                    moke_domain::TmuxIntent::None,
                    Some(keys.clone()),
                    None,
                    false,
                )
                .await
                .unwrap();
            let login = Login::new(
                d.port.clone(),
                ssh.clone(),
                5,
                d.catalog.clone(),
                Default::default(),
                |_, _| panic!("unexpected prompt"),
            );
            let retry = Retry::requested(
                &json!({"attempt":5,"useShell":true}),
                Some(&login),
                Some(&via_ssh),
                "remoteUnsupported",
            )
            .unwrap();
            let host = d.catalog.opening(&mosh, Some(&ssh), retry).await.unwrap();
            let shell = d
                .sessions
                .open_link(host, Some(&via_ssh), retry.plain_reason())
                .await
                .unwrap();
            assert!(!shell.host.uses_mosh(), "retry the failed SSH connection");
            assert_eq!(shell.verified_keys(), Some(&keys));
            assert!(shell.options().unwrap().observer.is_none());
            d.sessions.close(&shell).await;
            d.sessions.close(&via_ssh).await;
            assert!(
                d.catalog
                    .opening(&mosh, Some(&ssh), Retry::Usual)
                    .await
                    .unwrap()
                    .uses_mosh()
            );
            let mut unproven = json!({"reason":"changed"});
            login.describe_connection(&mut unproven, None, true);
            assert_eq!(unproven["reason"], "changed", "no pin was cleared");
            d.sessions.close(&old).await;
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn a_connection_is_called_outdated_only_if_a_reconnect_would_refuse_it() {
    let d = trust::routed_desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let cat = &d.catalog;
            let flag = AtomicBool::new(false);
            #[derive(Debug)]
            enum Edit {
                Direct,
                Target,
                Jump,
            }
            use Edit::*;
            let mut mismatches = Vec::new();
            for (edit_at, change, rejected, endpoint) in [
                (Direct, json!({"name":"renamed"}), false, false),
                (Direct, json!({"address":"elsewhere"}), true, true),
                (Direct, json!({"port":2222}), true, true),
                (Direct, json!({"user":"another"}), true, true),
                (Direct, json!({"protocol":"mosh"}), true, false),
                (Direct, json!({"networkId":"first"}), true, false),
                (Direct, json!({"jumpHostId":"one"}), true, false),
                (Direct, json!({"auth":"agent"}), true, false),
                (Direct, json!({"tmux":true}), true, false),
                (Direct, json!({"startupCommand":"pwd"}), true, false),
                (Direct, json!({"loginCommand":"pwd"}), true, false),
                (Direct, json!({"forwardPorts":"8080"}), true, false),
                (Direct, Value::Null, true, true),
                (Target, json!({"jumpHostId":""}), true, false),
                (Target, json!({"networkId":"second"}), false, false),
                (Jump, json!({"name":"renamed"}), false, false),
                (Jump, json!({"protocol":"mosh"}), false, false),
                (Jump, json!({"protocol":"telnet"}), true, false),
                (Jump, json!({"port":2222}), true, false),
                (Jump, json!({"networkId":"first"}), true, false),
                (Jump, json!({"auth":"agent"}), true, false),
                (Jump, Value::Null, true, false),
            ] {
                let mut outer = json!({"user":"outer","address":"jump"});
                let first = cat.save(&outer, &flag).await.unwrap();
                let mut inner = json!({"user":"inner","address":"node"});
                if !matches!(edit_at, Direct) {
                    inner["jumpHostId"] = first["id"].clone();
                }
                let card = cat.save(&inner, &flag).await.unwrap();
                let host = cat.resolve(&card).await.unwrap();
                let (edit, old) = if matches!(edit_at, Jump) {
                    (&mut outer, &first)
                } else {
                    (&mut inner, &card)
                };
                if let Some(fields) = change.as_object() {
                    for key in ["id", "source", "revision"] {
                        edit[key] = old[key].clone();
                    }
                    edit.as_object_mut().unwrap().extend(fields.clone());
                    cat.save(edit, &flag).await.unwrap();
                } else {
                    cat.delete(old, &flag).await.unwrap();
                }
                cat.list().await.unwrap();
                let login = Login::new(
                    d.port.clone(),
                    host.clone(),
                    1,
                    cat.clone(),
                    Default::default(),
                    |_, _| panic!("unexpected prompt"),
                );
                let mut row = json!({"reason":"disconnected"});
                login.describe_connection(&mut row, None, true);
                let refused = cat.reconnect(&host).await.is_err();
                let withdrawn = matches!(row["reason"].as_str(), Some("missing" | "conflict"));
                if refused != rejected
                    || withdrawn != refused
                    || row["endpoint"].is_string() != endpoint
                {
                    mismatches.push(format!("{edit_at:?} {change} refused={refused} {row}"));
                }
            }
            assert!(mismatches.is_empty(), "{mismatches:#?}");
            cat.finish().await;
        })
        .await
        .unwrap();
    });
}
