// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! When a password is asked for, asked for again, saved and let go of.
use super::{prompt_tests::desktop_with_hosts, *};
use crate::control::Desktop;
use moke_kernel::{
    control::{ReplyKind, RequestId},
    platform::{HostAnswer, HostRequest},
};
use moke_ssh::{SshError, hooks::Report};
use std::{cell::Cell, time::Duration};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

const LIMIT: Duration = Duration::from_secs(20);
/// No hop.
const NONE: [bool; 0] = [];

/// One connection attempt, asked as the kernel asks it.
pub(super) struct Dial<'a> {
    d: &'a Desktop,
    pub(super) login: Arc<Login>,
    events: UnboundedReceiver<(&'static str, Value)>,
    generation: Cell<u64>,
    cancel: Arc<AtomicBool>,
    /// Everything the shell was told.
    told: std::cell::RefCell<String>,
}

impl<'a> Dial<'a> {
    pub(super) async fn new(d: &'a Desktop, host: usize, attempt: u64) -> Self {
        let list = d.catalog.list().await.unwrap();
        let host = d.catalog.resolve(&list["hosts"][host]).await.unwrap();
        let (tx, events) = unbounded_channel();
        let cancel = Arc::<AtomicBool>::default();
        let login = Login::new(
            d.port.clone(),
            host,
            attempt,
            d.catalog.clone(),
            cancel.clone(),
            move |event, value| {
                let _ = tx.send((event, value));
            },
        );
        Self {
            d,
            login,
            events,
            generation: Cell::new(0),
            cancel,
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
    pub(super) async fn route(&self, jump: bool) {
        let route = HostRequest::Route {
            jump,
            approval: None,
        };
        assert!(matches!(self.reply(route).await, HostAnswer::Route { .. }));
    }
    /// The password for a hop without a question.
    pub(super) async fn silent(&mut self, jump: bool) -> InputText {
        let HostAnswer::Password { value } = self.reply(HostRequest::Authenticate { jump }).await
        else {
            panic!("no password")
        };
        assert!(self.events.try_recv().is_err());
        value.into()
    }
    /// The password for a hop from the user, and whether it was asked again.
    pub(super) async fn asked(&mut self, jump: bool, prompt: Prompt) -> bool {
        let (login, attempt) = (self.login.clone(), self.login.attempt);
        let again = Cell::new(false);
        let mut reply = {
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
        // The kernel wipes what it gets.
        let HostAnswer::Password { value } = &mut reply else {
            panic!("no password")
        };
        value.zeroize();
        again.get()
    }
    /// The server takes the last password for a hop, as far as it is known.
    pub(super) fn takes(&self, jump: bool) {
        self.login.heard(jump, Report::PasswordAccepted);
    }
    /// The whole login has succeeded, and the kernel knows that the host does.
    pub(super) async fn accepted(&self) {
        self.succeeds().await;
        self.login.settled(self.latest(), true);
    }
    async fn succeeds(&self) {
        let done = HostRequest::Authenticated { approval: None };
        let done = self.reply(done).await;
        assert!(matches!(done, HostAnswer::Done | HostAnswer::FormAnswered));
    }
    /// The hops whose password was not saved, as the shell hears of them.
    pub(super) async fn unsaved(&mut self) -> Vec<bool> {
        let mut hops = Vec::new();
        let quiet = Duration::from_millis(100);
        while let Ok(Some((event, value))) = tokio::time::timeout(quiet, self.events.recv()).await {
            assert_eq!(
                (event, &value["attempt"]),
                ("passwordNotSaved", &json!(self.login.attempt))
            );
            hops.push(value["jump"] == true);
        }
        hops
    }
}

pub(super) fn typed(text: &str) -> Prompt {
    Prompt::Password(text.to_owned().into())
}
pub(super) fn kept(text: &str) -> Prompt {
    Prompt::SavePassword(text.to_owned().into())
}

/// The saved password of a host and whether its card offers one.
pub(super) async fn stored(d: &Desktop, host: usize) -> (String, bool) {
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
/// Whether the record says what its password was saved for.
async fn noted(d: &Desktop, host: usize) -> bool {
    let guard = d.catalog.writes.lock().await;
    let rows = d.catalog.hosts(&guard).await.unwrap().0;
    rows[host].extra.contains_key(PASSWORD_ROUTE)
}
/// Saving goes on after the login was let through.
pub(super) async fn until_stored(d: &Desktop, host: usize, password: &str) {
    while stored(d, host).await != (password.to_owned(), true) {
        tokio::task::yield_now().await;
    }
}
/// Edits a saved host as the form does.
pub(super) async fn edit(
    d: &Desktop,
    host: usize,
    change: Value,
    password: Option<&str>,
) -> Result<Value> {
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

pub(super) fn run(hosts: Value, test: impl AsyncFnOnce(&Desktop)) {
    let d = desktop_with_hosts(json!({}), hosts);
    d.handle().block_on(async {
        let work = async {
            test(&d).await;
            d.catalog.finish().await;
        };
        tokio::time::timeout(LIMIT, work).await.unwrap()
    });
}

/// A single host without a password.
pub(super) fn one() -> Value {
    json!([{"id":"h","host":"node","username":"u"}])
}
/// A host behind a jump host.
fn two() -> Value {
    json!([
        {"id":"via","host":"jump","username":"u"},
        {"id":"h","host":"node","username":"u","jumpHostId":"via"}
    ])
}

#[test]
fn a_password_is_saved_only_after_the_server_accepted_it() {
    run(one(), async |d| {
        let before = d.catalog.list().await.unwrap()["hosts"][0].clone();
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        assert!(!dial.asked(false, kept("typo")).await);
        // Refused, it is asked for again on the same connection.
        assert!(dial.asked(false, kept("right")).await);
        dial.takes(false);
        dial.succeeds().await;
        assert_eq!(stored(d, 0).await, (String::new(), false));
        dial.login.settled(dial.latest(), true);
        until_stored(d, 0, "right").await;
        assert_eq!((dial.unsaved().await, dial.login.holds()), (vec![], 0));
        // The card on screen still opens the host.
        let after = d.catalog.list().await.unwrap()["hosts"][0].clone();
        assert_eq!(before["revision"], after["revision"]);
        assert!(!format!("{}{after}", dial.told.borrow()).contains("right"));

        // The next connection asks nothing.
        let mut next = Dial::new(d, 0, 2).await;
        next.route(false).await;
        assert_eq!(*next.silent(false).await, "right");
        next.takes(false);
        next.accepted().await;

        // Not kept, or never accepted, another one changes nothing.
        let mut refused = Dial::new(d, 0, 3).await;
        refused.route(false).await;
        assert_eq!(*refused.silent(false).await, "right");
        assert!(refused.asked(false, kept("unused")).await);
        assert_eq!(refused.login.failure(Some(&SshError::AuthFailed)), "auth");
        refused.login.stop();
        assert_eq!(refused.login.holds(), 0);
        let mut once = Dial::new(d, 0, 4).await;
        once.route(false).await;
        // The saved one was refused before, so it is not tried again.
        assert!(!once.asked(false, typed("right")).await);
        assert!(once.asked(false, typed("once")).await);
        once.takes(false);
        once.accepted().await;
        assert_eq!(once.unsaved().await, NONE);
        assert_eq!(stored(d, 0).await, ("right".into(), true));
        // Entered and refused as well, it stays out of the next login.
        let mut last = Dial::new(d, 0, 5).await;
        last.route(false).await;
        assert!(!last.asked(false, typed("once")).await);
    });
}

#[test]
fn a_login_that_succeeds_by_something_else_saves_no_password() {
    run(two(), async |d| {
        // The server wants none, or refuses it and takes a code.
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        dial.asked(false, kept("unused")).await;
        dial.accepted().await;
        assert_eq!(dial.unsaved().await, [false]);
        // A password of the jump host says nothing about one of the target.
        let mut dial = Dial::new(d, 1, 2).await;
        dial.route(true).await;
        dial.asked(true, kept("outer")).await;
        dial.takes(true);
        dial.route(false).await;
        dial.asked(false, kept("inner")).await;
        dial.takes(true);
        dial.accepted().await;
        assert_eq!(dial.unsaved().await, [false]);
        assert_eq!(stored(d, 0).await, ("outer".into(), true));
        assert_eq!(stored(d, 1).await, (String::new(), false));
        // The first of two passwords was accepted as a step, and the server
        // asks again all the same.
        let mut dial = Dial::new(d, 1, 3).await;
        dial.route(true).await;
        assert_eq!(*dial.silent(true).await, "outer");
        dial.route(false).await;
        dial.asked(false, kept("typo")).await;
        dial.takes(false);
        dial.asked(false, typed("right")).await;
        dial.takes(false);
        dial.accepted().await;
        assert_eq!(dial.unsaved().await, NONE);
        assert_eq!(stored(d, 1).await, (String::new(), false));
    });
}

#[test]
fn nothing_is_saved_unless_every_hop_let_the_user_in() {
    run(two(), async |d| {
        let mut dial = Dial::new(d, 1, 1).await;
        dial.route(true).await;
        dial.asked(true, kept("outer")).await;
        dial.takes(true);
        dial.route(false).await;
        dial.asked(false, kept("inner")).await;
        dial.login.closed(Some(&SshError::AuthFailed));
        assert_eq!((dial.unsaved().await, dial.login.holds()), (vec![], 0));
        assert_eq!(stored(d, 0).await, (String::new(), false));
        assert_eq!(stored(d, 1).await, (String::new(), false));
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

/// The saved password has changed since the login asked for another one.
#[test]
fn a_late_password_does_not_replace_a_newer_decision() {
    for change in ["replace", "clear", "clear again", "move", "delete", "login"] {
        // While the server checks the password, or once the login succeeded.
        for late in [false, true] {
            if !late && matches!(change, "move" | "delete") {
                // The login fails, as the host is another one now.
                continue;
            }
            run(two(), async |d| {
                if change.starts_with("clear") {
                    edit(d, 0, json!({}), Some("old")).await.unwrap();
                }
                if change == "clear again" {
                    edit(d, 0, json!({}), Some("")).await.unwrap();
                }
                let mut dial = Dial::new(d, 0, 1).await;
                dial.route(false).await;
                if change == "clear" {
                    assert_eq!(*dial.silent(false).await, "old");
                }
                dial.asked(false, kept("late")).await;
                dial.takes(false);
                if late {
                    dial.succeeds().await;
                }
                match change {
                    "replace" => drop(edit(d, 0, json!({}), Some("new")).await.unwrap()),
                    "clear" => drop(edit(d, 0, json!({}), Some("")).await.unwrap()),
                    // The record is exactly what it was when the login asked.
                    "clear again" => {
                        edit(d, 0, json!({}), Some("new")).await.unwrap();
                        edit(d, 0, json!({}), Some("")).await.unwrap();
                    }
                    "move" => drop(edit(d, 0, json!({"port":2222}), None).await.unwrap()),
                    "delete" => {
                        let host = d.catalog.list().await.unwrap()["hosts"][0].clone();
                        let flag = AtomicBool::new(false);
                        d.catalog.delete(&host, &flag).await.unwrap();
                    }
                    _ => {
                        let mut other = Dial::new(d, 0, 2).await;
                        other.route(false).await;
                        other.asked(false, kept("new")).await;
                        other.takes(false);
                        other.accepted().await;
                        until_stored(d, 0, "new").await;
                    }
                }
                if !late {
                    dial.succeeds().await;
                }
                dial.login.settled(dial.latest(), true);
                assert_eq!(dial.unsaved().await, [false], "{change} {late}");
                let hosts = d.catalog.list().await.unwrap()["hosts"].clone();
                assert_eq!(
                    hosts.as_array().unwrap().len(),
                    2 - usize::from(change == "delete")
                );
                let expected = if matches!(change, "replace" | "login") {
                    "new"
                } else {
                    ""
                };
                assert_eq!(stored(d, 0).await.0, expected, "{change} {late}");
            });
        }
    }
}

/// The login ends while its password waits for its turn to be written.
#[test]
fn a_login_that_ends_before_the_commit_saves_nothing() {
    for end in ["stop", "cancel", "closed", "interrupt", "refused"] {
        run(one(), async |d| {
            let mut dial = Dial::new(d, 0, 1).await;
            dial.route(false).await;
            dial.asked(false, kept("late")).await;
            dial.takes(false);
            dial.succeeds().await;
            let turn = d.catalog.writes.lock().await;
            // Unless the kernel did not take the answer.
            dial.login.settled(dial.latest(), end != "refused");
            // It is waiting behind the lock by now.
            tokio::time::sleep(Duration::from_millis(50)).await;
            match end {
                "stop" => dial.login.stop(),
                "cancel" => dial.cancel.store(true, Ordering::Release),
                "closed" => dial.login.closed(None),
                "interrupt" => dial.login.interrupt(dial.latest()),
                _ => (),
            }
            if end == "refused" {
                assert_eq!(dial.login.holds(), 0);
            }
            drop(turn);
            assert_eq!(dial.unsaved().await, NONE, "{end}");
            assert_eq!(stored(d, 0).await, (String::new(), false), "{end}");
            assert_eq!(dial.login.holds(), 0, "{end}");
        });
    }
    // An operation that is done lets go of its login, which still saves.
    run(one(), async |d| {
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        dial.asked(false, kept("right")).await;
        dial.takes(false);
        dial.succeeds().await;
        let turn = d.catalog.writes.lock().await;
        dial.login.settled(dial.latest(), true);
        dial.login.finish();
        drop(turn);
        until_stored(d, 0, "right").await;
    });
}

#[test]
fn each_hop_is_saved_on_its_own_condition() {
    run(two(), async |d| {
        let mut dial = Dial::new(d, 1, 1).await;
        for jump in [true, false] {
            dial.route(jump).await;
            dial.asked(jump, kept("late")).await;
            dial.takes(jump);
        }
        dial.succeeds().await;
        edit(d, 0, json!({}), Some("new")).await.unwrap();
        dial.login.settled(dial.latest(), true);
        assert_eq!(dial.unsaved().await, [true]);
        assert_eq!(stored(d, 0).await, ("new".into(), true));
        assert_eq!(stored(d, 1).await, ("late".into(), true));
    });
}

/// A login for the control connection of a mosh session, which lives on.
#[test]
fn a_password_goes_with_the_control_login_that_asked_for_it() {
    let hosts = json!([{"id":"h","host":"node","username":"u","useMosh":true}]);
    run(hosts, async |d| {
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        dial.asked(false, typed("once")).await;
        dial.accepted().await;
        dial.login.control_login_needed(&SshError::AuthFailed);
        assert_eq!(dial.events.recv().await.unwrap().0, "controlRequired");
        #[cfg(unix)]
        {
            dial.login.repeat_control_notice();
            let (event, notice) = dial.events.try_recv().unwrap();
            assert_eq!(event, "controlRequired");
            assert_eq!(notice["attempt"], 1);
            assert_eq!(notice["challenge"], false);
        }
        // Cancelled after the answer.
        dial.login.begin_control(7, Default::default()).unwrap();
        dial.route(false).await;
        dial.asked(false, kept("held")).await;
        assert_eq!(dial.login.holds(), 1);
        dial.login.end_control(Err("cancelled")).unwrap_err();
        assert_eq!(dial.login.holds(), 0);
        // Cancelled while the answer is on its way.
        dial.login.begin_control(8, Default::default()).unwrap();
        dial.route(false).await;
        let mut events = std::mem::replace(&mut dial.events, unbounded_channel().1);
        let login = dial.login.clone();
        let cancelled = async {
            let ask = events.recv().await.unwrap().1["ask"].as_u64().unwrap();
            login.answer(1, ask, kept("held")).unwrap();
            login.end_control(Err("cancelled")).unwrap_err();
        };
        let ask = dial.reply(HostRequest::Authenticate { jump: false });
        let (reply, ()) = tokio::join!(ask, cancelled);
        assert!(matches!(reply, HostAnswer::Failed));
        assert_eq!(dial.login.holds(), 0);
        dial.events = events;
        while dial.events.try_recv().is_ok() {}
        // One that succeeds saves its own.
        dial.login.begin_control(9, Default::default()).unwrap();
        dial.route(false).await;
        dial.asked(false, kept("right")).await;
        dial.takes(false);
        dial.accepted().await;
        dial.login.end_control(Ok(())).unwrap();
        until_stored(d, 0, "right").await;
    });
}

#[test]
fn a_control_login_that_is_cancelled_before_the_commit_saves_nothing() {
    let hosts = json!([{"id":"h","host":"node","username":"u","useMosh":true}]);
    // The flag is set before the login hears of it.
    for heard in [true, false] {
        run(hosts.clone(), async |d| {
            let mut dial = Dial::new(d, 0, 1).await;
            dial.route(false).await;
            dial.asked(false, typed("once")).await;
            dial.accepted().await;
            dial.login.control_login_needed(&SshError::AuthFailed);
            assert_eq!(dial.events.recv().await.unwrap().0, "controlRequired");
            let cancelled = Arc::<AtomicBool>::default();
            let _abort = dial.login.begin_control(7, cancelled.clone()).unwrap();
            dial.route(false).await;
            dial.asked(false, kept("late")).await;
            dial.takes(false);
            dial.succeeds().await;
            let turn = d.catalog.writes.lock().await;
            dial.login.settled(dial.latest(), true);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(dial.login.holds(), 1);
            cancelled.store(true, Ordering::Release);
            if heard {
                dial.login.cancel_control();
                assert_eq!(dial.login.holds(), 0);
            }
            drop(turn);
            assert_eq!(dial.unsaved().await, NONE);
            assert_eq!(stored(d, 0).await, (String::new(), false), "{heard}");
            assert_eq!(dial.login.holds(), 0);
        });
    }
}

#[test]
fn a_password_without_a_note_of_its_route_is_not_used() {
    let hosts = json!([
        {"id":"via","host":"jump","username":"u","password":"theirs"},
        {"id":"h","host":"node","username":"u","jumpHostId":"via","password":"theirs"}
    ]);
    run(hosts, async |d| {
        for host in [0, 1] {
            assert_eq!(stored(d, host).await, ("theirs".into(), false));
        }
        // However often a login with it succeeds, it was entered for one login.
        for attempt in [1, 2] {
            let mut dial = Dial::new(d, 1, attempt).await;
            for jump in [true, false] {
                dial.route(jump).await;
                assert!(!dial.asked(jump, typed("theirs")).await);
                dial.takes(jump);
            }
            dial.accepted().await;
            assert_eq!(dial.unsaved().await, NONE);
        }
        let mut dial = Dial::new(d, 1, 3).await;
        for jump in [true, false] {
            dial.route(jump).await;
            assert!(!dial.asked(jump, kept("theirs")).await);
            dial.takes(jump);
        }
        dial.accepted().await;
        until_stored(d, 0, "theirs").await;
        until_stored(d, 1, "theirs").await;
        let mut dial = Dial::new(d, 1, 4).await;
        for jump in [true, false] {
            dial.route(jump).await;
            assert_eq!(*dial.silent(jump).await, "theirs");
        }
    });
}

#[test]
fn a_saved_password_goes_to_no_other_route() {
    run(two(), async |d| {
        edit(d, 0, json!({}), Some("outer")).await.unwrap();
        edit(d, 1, json!({}), Some("inner")).await.unwrap();
        assert_eq!(stored(d, 1).await, ("inner".into(), true));
        // The jump host now leads somewhere else.
        edit(d, 0, json!({"address":"elsewhere"}), None)
            .await
            .unwrap();
        assert_eq!(stored(d, 0).await, (String::new(), false));
        assert_eq!(stored(d, 1).await, ("inner".into(), false));
        let mut dial = Dial::new(d, 1, 1).await;
        dial.route(false).await;
        assert!(!dial.asked(false, typed("typed")).await);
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
        // Nothing is noted about a password that is gone, however it went.
        for (change, password) in [
            (json!({}), Some("")),
            (json!({"address":"elsewhere"}), None),
            (json!({"auth":"agent"}), None),
            (json!({"protocol":"telnet","user":"","auth":"none"}), None),
        ] {
            let back = json!({"address":"moved","protocol":"ssh","user":"u","auth":"password"});
            edit(d, 0, back, Some("two")).await.unwrap();
            assert!(noted(d, 0).await);
            edit(d, 0, change.clone(), password).await.unwrap();
            assert_eq!(stored(d, 0).await, (String::new(), false), "{change}");
            assert!(!noted(d, 0).await, "{change}");
        }
        let back = json!({"protocol":"ssh","user":"u","auth":"password"});
        edit(d, 0, back, None).await.unwrap();
        let agent = edit(d, 0, json!({"auth":"agent"}), Some("three")).await;
        assert_eq!(agent, Err("invalid"));
    });
}
