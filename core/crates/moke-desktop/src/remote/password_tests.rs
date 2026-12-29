// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! When a password is asked for, asked for again, saved and let go of.
use super::{prompt_tests::desktop_with_hosts, *};
use crate::control::Desktop;
use moke_kernel::{
    control::{ReplyKind, RequestId},
    platform::{HostAnswer, HostRequest},
};
use moke_ssh::{IoKind, SshError};
use std::{cell::Cell, time::Duration};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

const LIMIT: Duration = Duration::from_secs(20);

/// One connection attempt, asked as the kernel asks it.
struct Dial<'a> {
    d: &'a Desktop,
    login: Arc<Login>,
    events: UnboundedReceiver<(&'static str, Value)>,
    generation: Cell<u64>,
    /// Everything the shell was told.
    told: std::cell::RefCell<String>,
}

impl<'a> Dial<'a> {
    async fn new(d: &'a Desktop, host: usize, attempt: u64) -> Self {
        let list = d.catalog.list().await.unwrap();
        let host = d.catalog.resolve(&list["hosts"][host]).await.unwrap();
        let (tx, events) = unbounded_channel();
        let login = Login::new(
            d.port.clone(),
            host,
            attempt,
            d.catalog.clone(),
            Default::default(),
            move |event, value| {
                let _ = tx.send((event, value));
            },
        );
        Self {
            d,
            login,
            events,
            generation: Cell::new(0),
            told: Default::default(),
        }
    }
    /// The latest request of this connection.
    fn latest(&self) -> RequestId {
        RequestId {
            owner: OperationId {
                instance: self.d.port.instance(),
                serial: self.login.attempt,
            },
            generation: self.generation.get(),
            expected: ReplyKind::Handle,
        }
    }
    async fn reply(&self, request: HostRequest) -> HostAnswer {
        self.generation.set(self.generation.get() + 1);
        self.login.reply(self.latest(), request, u64::MAX).await
    }
    async fn route(&self, jump: bool) {
        let route = HostRequest::Route {
            jump,
            approval: None,
        };
        assert!(matches!(self.reply(route).await, HostAnswer::Route { .. }));
    }
    /// The password for a hop without a question.
    async fn silent(&mut self, jump: bool) -> String {
        let HostAnswer::Password { value } = self.reply(HostRequest::Authenticate { jump }).await
        else {
            panic!("no password")
        };
        assert!(self.events.try_recv().is_err());
        value
    }
    /// The password for a hop from the user, and whether it was asked again.
    async fn asked(&mut self, jump: bool, prompt: Prompt) -> bool {
        let (login, attempt) = (self.login.clone(), self.login.attempt);
        let again = Cell::new(false);
        let reply = {
            let mut events = std::mem::replace(&mut self.events, unbounded_channel().1);
            let reply = self.reply(HostRequest::Authenticate { jump });
            let answer = async {
                let (event, ask) = events.recv().await.unwrap();
                self.told.borrow_mut().push_str(&ask.to_string());
                assert_eq!((event, &ask["kind"]), ("ask", &json!("password")));
                assert_eq!(ask["jump"], jump);
                again.set(ask["again"] == true);
                login
                    .answer(attempt, ask["ask"].as_u64().unwrap(), prompt)
                    .unwrap();
                assert_eq!(events.recv().await.unwrap().0, "dismiss");
            };
            let (reply, ()) = tokio::join!(reply, answer);
            self.events = events;
            reply
        };
        assert!(matches!(reply, HostAnswer::Password { .. }));
        again.get()
    }
    async fn accepted(&self) {
        let done = HostRequest::Authenticated { approval: None };
        let done = self.reply(done).await;
        assert!(matches!(done, HostAnswer::Done | HostAnswer::FormAnswered));
    }
}

fn typed(text: &str) -> Prompt {
    Prompt::Password(text.to_owned().into())
}
fn kept(text: &str) -> Prompt {
    Prompt::SavePassword(text.to_owned().into())
}

