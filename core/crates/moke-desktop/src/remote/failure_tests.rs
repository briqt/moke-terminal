// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a session says about a connection that fails.
use super::{prompt_tests::desktop_with_hosts, *};
use crate::control::Desktop;
use moke_kernel::session::{HISTORY, Seed, Text};
use moke_ssh::{IoKind, SshError, hooks::Fault};
use std::{io, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LIMIT: Duration = Duration::from_secs(20);

fn seed(host: &Host) -> Seed {
    Seed {
        id: String::new(),
        target: host.target.clone(),
        epoch: 0,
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
        history: HISTORY,
        forwards: Vec::new(),
    }
}

fn login(d: &Desktop, host: Host, attempt: u64) -> Arc<Login> {
    Login::new(
        d.port.clone(),
        host,
        attempt,
        d.catalog.clone(),
        Default::default(),
        |_, _| {},
    )
}

/// The code and the detail once the first saved host failed to open.
async fn open(d: &Desktop, attempt: u64) -> (&'static str, Option<String>) {
    let list = d.catalog.list().await.unwrap();
    let host = d.catalog.resolve(&list["hosts"][0]).await.unwrap();
    let login = login(d, host.clone(), attempt);
    let link = d.sessions.first(host.clone()).await.unwrap();
    d.sessions.adopt(&link);
    let _inbox = d.listen(OperationId {
        instance: d.port.instance(),
        serial: attempt,
    });
    let session = d
        .open_remote(login.clone(), &link, seed(&host))
        .await
        .unwrap();
    let mut after = 0;
    let last = loop {
        let now = session.next(after).await.unwrap();
        after = now.through;
        if now.stage.terminal() {
            break now;
        }
    };
    let error = last.failure.as_ref();
    let code = login.open_failure(&last.failure_key, error);
    assert!(login.detail().is_none());
    login.closed(error);
    let outcome = (code, login.detail());
    d.sessions.close(&link).await;
    outcome
}

#[test]
fn a_failed_connection_names_its_cause_and_keeps_the_original_words() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let d = desktop_with_hosts(
        json!({}),
        json!([{"id":"h","host":"127.0.0.1","port":port,"username":"u"}]),
    );
    d.handle().block_on(async {
        let run = async {
            d.port.tmux_start().await.unwrap();
            taken.set_nonblocking(true).unwrap();
            let listener = tokio::net::TcpListener::from_std(taken).unwrap();
            // A server that breaks the protocol, then one that hangs up.
            let serve = async {
                let (mut socket, _) = listener.accept().await.unwrap();
                socket.write_all(b"SSH-2.0-broken\r\n").await.unwrap();
                socket.write_all(&[0xff; 64]).await.unwrap();
                // Wait for the client to give up.
                let _ = socket.read_to_end(&mut Vec::new()).await;
                drop(listener.accept().await.unwrap());
                drop(listener);
            };
            let connect = async {
                let broken = open(&d, 1).await;
                let closed = open(&d, 2).await;
                (broken, closed)
            };
            let ((), (broken, closed)) = tokio::join!(serve, connect);
            assert_eq!(broken.0, "protocol", "{broken:?}");
            assert!(broken.1.is_some());
            assert_eq!(closed.0, "reset", "{closed:?}");
            let (code, detail) = open(&d, 3).await;
            assert_eq!(code, "hostRefused");
            // With the number that the system gives it.
            assert!(detail.unwrap().contains("os error"));
            d.catalog.finish().await;
        };
        tokio::time::timeout(LIMIT, run).await.unwrap()
    })
}

#[test]
fn each_failure_of_a_hop_has_a_sentence_of_its_own() {
    let d = desktop_with_hosts(
        json!({}),
        json!([
            {"id":"via","host":"jump","username":"u"},
            {"id":"ssh","host":"node","username":"u","jumpHostId":"via"},
            {"id":"telnet","host":"node","hostProtocol":"TELNET"}
        ]),
    );
    d.handle().block_on(async {
        let run = async {
            let list = d.catalog.list().await.unwrap();
            let failed = |kind| SshError::Io { kind };
            let refused = io::Error::from(io::ErrorKind::ConnectionRefused);
            let offline = io::Error::from(io::ErrorKind::NetworkUnreachable);
            let denied = io::Error::other("access\u{202e} denied\r\nby policy");
            let protocol = SshError::Protocol {
                reason: "no common algorithm".into(),
            };
            let system = Fault::System;
            let cases = [
                (
                    1,
                    true,
                    Some(system(&refused)),
                    failed(IoKind::Refused),
                    "jumpRefused",
                ),
                (
                    1,
                    true,
                    None,
                    failed(IoKind::Unreachable),
                    "jumpUnreachable",
                ),
                (1, true, None, failed(IoKind::UnknownHost), "unknownHost"),
                (
                    1,
                    false,
                    Some(Fault::BeyondJump("closed")),
                    protocol.clone(),
                    "beyondJump",
                ),
                (1, false, None, protocol.clone(), "protocol"),
                (1, false, None, failed(IoKind::Reset), "reset"),
                (1, false, None, failed(IoKind::Timeout), "connectTimeout"),
                (
                    0,
                    false,
                    None,
                    failed(IoKind::Unreachable),
                    "hostUnreachable",
                ),
                (
                    0,
                    false,
                    Some(system(&offline)),
                    failed(IoKind::Unreachable),
                    "networkUnreachable",
                ),
                (
                    0,
                    false,
                    Some(system(&denied)),
                    failed(IoKind::Other),
                    "connect",
                ),
                (0, false, None, SshError::AuthInput, "authInput"),
                (2, false, None, failed(IoKind::Reset), "disconnected"),
            ];
            for (n, (host, jump, fault, error, code)) in cases.into_iter().enumerate() {
                let host = d.catalog.resolve(&list["hosts"][host]).await.unwrap();
                let login = login(&d, host, n as u64 + 1);
                login.dialing(jump);
                let said = fault.is_some();
                if let Some(fault) = fault {
                    login.heard(fault);
                }
                assert_eq!(login.failure(Some(&error)), code);
                assert!(crate::message::text(code, true).is_some(), "{code}");
                login.closed(Some(&error));
                let detail = login.detail();
                assert_eq!(
                    detail.is_some(),
                    said || matches!(error, SshError::Protocol { .. }),
                    "{code}"
                );
                if code == "connect" {
                    assert_eq!(detail.as_deref(), Some("access denied  by policy"));
                }
            }
            d.catalog.finish().await;
        };
        tokio::time::timeout(LIMIT, run).await.unwrap()
    })
}
