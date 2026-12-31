// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether memory that held a password is given back without being wiped.
use super::*;
use crate::control::Desktop;
use moke_kernel::{
    control::{OperationId, ReplyKind, RequestId},
    platform::{HostAnswer, HostRequest},
    session::Membership,
    store::{Block, StoreCall, StoreReply},
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::AtomicUsize;
use std::{sync::atomic::Ordering, time::Duration};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use zeroize::Zeroize;

/// Long enough to be in memory for no other reason.
const PASSWORD: &str = "kestrel-quartz-lantern-9d41";

#[global_allocator]
static MEMORY: Watch = Watch;
static ARMED: AtomicBool = AtomicBool::new(false);
static LEFT: AtomicUsize = AtomicUsize::new(0);

struct Watch;
impl Watch {
    /// # Safety
    /// `block` is an allocation of `size` bytes that is still valid.
    unsafe fn look(block: *mut u8, size: usize) {
        if size < PASSWORD.len() || !ARMED.load(Ordering::Relaxed) {
            return;
        }
        let mark = PASSWORD.as_bytes();
        for at in 0..=size - mark.len() {
            // SAFETY: `at` stays within the block. A volatile read makes no
            // assumption about bytes that were never written.
            let same = |n: &usize| unsafe { block.add(at + n).read_volatile() } == mark[*n];
            if (0..mark.len()).all(|n| same(&n)) {
                LEFT.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
    }
}
// SAFETY: every call is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller keeps the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller gives back a block of this layout.
        unsafe {
            Self::look(block, layout.size());
            System.dealloc(block, layout)
        }
    }
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: as for `dealloc`, and the new block is as large as asked for.
        unsafe {
            let next = System.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            if !next.is_null() {
                next.copy_from_nonoverlapping(block, layout.size().min(size));
                self.dealloc(block, layout);
            }
            next
        }
    }
}

/// What the steps so far have left behind.
fn left() -> usize {
    LEFT.swap(0, Ordering::Relaxed)
}

