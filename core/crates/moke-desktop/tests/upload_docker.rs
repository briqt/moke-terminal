// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Uploads over the connection of a terminal on a disposable server.
use moke_desktop::remote::upload::{local_batch, Batch, Goal, Report, Uploads};
use moke_domain::{EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost};
use moke_kernel::{
    Kernel,
    control::{Admission, Notice, OperationId},
    platform::{HostAnswer, HostRequest},
    port::Port,
    rules::{Context, InputResult, Source},
    session::{Input, MoshOptions, MoshText, Seed, Session, SshOptions, Text},
};
use serde_json::Value;
use sha2::Digest;
use std::{
    env,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn target(use_mosh: bool) -> EffectiveTarget {
    let addr = env::var("MOKE_SSH_IT").unwrap();
    let (host, port) = addr.rsplit_once(':').unwrap();
    EffectiveTarget {
        host: RouteHost {
            id: "a".into(),
            endpoint: RouteEndpoint {
                address: host.into(),
                port: port.parse().unwrap(),
                username: env::var("MOKE_SSH_IT_USER").unwrap(),
            },
            telnet: false,
            use_mosh,
            auth: RouteAuth::Password,
            jump_id: String::new(),
            network_id: String::new(),
        },
        jump: None,
        network: None,
    }
}

/// Trusts the server and counts how often it is asked for the password.
async fn host(port: Port, mosh: bool, logins: Arc<AtomicUsize>) {
    while let Ok(batch) = port.next_control().await {
        let mut finished = Vec::new();
        for item in &batch.items {
            match *item {
                Notice::Request { id, .. } => {
                    let answer = match port.host_request(id).await {
                        Ok(Some((HostRequest::Prepare, _))) => HostAnswer::Commands {
                            startup: None,
                            login: String::new(),
                            trust_wait: false,
                        },
                        Ok(Some((HostRequest::Route { .. }, _))) => HostAnswer::Route {
                            lineage: 0,
                            target: target(mosh),
                            epoch: 0,
                        },
                        Ok(Some((HostRequest::Verify { .. }, _))) => HostAnswer::Verified {
                            trusted: true,
                            changed: false,
                            notice: None,
                        },
                        Ok(Some((HostRequest::Authenticate { .. }, _))) => {
                            logins.fetch_add(1, Ordering::AcqRel);
                            HostAnswer::Password {
                                value: env::var("MOKE_SSH_IT_PASS").unwrap(),
                            }
                        }
                        Ok(Some((
                            HostRequest::Banner { .. } | HostRequest::Authenticated { .. },
                            _,
                        ))) => HostAnswer::Done,
                        _ => HostAnswer::Failed,
                    };
                    let _ = port.host_answer(id, answer).await;
                }
                Notice::Interrupt { id } => {
                    let _ = port.host_answer(id, HostAnswer::Failed).await;
                }
                Notice::Handoff { id, .. } | Notice::Release { id, .. } => finished.push(id.owner),
                _ => {}
            }
        }
        if port.ack(batch.instance, batch.sequence).await != Ok(true) {
            break;
        }
        for op in finished {
            let _ = port.dispose(op).await;
        }
    }
}

struct Rig {
    kernel: Kernel,
    mosh: bool,
    logins: Arc<AtomicUsize>,
    dir: PathBuf,
}
impl Rig {
    /// A terminal on show, with a prompt.
    async fn terminal(&self, serial: u64) -> Session {
        let (kernel, mosh) = (&self.kernel, self.mosh);
        let port = &kernel.port;
        let op = |serial| OperationId {
            instance: port.instance(),
            serial,
        };
        let seed = Seed {
            id: serial.to_string(),
            target: target(mosh),
            epoch: 0,
            text: Text {
                connecting: String::new(),
                failed: "failed".into(),
                errors: Default::default(),
                normal: "finished".into(),
                interrupted: "interrupted".into(),
                disconnected: "lost".into(),
                command_exit: String::new(),
            },
            size: moke_vt::Size {
                cols: 200,
                rows: 24,
                cell_width: 8,
                cell_height: 16,
            },
            cursor: 0,
            palette: None,
            history: 1000,
            forwards: Vec::new(),
        };
        let admission = if mosh {
            let options = MoshOptions {
                control_login: None,
                startup: None,
                observer: None,
                suppress_login: true,
                server: None,
                text: MoshText::default(),
            };
            let (ssh, pools) = (kernel.ssh.clone(), kernel.pools.clone());
            port.open_mosh(op(serial), op(serial + 1000), ssh, pools, seed, options)
                .await
        } else {
            let options = SshOptions {
                startup: None,
                observer: None,
                observe_default: false,
                suppress_login: true,
                server: None,
            };
            let (member, connector) = options.link(kernel.ssh.clone());
            port.open_session(op(serial), seed, member, connector).await
        };
        assert_eq!(admission.unwrap(), Admission::Accepted);
        let session = port.session(op(serial)).await.unwrap().unwrap();
        let end = Instant::now() + Duration::from_secs(15);
        while session.place().await.is_none() {
            let failure = session.turn(|d| d.failure()).await;
            assert!(Instant::now() < end, "no terminal, {failure:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let context = Context {
            visible: true,
            epoch: 1,
            ..Context::default()
        };
        let shown = session.turn(move |d| d.context(context, 0)).await;
        shown.unwrap().unwrap();
        // The line is complete only once the shell reads its input.
        self.shell(&session, "PS1='ready> '").await;
        session
    }
    async fn put(&self, session: &Session, text: &str) {
        let bytes = text.as_bytes().to_vec();
        let taken = session
            .turn(move |d| d.input(Input::Bytes(bytes), Source::User))
            .await;
        assert_eq!(taken.unwrap(), InputResult::Accepted);
    }
    /// Gives up the line at the prompt. What follows at once would be lost.
    async fn leave(&self, session: &Session) {
        self.put(session, "\u{3}").await;
        self.shows(session, |t| t.trim_end().ends_with("ready>"))
            .await;
    }
    async fn screen(&self, session: &Session) -> String {
        session
            .turn(|d| d.terminal().transcript_text().unwrap())
            .await
            .unwrap()
    }
    async fn shows(&self, session: &Session, what: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let text = self.screen(session).await;
            if what(&text) {
                return text;
            }
            assert!(Instant::now() < end, "the terminal shows\n{text}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    /// What the command prints.
    async fn shell(&self, session: &Session, command: &str) -> String {
        static LAST: AtomicUsize = AtomicUsize::new(0);
        let n = LAST.fetch_add(1, Ordering::Relaxed);
        self.put(session, &format!("{command}; echo end$((0+{n})).\r"))
            .await;
        let end = format!("end{n}.");
        let text = self.shows(session, |t| t.contains(&end)).await;
        let before = text.split(&end).next().unwrap();
        let start = before.rfind(&format!("$((0+{n})).")).unwrap();
        before[start..]
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn file(&self, name: &str, size: usize) -> Batch {
        let path = self.dir.join(name);
        let bytes: Vec<u8> = (0..size).map(|i| ((i * 31) >> 3) as u8).collect();
        std::fs::write(&path, bytes).unwrap();
        local_batch(&[path.to_str().unwrap().to_owned()]).unwrap()
    }
    async fn goal(&self, session: &Session) -> Goal {
        Goal {
            session: session.clone(),
            user: env::var("MOKE_SSH_IT_USER").unwrap(),
            place: session.place().await,
        }
    }
    fn uploads(&self) -> (Uploads, UnboundedReceiver<Report>) {
        let (tell, told) = unbounded_channel();
        let uploads = Uploads::new(&self.kernel, Arc::new(move |r| drop(tell.send(r))));
        (uploads, told)
    }
}

async fn until(told: &mut UnboundedReceiver<Report>, wanted: &str) -> Value {
    loop {
        match told.recv().await.unwrap() {
            Report::State(state) if state["state"] == wanted => return state,
            Report::State(state) => assert_eq!(state["state"], "sending", "{state} {wanted}"),
            Report::Refused(code) => panic!("{code}"),
        }
    }
}

fn token(state: &Value) -> u64 {
    state["token"].as_u64().unwrap()
}

fn run(mosh: bool, test: impl AsyncFnOnce(&Rig)) {
    let kernel = Kernel::new();
    let id = kernel.port.instance();
    let rig = Rig {
        mosh,
        logins: Arc::default(),
        dir: env::temp_dir().join(format!("moke-upload-it-{id}")),
        kernel,
    };
    std::fs::create_dir(&rig.dir).unwrap();
    rig.kernel.handle().block_on(async {
        tokio::spawn(host(rig.kernel.port.clone(), mosh, rig.logins.clone()));
        let bounded = tokio::time::timeout(Duration::from_secs(100), test(&rig));
        bounded.await.unwrap();
    });
    std::fs::remove_dir_all(&rig.dir).unwrap();
}

/// The picture arrives whole and private, its path stands at the prompt once
/// and nobody signed in again.
async fn sends_and_inserts(rig: &Rig) {
    let session = rig.terminal(1).await;
    let before = rig.logins.load(Ordering::Acquire);
    let (uploads, mut told) = rig.uploads();
    let name = format!("截图 {}.png", rig.kernel.port.instance());
    let safe = name.replace(' ', "-");
    let batch = rig.file(&name, 700_000);
    let local = std::fs::read(&batch.items[0].path).unwrap();
    rig.put(&session, "echo ").await;
    let goal = rig.goal(&session).await;
    uploads.send(move |_| Ok(batch), goal).unwrap();
    until(&mut told, "closed").await;
    let path = format!(
        "/tmp/moke-terminal-{}/{safe}",
        env::var("MOKE_SSH_IT_USER").unwrap()
    );
    // The space after it is there, a return is not.
    rig.shows(&session, |t| t.contains(&format!("echo {path}")))
        .await;
    rig.put(&session, "next\r").await;
    let text = rig
        .shows(&session, |t| t.contains(&format!("\n{path} next")))
        .await;
    assert_eq!(text.matches(&path).count(), 2, "{text}");
    let sum = rig
        .shell(
            &session,
            &format!("stat -c %a%s {path}; sha256sum < {path}"),
        )
        .await;
    assert!(sum.contains("600700000"), "{sum}");
    let digest = sha2::Sha256::digest(&local);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    assert!(sum.contains(&hex), "{sum}");
    assert_eq!(rig.logins.load(Ordering::Acquire), before);
    rig.shell(&session, &format!("rm -- {path}")).await;
    session.stop();
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn a_picture_goes_over_the_connection_of_its_terminal() {
    run(false, async |rig| {
        sends_and_inserts(rig).await;
        assert_eq!(rig.logins.load(Ordering::Acquire), 1);
    });
}

#[test]
#[ignore = "requires a local secure shell fixture with a mosh server"]
fn a_picture_goes_over_the_control_connection_of_a_mosh_terminal() {
    run(true, async |rig| sends_and_inserts(rig).await);
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn paths_wait_for_the_user_who_went_on_typing() {
    run(false, async |rig| {
        let session = rig.terminal(1).await;
        let (uploads, mut told) = rig.uploads();
        let name = format!("large-{}", rig.kernel.port.instance());
        let batch = rig.file(&name, 30 << 20);
        let started = Instant::now();
        let goal = rig.goal(&session).await;
        uploads.send(move |_| Ok(batch), goal).unwrap();
        rig.put(&session, "ls").await;
        let sent = until(&mut told, "sent").await;
        println!("30 MiB in {:?}", started.elapsed());
        assert!(!rig.screen(&session).await.contains(&name));
        // One at a time for a terminal, but this one is over.
        uploads.insert(token(&sent), &session).await.unwrap();
        until(&mut told, "closed").await;
        let path = format!(
            "ls/tmp/moke-terminal-{}/{name}",
            env::var("MOKE_SSH_IT_USER").unwrap()
        );
        rig.shows(&session, |t| t.contains(&path)).await;
        rig.leave(&session).await;
        rig.shell(&session, &format!("rm -- {}", &path[2..])).await;
        session.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn a_stopped_batch_removes_only_its_own_files_and_leaves_the_terminal() {
    run(false, async |rig| {
        let session = rig.terminal(1).await;
        let id = rig.kernel.port.instance();
        let (uploads, mut told) = rig.uploads();
        // A file of that name from before stays.
        let first = rig.file(&format!("part-{id}"), 10);
        uploads
            .send(move |_| Ok(first), rig.goal(&session).await)
            .unwrap();
        until(&mut told, "closed").await;
        rig.leave(&session).await;
        let mut batch = rig.file(&format!("part-{id}"), 10);
        batch
            .items
            .extend(rig.file(&format!("rest-{id}"), 200 << 20).items);
        uploads
            .send(move |_| Ok(batch), rig.goal(&session).await)
            .unwrap();
        let sending = told.recv().await;
        let Some(Report::State(sending)) = sending else {
            panic!("no progress");
        };
        assert!(sending["sent"].as_u64() > Some(10), "{sending}");
        // Somebody still types meanwhile.
        rig.put(&session, "echo typed-$((1+1))").await;
        let started = Instant::now();
        Uploads::finish(std::slice::from_ref(&uploads)).await;
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        until(&mut told, "closed").await;
        assert_eq!(
            uploads.insert(token(&sending), &session).await,
            Err("stale")
        );
        rig.put(&session, "\r").await;
        rig.shows(&session, |t| t.contains("\ntyped-2")).await;
        let dir = format!(
            "/tmp/moke-terminal-{}",
            env::var("MOKE_SSH_IT_USER").unwrap()
        );
        let left = rig.shell(&session, &format!("ls {dir} | grep {id}")).await;
        assert_eq!(left.trim(), format!("part-{id}"));
        rig.shell(&session, &format!("rm -- {dir}/part-{id}")).await;
        assert_eq!(rig.logins.load(Ordering::Acquire), 1);
        session.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn a_batch_cleans_up_before_its_terminal_leaves_the_connection() {
    run(false, async |rig| {
        let session = rig.terminal(1).await;
        let id = rig.kernel.port.instance();
        let (uploads, mut told) = rig.uploads();
        let mut batch = rig.file(&format!("first-{id}"), 10);
        batch
            .items
            .extend(rig.file(&format!("large-{id}"), 200 << 20).items);
        uploads
            .send(move |_| Ok(batch), rig.goal(&session).await)
            .unwrap();
        let sending = until(&mut told, "sending").await;
        uploads.interrupt().await;
        let failed = until(&mut told, "failed").await;
        assert_eq!(failed["code"], "disconnected");
        let dir = format!(
            "/tmp/moke-terminal-{}",
            env::var("MOKE_SSH_IT_USER").unwrap()
        );
        let there = format!("ls {dir} | grep -c -- -{id}");
        assert_eq!(rig.shell(&session, &there).await.trim(), "0");
        // It can be sent again, under the same names.
        uploads
            .confirm(token(&sending), rig.goal(&session).await)
            .unwrap();
        until(&mut told, "closed").await;
        rig.shows(&session, |t| {
            t.trim_end().ends_with(&format!("/large-{id}"))
        })
        .await;
        rig.leave(&session).await;
        assert_eq!(rig.shell(&session, &there).await.trim(), "2");
        rig.shell(&session, &format!("rm -- {dir}/*-{id}")).await;
        session.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn a_lost_connection_fails_the_batch_until_the_user_sends_it_again() {
    run(false, async |rig| {
        let session = rig.terminal(1).await;
        let id = rig.kernel.port.instance();
        let (uploads, mut told) = rig.uploads();
        let batch = rig.file(&format!("again-{id}"), 200 << 20);
        uploads
            .send(move |_| Ok(batch), rig.goal(&session).await)
            .unwrap();
        assert!(matches!(told.recv().await, Some(Report::State(_))));
        rig.put(&session, "kill -9 $PPID\r").await;
        let failed = until(&mut told, "failed").await;
        assert_eq!(failed["code"], "disconnected", "{failed}");
        // A new connection of the same terminal changes nothing by itself.
        let session = rig.terminal(2).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(told.try_recv().is_err());
        let started = Instant::now();
        uploads
            .confirm(token(&failed), rig.goal(&session).await)
            .unwrap();
        until(&mut told, "closed").await;
        println!("200 MiB in {:?}", started.elapsed());
        // The part which the first attempt left is gone, and its name is free.
        rig.shows(&session, |t| {
            t.trim_end().ends_with(&format!("/again-{id}"))
        })
        .await;
        rig.leave(&session).await;
        let dir = format!(
            "/tmp/moke-terminal-{}",
            env::var("MOKE_SSH_IT_USER").unwrap()
        );
        let left = rig
            .shell(&session, &format!("ls {dir} | grep again-{id}"))
            .await;
        assert_eq!(left.trim(), format!("again-{id}"));
        rig.shell(&session, &format!("rm -- {dir}/again-{id}"))
            .await;
        assert_eq!(rig.logins.load(Ordering::Acquire), 2);
        session.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn a_folder_somebody_else_can_read_takes_nothing() {
    run(false, async |rig| {
        let session = rig.terminal(1).await;
        let id = rig.kernel.port.instance();
        let (uploads, mut told) = rig.uploads();
        let dir = format!(
            "/tmp/moke-terminal-{}",
            env::var("MOKE_SSH_IT_USER").unwrap()
        );
        rig.shell(&session, &format!("mkdir -p {dir}; chmod 755 {dir}"))
            .await;
        let batch = rig.file(&format!("open-{id}"), 10);
        uploads
            .send(move |_| Ok(batch), rig.goal(&session).await)
            .unwrap();
        let failed = until(&mut told, "failed").await;
        assert_eq!(failed["code"], "unsafe");
        rig.shell(&session, &format!("chmod 700 {dir}")).await;
        // The connection was only borrowed.
        uploads
            .confirm(token(&failed), rig.goal(&session).await)
            .unwrap();
        until(&mut told, "closed").await;
        rig.leave(&session).await;
        rig.shell(&session, &format!("rm -- {dir}/open-{id}")).await;
        session.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn typing_stays_possible_during_an_upload() {
    run(false, async |rig| {
        let session = rig.terminal(1).await;
        let id = rig.kernel.port.instance();
        let (uploads, mut told) = rig.uploads();
        let echo = async || {
            let mut slowest = Duration::ZERO;
            for key in ["a", "b", "c", "d", "e", "f"] {
                let started = Instant::now();
                rig.put(&session, key).await;
                rig.shows(&session, |t| t.trim_end().ends_with(key)).await;
                slowest = slowest.max(started.elapsed());
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            rig.leave(&session).await;
            slowest
        };
        let idle = echo().await;
        let batch = rig.file(&format!("busy-{id}"), 3 << 20);
        let started = Instant::now();
        uploads
            .send(move |_| Ok(batch), rig.goal(&session).await)
            .unwrap();
        let busy = echo().await;
        // Whatever the link: what is typed does not wait behind the file.
        println!("echo {idle:?} idle, {busy:?} during the upload");
        assert!(busy < idle + Duration::from_secs(1), "{idle:?} {busy:?}");
        until(&mut told, "sent").await;
        println!("3 MiB in {:?}", started.elapsed());
        let dir = format!(
            "/tmp/moke-terminal-{}",
            env::var("MOKE_SSH_IT_USER").unwrap()
        );
        rig.shell(&session, &format!("rm -- {dir}/busy-{id}")).await;
        session.stop();
    });
}