/// The saved password of a host and whether its card offers one.
async fn stored(d: &Desktop, host: usize) -> (String, bool) {
    let rows = {
        let guard = d.catalog.writes.lock().await;
        d.catalog.hosts(&guard).await.unwrap().0
    };
    let card = listed(&rows[host], &rows, &d.catalog.routes().await);
    assert!(card.get("password").is_none());
    (
        rows[host].record.password.clone(),
        card["passwordSaved"] == true,
    )
}
/// Saving goes on after the login was let through.
async fn until_stored(d: &Desktop, host: usize, password: &str) {
    while stored(d, host).await != (password.to_owned(), true) {
        tokio::task::yield_now().await;
    }
}
/// Edits a saved host as the form does.
async fn edit(d: &Desktop, host: usize, change: Value, password: Option<&str>) -> Result<Value> {
    let list = d.catalog.list().await.unwrap();
    let card = &list["hosts"][host];
    let mut fields = json!({});
    for key in [
        "source",
        "id",
        "revision",
        "address",
        "port",
        "user",
        "name",
        "group",
        "auth",
        "jumpHostId",
    ] {
        fields[key] = card[key].clone();
    }
    fields
        .as_object_mut()
        .unwrap()
        .extend(change.as_object().unwrap().clone());
    let password = password.map(|p| p.to_owned().into());
    let flag = AtomicBool::new(false);
    d.catalog.save_with(&fields, password, &flag).await
}

fn run(hosts: Value, test: impl AsyncFnOnce(&Desktop)) {
    let d = desktop_with_hosts(json!({}), hosts);
    d.handle().block_on(async {
        let work = async {
            test(&d).await;
            d.catalog.finish().await;
        };
        tokio::time::timeout(LIMIT, work).await.unwrap()
    });
}

#[test]
fn a_password_is_saved_only_after_the_server_accepted_it() {
    let hosts = json!([{"id":"h","host":"node","username":"u"}]);
    run(hosts, async |d| {
        let before = d.catalog.list().await.unwrap()["hosts"][0].clone();
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        assert!(!dial.asked(false, kept("typo")).await);
        // Refused, it is asked for again on the same connection.
        assert!(dial.asked(false, kept("right")).await);
        assert_eq!(stored(d, 0).await, (String::new(), false));
        dial.accepted().await;
        until_stored(d, 0, "right").await;
        // The card on screen still opens the host.
        let after = d.catalog.list().await.unwrap()["hosts"][0].clone();
        assert_eq!(before["revision"], after["revision"]);
        assert!(!format!("{}{after}", dial.told.borrow()).contains("right"));

        // The next connection asks nothing.
        let mut next = Dial::new(d, 0, 2).await;
        next.route(false).await;
        assert_eq!(next.silent(false).await, "right");
        next.accepted().await;

        // Not kept, or never accepted, another one changes nothing.
        let mut refused = Dial::new(d, 0, 3).await;
        refused.route(false).await;
        assert_eq!(refused.silent(false).await, "right");
        assert!(refused.asked(false, kept("unused")).await);
        assert_eq!(refused.login.failure(Some(&SshError::AuthFailed)), "auth");
        refused.login.stop();
        let mut once = Dial::new(d, 0, 4).await;
        once.route(false).await;
        // The saved one was refused before, so it is not tried again.
        assert!(!once.asked(false, typed("right")).await);
        assert!(once.asked(false, typed("once")).await);
        once.accepted().await;
        assert_eq!(stored(d, 0).await, ("right".into(), true));
        // Entered and refused as well, it stays out of the next login.
        let mut last = Dial::new(d, 0, 5).await;
        last.route(false).await;
        assert!(!last.asked(false, typed("once")).await);
    });
}