#[test]
fn a_password_leaves_no_copy_behind_when_it_is_saved_or_given_up() {
    ARMED.store(true, Ordering::Relaxed);
    // The watch itself works.
    drop(PASSWORD.to_owned());
    assert_eq!(left(), 1);
    let desktop = Desktop::new(Catalog::open, || {
        let mut hosts = json!([{"id":"h","host":"node","username":"u"}])
            .to_string()
            .into_bytes();
        let mut version = 1;
        Some(Box::new(move |call, _| match call {
            StoreCall::Read {
                name: Block::Hosts, ..
            } => StoreReply::Present {
                version,
                bytes: hosts.clone().into(),
            },
            StoreCall::Read { .. } => StoreReply::Missing { version: 0 },
            StoreCall::Write {
                name: Block::Hosts,
                bytes: Some(bytes),
                expected,
                ..
            } => {
                assert_eq!(version, expected);
                hosts.zeroize();
                hosts = bytes.as_ref().to_vec();
                version += 1;
                StoreReply::Durable { version }
            }
            StoreCall::Seal { .. } => StoreReply::Sealed,
            _ => StoreReply::Refused,
        }))
    });
    let d = &desktop;
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(20), async {
            // From the command of the form to the store.
            let command = zeroize::Zeroizing::new(format!("{{\"password\":\"{PASSWORD}\"}}"));
            let (_, secrets) = split_secrets(command.as_bytes()).unwrap();
            edit(
                d,
                0,
                json!({}),
                secrets.password.as_ref().map(|p| p.as_str()),
            )
            .await
            .unwrap();
            drop(secrets);
            assert_eq!(left(), 0, "saved by the form");
            edit(d, 0, json!({"name":"renamed"}), None).await.unwrap();
            d.catalog.list().await.unwrap();
            assert_eq!(left(), 0, "kept by an edit");
            let mut dial = Dial::new(d, 0, 1).await;
            dial.route(false).await;
            assert_eq!(*dial.silent(false).await, PASSWORD);
            assert_eq!(left(), 0, "sent");
            edit(d, 0, json!({}), Some("")).await.unwrap();
            assert_eq!(left(), 0, "cleared");

            // Entered for a login that succeeds with it, and for others.
            let mut dial = Dial::new(d, 0, 2).await;
            dial.route(false).await;
            dial.asked(false, kept(PASSWORD)).await;
            dial.takes().await;
            dial.accepted().await;
            while d.catalog.list().await.unwrap()["hosts"][0]["passwordSaved"] != true {
                tokio::task::yield_now().await;
            }
            assert_eq!(left(), 0, "saved by the login");
            edit(d, 0, json!({"address":"moved"}), None).await.unwrap();
            assert_eq!(left(), 0, "dropped with the route");
            let mut dial = Dial::new(d, 0, 3).await;
            dial.route(false).await;
            dial.asked(false, kept(PASSWORD)).await;
            // Refused once, not accepted the second time.
            dial.asked(false, kept(PASSWORD)).await;
            dial.accepted().await;
            assert_eq!(dial.events.recv().await.unwrap().0, "passwordNotSaved");
            assert!(dial.events.try_recv().is_err());
            assert_eq!(left(), 0, "not saved");
            let mut dial = Dial::new(d, 0, 4).await;
            dial.route(false).await;
            dial.asked(false, kept(PASSWORD)).await;
            dial.login.stop();
            assert_eq!(left(), 0, "given up");
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
    ARMED.store(false, Ordering::Relaxed);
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

struct Dial<'a> {
    d: &'a Desktop,
    login: Arc<Login>,
    events: UnboundedReceiver<(&'static str, Value)>,
    generation: u64,
}

fn kept(text: &str) -> Prompt {
    Prompt::SavePassword(text.to_owned().into())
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
            Arc::default(),
            move |event, value| {
                let _ = tx.send((event, value));
            },
        );
        Self {
            d,
            login,
            events,
            generation: 0,
        }
    }
    fn id(&self) -> RequestId {
        RequestId {
            owner: OperationId {
                instance: self.d.port.instance(),
                serial: self.login.attempt,
            },
            generation: self.generation,
            expected: ReplyKind::Handle,
        }
    }
    async fn reply(&mut self, request: HostRequest) -> HostAnswer {
        self.generation += 1;
        self.login.reply(self.id(), request, u64::MAX).await
    }
    async fn route(&mut self, jump: bool) {
        let answer = self
            .reply(HostRequest::Route {
                jump,
                approval: None,
            })
            .await;
        assert!(matches!(answer, HostAnswer::Route { .. }));
    }
    async fn silent(&mut self, jump: bool) -> InputText {
        let HostAnswer::Password { value } = self.reply(HostRequest::Authenticate { jump }).await
        else {
            panic!("expected password")
        };
        assert!(self.events.try_recv().is_err());
        value.into()
    }
    async fn asked(&mut self, jump: bool, prompt: Prompt) {
        self.generation += 1;
        let login = &self.login;
        let reply = login.reply(self.id(), HostRequest::Authenticate { jump }, u64::MAX);
        let answer = async {
            let (event, ask) = self.events.recv().await.unwrap();
            assert_eq!((event, &ask["kind"]), ("ask", &json!("password")));
            assert_eq!(ask["jump"], jump);
            login
                .answer(login.attempt, ask["ask"].as_u64().unwrap(), prompt)
                .unwrap();
            assert_eq!(self.events.recv().await.unwrap().0, "dismiss");
        };
        let (mut result, ()) = tokio::join!(reply, answer);
        let HostAnswer::Password { value } = &mut result else {
            panic!("expected password")
        };
        value.zeroize();
    }
    async fn takes(&self) {
        use moke_ssh::{
            Hop,
            hooks::{AsyncHooks, Report},
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        let port = self.login.port().unwrap();
        let admitted = port
            .open_session(
                self.id().owner,
                crate::config::tests::jump::seed(&self.login),
                Membership::Absent,
                Box::new(move |opening| {
                    Box::pin(async move {
                        opening
                            .platform
                            .report(Hop::Target, Report::PasswordAccepted);
                        tx.send(()).unwrap();
                        Err(moke_ssh::SshError::Cancelled.into())
                    })
                }),
            )
            .await
            .unwrap();
        assert_eq!(admitted, moke_kernel::control::Admission::Accepted);
        rx.await.unwrap();
    }
    async fn accepted(&mut self) {
        let done = self
            .reply(HostRequest::Authenticated { approval: None })
            .await;
        assert!(matches!(done, HostAnswer::Done | HostAnswer::FormAnswered));
        self.login.settled(self.id(), true);
    }
}
