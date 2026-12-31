// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::session::{Membership, Seed, Text};

pub(crate) fn seed(login: &Login) -> Seed {
    Seed {
        id: format!("verify-{}", login.attempt),
        target: login.host.target.clone(),
        epoch: login.host.epoch,
        text: Text {
            connecting: String::new(),
            failed: String::new(),
            errors: Default::default(),
            disconnected: String::new(),
            normal: String::new(),
            interrupted: String::new(),
            command_exit: String::new(),
        },
        size: moke_vt::Size {
            cols: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        },
        cursor: 0,
        palette: None,
        history: 100,
        forwards: vec![],
    }
}

pub(super) fn routed_desktop(trust: Value) -> Desktop {
    let proxy = |id| {
        json!({"id":id, "name":id, "kind":"PROXY", "proxyType":"SOCKS5",
               "proxyHost":"relay.invalid", "proxyPort":1080})
    };
    let networks = json!([
        proxy("first"),
        proxy("second"),
        {"id":"tailnet", "name":"tailnet", "kind":"TAILSCALE"}
    ]);
    store_desktop(
        trust,
        json!([
            {"id":"one","host":"node","port":2200,"username":"user","password":"sample","networkId":"first"},
            {"id":"two","host":"node","port":2200,"username":"user","password":"sample","networkId":"second"},
            {"id":"via","host":"inside","port":2200,"username":"user","password":"sample","jumpHostId":"one","networkId":"second"},
            {"id":"peer","host":"node","port":2200,"username":"user","password":"sample","networkId":"tailnet"},
            {"id":"past","host":"inside","port":2200,"username":"user","password":"sample","jumpHostId":"peer"}
        ]),
        Write::Persist { networks },
    )
}

async fn pins(d: &Desktop) -> Value {
    d.catalog.pins().await
}

// Exercise the session proof, desktop prompt, durable store and credential
// request in order. Stop the connector at the first rejected handshake.
async fn connect(
    d: &Desktop,
    serial: u64,
    id: &str,
    hops: &'static [(bool, &'static str)],
) -> (Arc<Login>, Vec<bool>, usize) {
    connect_while(d, serial, id, hops, async || {}).await
}