#[test]
fn a_refused_password_is_not_saved_with_a_later_login() {
    let hosts = json!([
        {"id":"h","host":"node","username":"u"},
        {"id":"other","host":"other","username":"u"}
    ]);
    run(hosts, async |d| {
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        dial.asked(false, kept("typo")).await;
        // The right one is not to be saved.
        assert!(dial.asked(false, typed("right")).await);
        dial.accepted().await;
        // Whatever the first login saves is written before this one.
        let mut next = Dial::new(d, 1, 2).await;
        next.route(false).await;
        next.asked(false, kept("another")).await;
        next.accepted().await;
        until_stored(d, 1, "another").await;
        assert_eq!(stored(d, 0).await, (String::new(), false));
    });
}

#[test]
fn a_question_nobody_answers_ends_as_a_timeout() {
    let hosts = json!([{"id":"h","host":"node","username":"u"}]);
    run(hosts, async |d| {
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        let mut events = std::mem::replace(&mut dial.events, unbounded_channel().1);
        let reply = dial.reply(HostRequest::Authenticate { jump: false });
        let give_up = async {
            assert_eq!(events.recv().await.unwrap().0, "ask");
            assert_ne!(dial.login.failure(Some(&SshError::Cancelled)), "timeout");
            dial.login.interrupt(dial.latest());
        };
        let (reply, ()) = tokio::join!(reply, give_up);
        assert!(!matches!(reply, HostAnswer::Password { .. }));
        assert_eq!(dial.login.failure(Some(&SshError::Cancelled)), "timeout");
    });
}

#[test]
fn a_saved_password_goes_to_no_other_route() {
    let hosts = json!([
        {"id":"via","host":"jump","username":"u"},
        {"id":"h","host":"node","username":"u","jumpHostId":"via"},
        // From a device that does not note the route.
        {"id":"old","host":"other","username":"u","jumpHostId":"via","password":"earlier"}
    ]);
    run(hosts, async |d| {
        for (attempt, host) in [(1, 1), (2, 2)] {
            let mut dial = Dial::new(d, host, attempt).await;
            dial.route(true).await;
            if host == 1 {
                assert!(!dial.asked(true, kept("outer")).await);
            } else {
                assert_eq!(dial.silent(true).await, "outer");
            }
            dial.route(false).await;
            if host == 1 {
                // Another hop, so nothing was refused.
                assert!(!dial.asked(false, kept("inner")).await);
            } else {
                assert_eq!(dial.silent(false).await, "earlier");
            }
            dial.accepted().await;
            until_stored(d, 0, "outer").await;
        }
        until_stored(d, 1, "inner").await;
        let noted = async || {
            let guard = d.catalog.writes.lock().await;
            let rows = d.catalog.hosts(&guard).await.unwrap().0;
            rows[2].extra.contains_key(PASSWORD_ROUTE)
        };
        while !noted().await {
            tokio::task::yield_now().await;
        }

        // The jump host now leads somewhere else.
        edit(d, 0, json!({"address":"elsewhere"}), None)
            .await
            .unwrap();
        assert_eq!(stored(d, 0).await, (String::new(), false));
        for (attempt, host, password) in [(3, 1, "inner"), (4, 2, "earlier")] {
            assert_eq!(stored(d, host).await, (password.into(), false));
            let mut dial = Dial::new(d, host, attempt).await;
            dial.route(false).await;
            assert!(!dial.asked(false, typed("typed")).await);
        }
        // It is good for the same route again.
        edit(d, 0, json!({"address":"jump"}), None).await.unwrap();
        assert_eq!(stored(d, 1).await, ("inner".into(), true));

        for change in [
            json!({"port":2222}),
            json!({"user":"other"}),
            json!({"address":"moved"}),
            json!({"jumpHostId":""}),
        ] {
            edit(d, 1, json!({}), Some("inner")).await.unwrap();
            assert_eq!(stored(d, 1).await, ("inner".into(), true));
            edit(d, 1, change.clone(), None).await.unwrap();
            assert_eq!(stored(d, 1).await, (String::new(), false), "{change}");
            let back = json!({"port":22,"user":"u","address":"node","jumpHostId":"via"});
            edit(d, 1, back, None).await.unwrap();
        }
    });
}

