// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a session says about a connection that fails.
use super::{prompt_tests::desktop_with_hosts, *};
use crate::reader::Desktop;
use moke_kernel::{
    control::{ReplyKind, RequestId},
    platform::{HostAnswer, HostRequest},
    session::{HISTORY, Seed, Text},
};
use moke_ssh::{IoKind, SshError, hooks::Report};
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
    let _inbox = d.control.listen(OperationId {
        instance: d.port.instance(),
        serial: attempt,
    });
    let session = d
        .control.open_remote(&d.kernel, login.clone(), &link, seed(&host))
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

/// The host, whether its jump host is being reached, and whether that hop has
/// shown its key.
type At = (usize, bool, bool);
/// A failure at a hop, with what a hop reported before it (true for the jump
/// host), the code for it and the detail.
type Case<'a> = (
    At,
    Option<(bool, Report<'a>)>,
    SshError,
    &'a str,
    Option<&'a str>,
);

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
    let failed = |kind| SshError::Io { kind };
    let refused = io::Error::from(io::ErrorKind::ConnectionRefused);
    let offline = io::Error::from(io::ErrorKind::NetworkUnreachable);
    let denied = io::Error::other("access\u{202e} denied\r\nby policy");
    let reason = || "from the server".to_owned();
    let protocol = || SshError::Protocol { reason: reason() };
    let mismatch = || SshError::NoCommonAlgorithm { reason: reason() };
    const JUMP: At = (1, true, false);
    const TARGET: At = (1, false, false);
    const DIRECT: At = (0, false, false);
    const LOGIN: At = (0, false, true);
    let (some, none) = (|text: &'static str| Some(text), None);
    let closed = |text| Report::Closed(text);
    let io_error = |e: &io::Error| e.to_string();
    let (refused_text, offline_text) = (io_error(&refused), io_error(&offline));
    // The error itself is never quoted.
    #[rustfmt::skip]
    let cases: Vec<Case<'_>> = vec![
        (JUMP, Some((true, Report::System(&refused))), failed(IoKind::Refused), "jumpRefused", Some(&refused_text)),
        (JUMP, None, failed(IoKind::Unreachable), "jumpUnreachable", none),
        (JUMP, None, failed(IoKind::UnknownHost), "unknownHost", none),
        (TARGET, Some((false, Report::BeyondJump("Connect failed"))), protocol(), "beyondJump", some("Connect failed")),
        (TARGET, Some((false, Report::Protocol("no MAC"))), mismatch(), "incompatible", some("no MAC")),
        (TARGET, None, mismatch(), "incompatible", none),
        (TARGET, None, protocol(), "protocol", none),
        (TARGET, None, failed(IoKind::Reset), "reset", none),
        (DIRECT, Some((false, closed(some("busy")))), failed(IoKind::Reset), "reset", some("busy")),
        (DIRECT, Some((false, closed(none))), failed(IoKind::Reset), "reset", none),
        (DIRECT, None, failed(IoKind::Timeout), "connectTimeout", none),
        (LOGIN, None, failed(IoKind::Timeout), "timeout", none),
        (DIRECT, None, failed(IoKind::Unreachable), "hostUnreachable", none),
        (DIRECT, Some((false, Report::System(&offline))), failed(IoKind::Unreachable), "networkUnreachable", Some(&offline_text)),
        (DIRECT, Some((false, Report::System(&denied))), failed(IoKind::Other), "connect", some("access denied  by policy")),
        (DIRECT, None, failed(IoKind::Other), "connect", none),
        (DIRECT, None, SshError::AuthInput, "authInput", none),
        ((2, false, false), None, failed(IoKind::Reset), "disconnected", none),
        // The jump host leaves while the target is being reached or logged in
        // to. That is where it failed, unless the target had an answer.
        (TARGET, Some((true, closed(some("restart")))), failed(IoKind::Reset), "reset", some("restart")),
        (TARGET, Some((true, closed(some("restart")))), SshError::AuthFailed, "auth", none),
    ];
    d.handle().block_on(async {
        let run = async {
            let list = d.catalog.list().await.unwrap();
            for (n, ((host, jump, secured), report, error, code, detail)) in
                cases.into_iter().enumerate()
            {
                let host = d.catalog.resolve(&list["hosts"][host]).await.unwrap();
                let login = login(&d, host, n as u64 + 1);
                login.dialing(jump, secured);
                let jump_left = matches!(report, Some((true, Report::Closed(_))));
                if let Some((from, report)) = report {
                    login.heard(from, report);
                    // Whoever leaves afterwards only follows.
                    login.heard(!from, Report::Closed(Some("bye")));
                }
                assert_eq!(login.failure(Some(&error)), code, "{n}");
                assert!(crate::message::text(code, true).is_some(), "{code}");
                login.closed(Some(&error));
                assert_eq!(login.failure(Some(&error)), code, "{n} once closed");
                assert_eq!(login.detail().as_deref(), detail, "{n} {code}");
                let at_jump = jump || jump_left && code == "reset";
                assert_eq!(login.on_jump(), at_jump, "{n} {code}");
            }
            d.catalog.finish().await;
        };
        tokio::time::timeout(LIMIT, run).await.unwrap()
    })
}

#[test]
fn a_network_that_does_not_reach_the_host_says_why() {
    let d = desktop_with_hosts(json!({}), json!([{"id":"h","host":"node","username":"u"}]));
    d.handle().block_on(async {
        let list = d.catalog.list().await.unwrap();
        let host = d.catalog.resolve(&list["hosts"][0]).await.unwrap();
        let login = login(&d, host, 1);
        login.dialing(false, false);
        let id = RequestId {
            owner: OperationId {
                instance: d.port.instance(),
                serial: 1,
            },
            generation: 1,
            expected: ReplyKind::Permission,
        };
        let code = "TARGET_UNREACHABLE";
        let diagnosis = HostRequest::Diagnostic {
            code: code.into(),
            detail: String::new(),
        };
        // The kernel ends the dial with the code that comes back.
        let reply = login.reply(id, diagnosis, u64::MAX).await;
        let HostAnswer::Failure {
            message,
            code: back,
        } = reply
        else {
            panic!("not taken")
        };
        assert_eq!((message.as_str(), back.as_deref()), ("", Some(code)));
        let error = SshError::Dial { code: code.into() };
        assert_eq!(login.failure(Some(&error)), code);
        d.catalog.finish().await;
    })
}