/// `meanwhile` happens while the question about a key is open.
async fn connect_while(
    d: &Desktop,
    serial: u64,
    id: &str,
    hops: &'static [(bool, &'static str)],
    meanwhile: impl AsyncFn(),
) -> (Arc<Login>, Vec<bool>, usize) {
    let list = d.catalog.list().await.unwrap();
    let card = list["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["id"] == id)
        .unwrap();
    let host = d.catalog.resolve(card).await.unwrap();
    let op = OperationId {
        serial,
        ..request(d).owner
    };
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let login = Login::new(
        d.port.clone(),
        host,
        serial,
        d.catalog.clone(),
        Default::default(),
        move |event, data| {
            if event == "ask" {
                tx.send(data).unwrap();
            }
        },
    );
    d.control.register(login.clone());
    let (tx, mut done) = tokio::sync::oneshot::channel();
    let admitted = d
        .port
        .open_session(
            op,
            seed(&login),
            Membership::Absent,
            Box::new(move |opening| {
                Box::pin(async move {
                    let mut credentials = 0;
                    for &(jump, fp) in hops {
                        let reply = opening
                            .platform
                            .ask(HostRequest::Verify {
                                jump,
                                algorithm: "ssh-ed25519".into(),
                                fingerprint: fp.into(),
                                legacy: None,
                            })
                            .await;
                        if !matches!(
                            reply,
                            Ok(HostAnswer::Verified {
                                trusted: true,
                                changed: false,
                                ..
                            })
                        ) {
                            break;
                        }
                        let reply = opening
                            .platform
                            .ask(HostRequest::Authenticate { jump })
                            .await;
                        assert!(
                            matches!(reply, Ok(HostAnswer::Password { value }) if value == "sample")
                        );
                        credentials += 1;
                    }
                    let _ = tx.send(credentials);
                    Err(moke_ssh::SshError::Cancelled.into())
                })
            }),
        )
        .await
        .unwrap();
    assert_eq!(admitted, Admission::Accepted);
    let mut prompts = vec![];
    let count = loop {
        tokio::select! {
            Some(event) = events.recv() => {
                assert_eq!(event["kind"], "trust");
                let jump = event["jump"].as_bool().unwrap();
                if id == "via" {
                    assert_eq!(event["networkName"].as_str(), jump.then_some("first"));
                }
                prompts.push(jump);
                meanwhile().await;
                login.answer(serial, event["ask"].as_u64().unwrap(), Prompt::Trust(true)).unwrap();
            }
            result = &mut done => break result.unwrap(),
        }
    };
    d.control.unregister(serial);
    (login, prompts, count)
}

#[test]
fn pins_are_separate_for_the_same_endpoint_on_two_networks() {
    let d = routed_desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            save_passwords(&d, &["sample"; 5]).await;
            for (serial, card, fp) in [
                (1, "one", &[(false, "one")]),
                (2, "two", &[(false, "two")]),
                (3, "one", &[(false, "one")]),
            ] {
                let (_, asked, count) = connect(&d, serial, card, fp).await;
                assert_eq!(asked, if serial == 3 { vec![] } else { vec![false] });
                assert_eq!(count, 1);
            }
            assert_eq!(
                pins(&d).await,
                json!({"first/node:2200":"one","second/node:2200":"two"})
            );
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn only_the_first_hop_uses_the_network_pin() {
    let d = routed_desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            save_passwords(&d, &["sample"; 5]).await;
            let (_, asked, count) =
                connect(&d, 1, "via", &[(true, "outer"), (false, "inner")]).await;
            assert_eq!(asked, [true, false]);
            assert_eq!(count, 2);
            assert_eq!(
                pins(&d).await,
                json!({"first/node:2200":"outer","inside:2200":"inner"})
            );
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn matching_global_pin_cannot_authorize_a_conflicting_network() {
    let keep = json!({"node:2200":"global","second/node:2200":"other","inside:2200":"inner"});
    let mut trust = keep.clone();
    trust["first/node:2200"] = "private".into();
    let d = routed_desktop(trust);
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            save_passwords(&d, &["sample"; 5]).await;
            let (direct, asked, count) = connect(&d, 1, "one", &[(false, "global")]).await;
            assert_eq!(count, 0);
            assert!(asked.is_empty());
            assert_eq!(direct.change(), Some(("private".into(), "global".into())));
            let active = Login::new(
                d.port.clone(),
                direct.host.clone(),
                8,
                d.catalog.clone(),
                Default::default(),
                |_, _| panic!("unexpected prompt"),
            );
            let mut id = request(&d);
            id.owner.serial = active.attempt;
            assert!(matches!(
                active
                    .reply(id, HostRequest::Authenticated { approval: None }, u64::MAX)
                    .await,
                HostAnswer::Done
            ));
            let (jump, asked, count) = connect(&d, 2, "via", &[(true, "global")]).await;
            assert_eq!(count, 0);
            assert!(asked.is_empty());
            assert_eq!(jump.change(), direct.change());
            jump.clear_fingerprint(2, true, "private", &AtomicBool::new(false))
                .await
                .unwrap();
            assert_eq!(pins(&d).await, keep);
            // The saved password was there to be sent, once the key is trusted.
            let (_, asked, count) = connect(&d, 3, "one", &[(false, "global")]).await;
            assert_eq!((asked, count), (vec![false], 1));
            let mut row = json!({"reason":"changed"});
            direct.describe_connection(&mut row, None, true);
            assert_eq!(row["reason"], "disconnected");
            assert!(row["oldFingerprint"].is_null());
            let flag = AtomicBool::new(false);
            assert_eq!(
                direct.clear_fingerprint(1, false, "private", &flag).await,
                Err("stale")
            );

            // A secondary connection still compares with the original server.
            // The other tab already trusted the new one before this report.
            active.heard(
                false,
                moke_ssh::hooks::Report::DifferentServer {
                    expected: "private",
                    presented: "global",
                },
            );
            let wake = d.catalog.comparison_changes();
            let before = *d.catalog.writes.lock().await;
            assert_eq!(
                active.clear_fingerprint(8, false, "private", &flag).await,
                Ok(())
            );
            assert!(wake.has_changed().unwrap());
            assert!(active.change().is_none());
            assert_eq!(*d.catalog.writes.lock().await, before);
            assert_eq!(pins(&d).await["first/node:2200"], "global");

            // Even if the original key later returns, an old comparison must
            // not clear a new trust decision about that key.
            let (back, _, _) = connect(&d, 4, "one", &[(false, "private")]).await;
            back.clear_fingerprint(4, false, "global", &flag)
                .await
                .unwrap();
            let (_, asked, count) = connect(&d, 5, "one", &[(false, "private")]).await;
            assert_eq!((asked, count), (vec![false], 1));
            assert_eq!(
                direct.clear_fingerprint(1, false, "private", &flag).await,
                Err("stale")
            );
            assert_eq!(pins(&d).await["first/node:2200"], "private");
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}

#[test]
fn a_network_that_changes_during_the_question_gets_no_pin_and_no_password() {
    let d = routed_desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            let flag = AtomicBool::new(false);
            let network = async |id: &str| {
                let list = d.catalog.network_list().await.unwrap();
                let mut rows = list["items"].as_array().unwrap().iter();
                rows.find(|n| n["id"] == id).unwrap().clone()
            };
            let port = std::cell::Cell::new(1080);
            let moved = async || {
                port.set(port.get() + 1);
                let old = network("first").await;
                let args = json!({
                    "id":"first", "stamp":old["stamp"], "name":"first", "kind":"PROXY",
                    "proxyType":"SOCKS5", "proxyHost":"relay.invalid",
                    "proxyPort":port.get(), "username":""
                });
                let secret = Default::default();
                let saved = d.catalog.save_network(&d.network, &args, secret, &flag);
                saved.await.unwrap();
                assert_ne!(network("first").await["stamp"], old["stamp"]);
            };
            let signed_out = async || {
                let old = network("tailnet").await;
                // The identity changes first. No helper runs here to confirm the
                // rest.
                let result = d.catalog.retire_network(&old, true, &flag).await;
                assert_eq!(result, Err("unconfirmed"));
                assert_ne!(network("tailnet").await["stamp"], old["stamp"]);
            };
            let list = d.catalog.list().await.unwrap();
            let mut original = Vec::new();
            for card in list["hosts"].as_array().unwrap() {
                original.push(d.catalog.resolve(card).await.unwrap());
            }
            let direct = &[(false, "key")];
            let jump = &[(true, "key"), (false, "inner")];
            save_passwords(&d, &["sample"; 5]).await;
            let outcomes = [
                connect_while(&d, 1, "one", direct, moved).await,
                connect_while(&d, 2, "via", jump, moved).await,
                connect_while(&d, 3, "peer", direct, signed_out).await,
                connect_while(&d, 4, "past", jump, signed_out).await,
            ];
            for ((_, asked, count), jump) in outcomes.iter().zip([false, true, false, true]) {
                assert_eq!((asked.as_slice(), *count), (&[jump][..], 0));
            }
            for host in original {
                let refused = host.target.host.id != "two";
                let login = Login::new(
                    d.port.clone(),
                    host.clone(),
                    10,
                    d.catalog.clone(),
                    Default::default(),
                    |_, _| {},
                );
                let mut row = json!({"reason":"disconnected"});
                login.describe_connection(&mut row, None, true);
                assert_eq!(
                    row["reason"] == "conflict",
                    refused,
                    "{}",
                    host.target.host.id
                );
                assert_eq!(d.catalog.reconnect(&host).await.is_err(), refused);
                assert!(row["endpoint"].is_null());
            }
            assert_eq!(pins(&d).await, json!({}));
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}
