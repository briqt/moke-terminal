// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::session::{Membership, Seed, Text};

pub(super) fn seed(login: &Login) -> Seed {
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

fn routed_desktop(trust: Value) -> Desktop {
    let networks = ["first", "second"].map(|id| {
        json!({"id":id, "name":id, "kind":"PROXY", "proxyType":"SOCKS5",
               "proxyHost":"relay.invalid", "proxyPort":1080})
    });
    store_desktop(
        trust,
        json!([
            {"id":"one","host":"node","port":2200,"username":"user","password":"sample","networkId":"first"},
            {"id":"two","host":"node","port":2200,"username":"user","password":"sample","networkId":"second"},
            {"id":"via","host":"inside","port":2200,"username":"user","password":"sample","jumpHostId":"one","networkId":"second"}
        ]),
        Write::Persist {
            networks: json!(networks),
        },
    )
}

async fn pins(d: &Desktop) -> Value {
    let (bytes, _) = d.catalog.read(Block::Trust).await.unwrap();
    parse(bytes.as_ref()).unwrap()
}

// Exercise the session proof, desktop prompt, durable store and credential
// request in order. Stop the connector at the first rejected handshake.
async fn connect(
    d: &Desktop,
    serial: u64,
    id: &str,
    hops: &'static [(bool, &'static str)],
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
    d.register(login.clone());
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
                prompts.push(event["jump"].as_bool().unwrap());
                login.answer(serial, event["ask"].as_u64().unwrap(), Prompt::Trust(true)).unwrap();
            }
            result = &mut done => break result.unwrap(),
        }
    };
    d.unregister(serial);
    (login, prompts, count)
}

#[test]
fn pins_are_separate_for_the_same_endpoint_on_two_networks() {
    let d = routed_desktop(json!({}));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            save_passwords(&d, &["sample"; 3]).await;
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
            save_passwords(&d, &["sample"; 3]).await;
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
            save_passwords(&d, &["sample"; 3]).await;
            let (direct, asked, count) = connect(&d, 1, "one", &[(false, "global")]).await;
            assert_eq!(count, 0);
            assert!(asked.is_empty());
            assert_eq!(direct.change(), Some(("private".into(), "global".into())));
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
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}