#[test]
fn a_password_for_a_host_in_a_network_is_good_for_that_network() {
    let hosts = json!([
        {"id":"h","host":"node","username":"u"},
        {"id":"inner","host":"inner","username":"u","jumpHostId":"h"}
    ]);
    run(hosts, async |d| {
        let flag = AtomicBool::new(false);
        let proxy = |port: u16| {
            json!({"kind":"PROXY","name":"relay","proxyType":"SOCKS5",
            "proxyHost":"relay.invalid","proxyPort":port,"username":""})
        };
        let list = async || {
            let list = d.catalog.network_list().await.unwrap();
            list["items"][0].clone()
        };
        let save = async |args: Value| {
            let secret = String::new().into();
            let network = &d.kernel.network;
            d.catalog
                .save_network(network, &args, secret, &flag)
                .await
                .unwrap()
        };
        save(proxy(1080)).await;
        let network = json!({"networkId":list().await["id"]});
        let both = async |expected: bool| {
            for host in [0, 1] {
                assert_eq!(stored(d, host).await.1, expected, "{host}");
            }
        };
        edit(d, 0, json!({}), Some("secret")).await.unwrap();
        edit(d, 1, json!({}), Some("secret")).await.unwrap();
        both(true).await;
        // Through a network, the same address may be another machine.
        edit(d, 0, network, None).await.unwrap();
        both(false).await;
        edit(d, 0, json!({}), Some("secret")).await.unwrap();
        edit(d, 1, json!({}), Some("secret")).await.unwrap();
        both(true).await;
        let mut moved = proxy(1081);
        for key in ["id", "stamp"] {
            moved[key] = list().await[key].clone();
        }
        save(moved).await;
        both(false).await;
    });
}

#[test]
fn the_form_replaces_and_clears_a_saved_password() {
    let hosts = json!([{"id":"h","host":"node","username":"u"}]);
    run(hosts, async |d| {
        edit(d, 0, json!({}), Some("one")).await.unwrap();
        assert_eq!(stored(d, 0).await, ("one".into(), true));
        // Another setting leaves it alone, and a new route may bring its own.
        edit(d, 0, json!({"name":"renamed"}), None).await.unwrap();
        assert_eq!(stored(d, 0).await, ("one".into(), true));
        edit(d, 0, json!({"address":"moved"}), Some("two"))
            .await
            .unwrap();
        assert_eq!(stored(d, 0).await, ("two".into(), true));
        edit(d, 0, json!({}), Some("")).await.unwrap();
        assert_eq!(stored(d, 0).await, (String::new(), false));
        let agent = edit(d, 0, json!({"auth":"agent"}), Some("three")).await;
        assert_eq!(agent, Err("invalid"));
    });
}

#[test]
fn a_host_edited_during_the_login_keeps_no_password() {
    let hosts = json!([{"id":"h","host":"node","username":"u"}]);
    run(hosts, async |d| {
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        dial.asked(false, kept("right")).await;
        let keep = vec![login::Keep::test("h", "right")];
        edit(d, 0, json!({"address":"moved"}), None).await.unwrap();
        let kept = d.catalog.keep_passwords(&dial.login.host, keep).await;
        assert_eq!(kept, Err("conflict"));
        assert_eq!(stored(d, 0).await, (String::new(), false));
    });
}

#[test]
fn a_server_that_hangs_up_over_wrong_passwords_refused_them() {
    let hosts = json!([{"id":"h","host":"node","username":"u"}]);
    run(hosts, async |d| {
        let closed = SshError::Io {
            kind: IoKind::Reset,
        };
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        dial.asked(false, typed("one")).await;
        // The first password may have met a server that was going down.
        assert_eq!(dial.login.failure(Some(&closed)), "reset");
        dial.asked(false, typed("two")).await;
        assert_eq!(dial.login.failure(Some(&closed)), "auth");
    });
}
