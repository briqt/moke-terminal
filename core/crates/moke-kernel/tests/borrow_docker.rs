// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Transfers over the connection of a terminal, on a disposable server. The
//! server with the limits that a test needs is started from a terminal on the
//! first one, and reached through a forward of that.
#![cfg(feature = "vt")]
use moke_domain::{
    CheckpointState as State, EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost,
    transfer_destination,
};
use moke_kernel::{
    Kernel,
    control::{Admission, Notice, OperationId},
    executor::Owner,
    files::{
        FileError, attach,
        local::{CreateKind, HostFd, OpenMode, OwnedFd},
        queue::{Command, Failure, Row},
        remote::Beside,
        transfer::{TransferCall, Transfers},
    },
    forward::{Conclusion, Target},
    platform::{HostAnswer, HostRequest},
    rules::{Context, InputResult, Source},
    session::{Input, MoshOptions, MoshText, Seed, Session, SshOptions, Text},
    store::{StoreCall, StoreReply, TransferBlock},
};
use moke_ssh::{IoKind, SshError};
use std::{
    collections::HashMap,
    env,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
    time::{Instant, sleep, sleep_until, timeout, timeout_at},
};

#[allow(dead_code, reason = "Other tests use the rest of it.")]
#[path = "support/front.rs"]
mod front;
use front::front_with_cut;

const MIB: usize = 1 << 20;
/// Serials of transfer attempts start here, those of terminals are below.
const ATTEMPTS: u64 = 1000;

fn fixture() -> String {
    env::var("MOKE_SSH_IT").unwrap()
}

fn target(addr: &str, use_mosh: bool) -> EffectiveTarget {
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

/// What the host knows and was asked.
#[derive(Default)]
struct Desk {
    /// Where each terminal leads.
    targets: HashMap<u64, EffectiveTarget>,
    /// The terminal that transfers go beside from now on.
    beside: u64,
    /// Passwords that terminals and transfers asked for.
    logins: (usize, usize),
    errors: Vec<FileError>,
}
impl Desk {
    /// Where a request of `source` leads, be it a terminal or a transfer.
    fn led(&self, source: u64) -> EffectiveTarget {
        let target = self.targets.get(&source);
        target.unwrap_or(&self.targets[&self.beside]).clone()
    }
}

async fn host(kernel: &'static Kernel, desk: Arc<Mutex<Desk>>, dir: PathBuf) {
    let port = &kernel.port;
    while let Ok(batch) = port.next_control().await {
        let mut finished = Vec::new();
        for item in &batch.items {
            match *item {
                Notice::Request { id, source } => {
                    let answer = match port.host_request(id).await {
                        Ok(Some((request, _))) => answer(
                            kernel,
                            &mut desk.lock().unwrap(),
                            &dir,
                            id.owner,
                            source,
                            request,
                        ),
                        _ => HostAnswer::Failed,
                    };
                    let _ = port.host_answer(id, answer).await;
                }
                Notice::Interrupt { id } => {
                    let _ = port.host_answer(id, HostAnswer::Failed).await;
                }
                // The requests of the kernel, unlike the terminals.
                Notice::Terminal { op, .. } if op.serial >= 1 << 63 => finished.push(op),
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

fn file(owner: OperationId, file: std::fs::File, uri: String) -> HostAnswer {
    HostAnswer::File {
        resource: owner.serial,
        fd: HostFd::from(OwnedFd::from(file)),
        uri,
        token: 0,
        seekable: true,
        syncable: true,
        adapted: false,
        actual_tree: None,
        size: None,
        modified: None,
    }
}

fn answer(
    kernel: &Kernel,
    desk: &mut Desk,
    dir: &Path,
    owner: OperationId,
    source: u64,
    request: HostRequest,
) -> HostAnswer {
    match request {
        HostRequest::Prepare => HostAnswer::Commands {
            startup: None,
            login: String::new(),
            trust_wait: false,
        },
        HostRequest::Route { .. } => HostAnswer::Route {
            lineage: 0,
            target: desk.led(source),
            epoch: 0,
        },
        HostRequest::Verify { .. } => HostAnswer::Verified {
            trusted: true,
            changed: false,
            notice: None,
        },
        HostRequest::Authenticate { .. } => {
            if source < ATTEMPTS {
                desk.logins.0 += 1;
            } else {
                desk.logins.1 += 1;
            }
            HostAnswer::Password {
                value: env::var("MOKE_SSH_IT_PASS").unwrap(),
            }
        }
        HostRequest::Banner { .. } | HostRequest::Authenticated { .. } => HostAnswer::Done,
        HostRequest::Storage { call } => HostAnswer::Storage {
            reply: match call {
                StoreCall::Transfers {
                    op: TransferBlock::Read,
                    ..
                } => StoreReply::Missing { version: 0 },
                StoreCall::Transfers {
                    op: TransferBlock::Write { .. },
                    ..
                } => StoreReply::Durable { version: 1 },
                _ => StoreReply::Sealed,
            },
        },
        HostRequest::Transfer { call } => match call {
            TransferCall::Attempt { attempt, .. } => HostAnswer::Attempt {
                resource: ATTEMPTS + attempt,
                target: desk.led(desk.beside),
                epoch: 0,
                binding: owner,
                session: Some(OperationId {
                    serial: desk.beside,
                    ..owner
                }),
            },
            TransferCall::Destination { .. } => HostAnswer::Destination {
                target: desk.led(source),
                epoch: 0,
                binding: owner,
            },
            TransferCall::Explain { root, .. } => {
                desk.errors.push(kernel.files.issue(root).unwrap());
                HostAnswer::Explained {
                    text: "explained".into(),
                }
            }
            TransferCall::Localize { problems } => HostAnswer::Localized {
                messages: vec!["failure".into(); problems.len()],
            },
            TransferCall::DrainPipes | TransferCall::Drain => HostAnswer::Done,
            TransferCall::Measure { .. } | TransferCall::Discard { .. } => HostAnswer::Failed,
        },
        HostRequest::FileStat { uri } => {
            let length = std::fs::metadata(uri).unwrap().len();
            HostAnswer::Stat {
                size: Some(length),
                modified: Some(1),
                length: Some(length),
            }
        }
        HostRequest::FileOpen { uri, mode } => {
            let opened = std::fs::File::options()
                .read(true)
                .write(matches!(mode, OpenMode::ReadWrite))
                .open(&uri);
            file(owner, opened.unwrap(), uri)
        }
        HostRequest::FileCreate {
            kind: CreateKind::Download { name, .. },
            ..
        } => {
            let path = dir.join(name);
            let made = std::fs::File::options()
                .create_new(true)
                .read(true)
                .write(true)
                .open(&path);
            file(owner, made.unwrap(), path.display().to_string())
        }
        _ => HostAnswer::Failed,
    }
}

struct Rig {
    kernel: &'static Kernel,
    desk: Arc<Mutex<Desk>>,
    queue: Arc<Transfers>,
    dir: PathBuf,
}
impl Rig {
    fn op(&self, serial: u64) -> OperationId {
        OperationId {
            instance: self.kernel.port.instance(),
            serial,
        }
    }
    /// A terminal at `addr` with a prompt. Transfers go beside it from now on.
    async fn terminal(&self, serial: u64, addr: &str, mosh: bool) -> Session {
        let (kernel, target) = (self.kernel, target(addr, mosh));
        let port = &kernel.port;
        let op = self.op(serial);
        {
            let mut desk = self.desk.lock().unwrap();
            desk.targets.insert(serial, target.clone());
            desk.beside = serial;
        }
        let seed = Seed {
            id: serial.to_string(),
            target,
            epoch: 0,
            text: Text::default(),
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
            let guard = self.op(serial + 500);
            port.open_mosh(op, guard, ssh, pools, seed, options).await
        } else {
            let options = SshOptions {
                startup: None,
                observer: None,
                observe_default: false,
                suppress_login: true,
                server: None,
            };
            let (member, connector) = options.link(kernel.ssh.clone());
            port.open_session(op, seed, member, connector).await
        };
        assert_eq!(admission.unwrap(), Admission::Accepted);
        let session = port.session(op).await.unwrap().unwrap();
        let end = Instant::now() + Duration::from_secs(15);
        while session.place().await.is_none() {
            let failure = session.turn(|d| d.failure()).await;
            assert!(Instant::now() < end, "no terminal, {failure:?}");
            sleep(Duration::from_millis(20)).await;
        }
        let context = Context {
            visible: true,
            epoch: 1,
            ..Context::default()
        };
        let shown = session.turn(move |d| d.context(context, 0)).await;
        shown.unwrap().unwrap();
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
    async fn shows(&self, session: &Session, what: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + Duration::from_secs(20);
        let mut seen = 0;
        loop {
            let text = session.turn(|d| d.terminal().transcript_text().unwrap());
            let text = text.await.unwrap();
            if what(&text) {
                return text;
            }
            let next = timeout_at(end, session.next(seen)).await;
            let next = next.unwrap_or_else(|_| panic!("the terminal shows\n{text}"));
            seen = next.unwrap().through;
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
        let lines: Vec<_> = before[start..].lines().skip(1).collect();
        lines.join("\n")
    }
    /// Starts a server with `options` from `session`, and the address at
    /// which it is reached here.
    async fn server(&self, session: &Session, options: &str) -> String {
        static STARTED: AtomicUsize = AtomicUsize::new(1);
        let started = STARTED.fetch_add(1, Ordering::Relaxed) as u64;
        let port = 20_000 + ((self.kernel.port.instance() + started) % 20_000) as u16;
        let key = format!("/tmp/key-{port}");
        // Short lines only, as one that wraps is not found again.
        for line in [
            format!("ssh-keygen -q -t ed25519 -N '' -f {key}"),
            format!("set -- -D -p {port} -h {key} -f /dev/null -o PidFile=none {options}"),
            "set -- \"$@\" -o ListenAddress=127.0.0.1 -o UsePAM=yes".into(),
            "set -- \"$@\" -o 'Subsystem=sftp internal-sftp'".into(),
            "(timeout 140 /usr/sbin/sshd \"$@\" >/dev/null 2>&1 &)".into(),
            format!("until ssh-keyscan -p {port} 127.0.0.1 2>&1 | grep -q ed25519; do :; done"),
        ] {
            self.shell(session, &line).await;
        }
        let target = Target {
            host: "127.0.0.1".into(),
            port,
        };
        let asked = session.forward_start(started, target, None);
        assert_eq!(asked, Admission::Accepted);
        match session.forward_outcome(started).await {
            Some(Conclusion::Started { local_port, .. }) => format!("127.0.0.1:{local_port}"),
            other => panic!("{other:?}"),
        }
    }
    fn path(&self, name: &str) -> String {
        format!("/tmp/{name}-{}", self.kernel.port.instance())
    }
    /// Queues a transfer of `name`, selected at the server of `session`.
    async fn enqueue(&self, name: &str, upload: bool, session: &Session) {
        let server = session.server_once_ready().await;
        let endpoint = {
            let desk = self.desk.lock().unwrap();
            desk.led(desk.beside).host.endpoint
        };
        let source = self.dir.join(name);
        let row = Row {
            id: name.into(),
            host: "a".into(),
            label: String::new(),
            upload,
            path: self.path(name.trim_end_matches(".back")),
            name: name.into(),
            uri: if upload {
                source.display().to_string()
            } else {
                String::new()
            },
            tree: String::new(),
            actual_tree: None,
            total: None,
            done: 0,
            state: State::Queued,
            error: None,
            size: None,
            modified: None,
            verified: Some(false),
            uid: None,
            gid: None,
            append: true,
            created: 0,
            destination: Some(transfer_destination(endpoint, None, None)),
            server,
            folder: upload.then(|| "/tmp".into()),
            restart: None,
            left: None,
            saved_as: None,
        };
        let queued = self
            .kernel
            .files
            .enqueue(self.queue.run, vec![(row, None)], None);
        queued.unwrap();
    }
    fn retry(&self, name: &str) {
        self.kernel.files.retry(self.queue.run, name, None, None);
    }
    /// The row of `name` once it is `wanted`.
    async fn row(&self, name: &str, wanted: impl Fn(&Row) -> bool) -> Row {
        let files = &self.kernel.files;
        let mut changes = files.changes();
        let found = async {
            loop {
                changes.borrow_and_update();
                let rows = files.snapshot(self.queue.run).unwrap().rows;
                let row = rows.into_iter().find(|r| r.id == name).unwrap();
                if wanted(&row) {
                    return row;
                }
                changes.changed().await.unwrap();
            }
        };
        let found = timeout(Duration::from_secs(60), found).await;
        found.unwrap_or_else(|_| {
            let rows = files.snapshot(self.queue.run).unwrap().rows;
            panic!("{name} stays {rows:?}")
        })
    }
    async fn ended(&self, name: &str) -> Row {
        self.row(name, |r| !r.active()).await
    }
    async fn done(&self, name: &str) {
        let row = self.ended(name).await;
        assert_eq!(row.state, State::Done, "{row:?} {:?}", self.errors());
    }
    fn errors(&self) -> Vec<FileError> {
        self.desk.lock().unwrap().errors.clone()
    }
    /// How many passwords terminals and transfers were asked for.
    fn logins(&self) -> (usize, usize) {
        self.desk.lock().unwrap().logins
    }
    fn write(&self, name: &str, size: usize) -> Vec<u8> {
        let bytes: Vec<u8> = (0..size).map(|i| ((i * 31) >> 3) as u8).collect();
        std::fs::write(self.dir.join(name), &bytes).unwrap();
        bytes
    }
    /// Sends `name` and brings it back, and compares the two.
    async fn there_and_back(&self, name: &str, session: &Session, size: usize) {
        let bytes = self.write(name, size);
        self.enqueue(name, true, session).await;
        self.done(name).await;
        let back = format!("{name}.back");
        self.enqueue(&back, false, session).await;
        self.done(&back).await;
        assert!(
            std::fs::read(self.dir.join(&back)).unwrap() == bytes,
            "{name}"
        );
    }
    async fn types(&self, session: &Session) {
        let word = self.shell(session, "echo still-$((1+1))").await;
        assert!(word.contains("still-2"), "{word}");
    }
}

fn run(test: impl AsyncFnOnce(&Rig)) {
    let kernel: &'static Kernel = Box::leak(Box::new(Kernel::new()));
    let instance = kernel.port.instance();
    let op = |serial| OperationId { instance, serial };
    let dir = env::temp_dir().join(format!("moke-borrow-it-{instance}"));
    std::fs::create_dir(&dir).unwrap();
    let desk = Arc::<Mutex<Desk>>::default();
    let limited = kernel.handle().block_on(async {
        tokio::spawn(host(kernel, desk.clone(), dir.clone()));
        let binding = op(901);
        assert_eq!(
            kernel.store.open(&kernel.port, binding),
            Admission::Accepted
        );
        let queue = Transfers::start(kernel, op(902), String::new()).unwrap();
        let rig = Rig {
            kernel,
            desk,
            queue,
            dir: dir.clone(),
        };
        let limited = timeout(Duration::from_secs(150), test(&rig)).await;
        rig.queue.stop().await;
        limited
    });
    std::fs::remove_dir_all(&dir).unwrap();
    limited.expect("the test ends in time");
}

fn refused(errors: &[FileError]) -> bool {
    matches!(
        errors,
        [FileError::Connect {
            error: SshError::NoChannel { .. },
            dial: None
        }]
    )
}

/// What is told where a transfer has no terminal to go beside.
fn gone() -> FileError {
    FileError::Connect {
        error: SshError::Io {
            kind: IoKind::Reset,
        },
        dial: None,
    }
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn transfers_go_over_the_connection_of_their_terminal_and_give_back_their_channels() {
    run(async |rig| {
        let first = rig.terminal(1, &fixture(), false).await;
        // One channel is left beside the terminal.
        let addr = rig.server(&first, "-o MaxSessions=2").await;
        let session = rig.terminal(2, &addr, false).await;
        for n in 0..4 {
            let name = format!("turn{n}");
            rig.there_and_back(&name, &session, 3 * MIB + n).await;
            rig.shell(&session, &format!("rm -- {}", rig.path(&name)))
                .await;
        }
        assert_eq!((rig.logins(), rig.errors()), ((2, 0), vec![]));
        session.stop();
        first.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn a_server_that_allows_no_further_channel_is_not_signed_in_to_again() {
    run(async |rig| {
        let first = rig.terminal(1, &fixture(), false).await;
        let addr = rig.server(&first, "-o MaxSessions=1").await;
        let session = rig.terminal(2, &addr, false).await;
        rig.write("full", 10);
        rig.enqueue("full", true, &session).await;
        let row = rig.ended("full").await;
        assert_eq!((row.state, row.done), (State::Failed, 0));
        assert!(refused(&rig.errors()), "{:?}", rig.errors());
        assert_eq!(rig.logins(), (2, 0));
        rig.types(&session).await;
        let there = rig
            .shell(&session, &format!("ls {} 2>&1", rig.path("full")))
            .await;
        assert!(there.contains("No such file"), "{there}");
        // The terminal ends while the transfer waits to ask once more.
        let log = rig.path("log");
        let options = format!("-o MaxSessions=1 -o LogLevel=DEBUG1 -E {log}");
        let addr = rig.server(&first, &options).await;
        let session = rig.terminal(3, &addr, false).await;
        rig.enqueue("full.back", false, &session).await;
        let refused = format!("until grep -q 'open failed' {log}; do sleep .02; done");
        rig.shell(&first, &refused).await;
        session.stop();
        rig.ended("full.back").await;
        assert_eq!(rig.errors().last(), Some(&gone()));
        rig.shell(&first, &format!("rm -- {log}")).await;
        first.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn a_transfer_goes_to_no_other_server_and_to_no_other_account() {
    run(async |rig| {
        let (lead, leads) = watch::channel(fixture());
        let name = format!("127.0.0.1:{}", front_with_cut(leads, None).await);
        let first = rig.terminal(1, &name, false).await;
        // The same address is another machine from now on. That refuses any
        // channel beside the terminal, so even asking for one would show.
        lead.send_replace(rig.server(&first, "-o MaxSessions=1").await);
        let second = rig.terminal(2, &name, false).await;
        assert_ne!(
            second.server_once_ready().await,
            first.server_once_ready().await
        );
        rig.write("machine", 10);
        rig.enqueue("machine", true, &first).await;
        let row = rig.ended("machine").await;
        assert_eq!(row.error, Some(Failure::OtherServer));
        // The right machine, but the terminal of somebody else there.
        {
            let mut other = target(&name, false);
            other.host.endpoint.username = "somebody".into();
            let mut desk = rig.desk.lock().unwrap();
            desk.beside = 1;
            desk.targets.insert(1, other);
        }
        rig.write("account", 10);
        rig.enqueue("account", true, &first).await;
        let row = rig.ended("account").await;
        let expected = Failure::Destination {
            upload: true,
            missing: false,
        };
        assert_eq!(row.error, Some(expected));
        let paths = ["machine", "account"].map(|name| rig.path(name)).join(" ");
        let there = rig.shell(&first, &format!("ls {paths} 2>&1")).await;
        assert_eq!(there.matches("No such file").count(), 2, "{there}");
        assert_eq!((rig.logins(), rig.errors()), ((2, 0), vec![]));
        second.stop();
        first.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn a_transfer_ends_with_its_terminal_and_goes_on_beside_the_next() {
    run(async |rig| {
        let addr = link(SLOW, Duration::ZERO).await;
        let mut session = rig.terminal(1, &addr, false).await;
        let size = 10 * MIB;
        let bytes = rig.write("large", size);
        let sent = rig.path("large");
        for (n, upload) in [(0, true), (1, false)] {
            let name = if upload { "large" } else { "large.back" };
            rig.enqueue(name, upload, &session).await;
            let mut before = 0;
            for (step, end) in ["lost", "closed", "left"].into_iter().enumerate() {
                let more = before + MIB as i64;
                rig.row(name, |r| r.done >= more).await;
                match end {
                    "lost" => rig.put(&session, "kill -9 $PPID\r").await,
                    "left" => rig.put(&session, "exit\r").await,
                    _ => session.stop(),
                }
                let row = rig.ended(name).await;
                assert_eq!(row.error, Some(Failure::Interrupted), "{upload} {end}");
                assert!(row.done >= more && row.done < size as i64, "{row:?}");
                before = row.done;
                // Nothing goes on without a terminal, and nobody is asked.
                rig.retry(name);
                let row = rig.ended(name).await;
                assert_eq!((row.state, row.done), (State::Failed, before));
                assert_eq!(rig.errors().last(), Some(&gone()), "{end}");
                session.stop();
                let serial = 2 + 3 * n + step as u64;
                session = rig.terminal(serial, &addr, false).await;
                rig.retry(name);
                rig.row(name, |r| r.done >= before).await;
            }
            rig.done(name).await;
        }
        assert!(std::fs::read(rig.dir.join("large.back")).unwrap() == bytes);
        assert_eq!(rig.logins(), (7, 0));
        rig.shell(&session, &format!("rm -- {sent}")).await;
        session.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn an_interrupted_transfer_leaves_the_connection_to_its_terminal() {
    run(async |rig| {
        let addr = link(SLOW, Duration::ZERO).await;
        let session = rig.terminal(1, &addr, false).await;
        let bytes = rig.write("large", 10 * MIB);
        for upload in [true, false] {
            let name = if upload { "large" } else { "large.back" };
            rig.enqueue(name, upload, &session).await;
            rig.row(name, |r| r.done >= MIB as i64).await;
            rig.kernel.files.command(rig.queue.run, Command::Interrupt);
            let row = rig.ended(name).await;
            assert_eq!(row.error, Some(Failure::Interrupted));
            rig.types(&session).await;
            rig.retry(name);
            rig.done(name).await;
        }
        assert!(std::fs::read(rig.dir.join("large.back")).unwrap() == bytes);
        assert_eq!((rig.logins(), rig.errors()), ((1, 0), vec![]));
        rig.shell(&session, &format!("rm -- {}", rig.path("large")))
            .await;
        session.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn new_keys_are_agreed_on_while_a_transfer_runs() {
    run(async |rig| {
        let first = rig.terminal(1, &fixture(), false).await;
        let addr = rig.server(&first, "-o RekeyLimit=1M").await;
        let session = rig.terminal(2, &addr, false).await;
        let typing = async {
            loop {
                rig.types(&session).await;
            }
        };
        tokio::select! {
            () = rig.there_and_back("rekey", &session, 40 * MIB) => (),
            () = typing => (),
        }
        rig.shell(&session, &format!("rm -- {}", rig.path("rekey")))
            .await;
        assert_eq!((rig.logins(), rig.errors()), ((2, 0), vec![]));
        session.stop();
        first.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture with a mosh server"]
fn a_transfer_goes_over_the_control_connection_of_a_mosh_terminal() {
    run(async |rig| {
        let (_lead, leads) = watch::channel(link(SLOW, Duration::ZERO).await);
        let (cut, cuts) = watch::channel(());
        let name = format!("127.0.0.1:{}", front_with_cut(leads, Some(cuts)).await);
        let session = rig.terminal(1, &name, true).await;
        rig.there_and_back("mosh", &session, 3 * MIB).await;
        let bytes = rig.write("large", 10 * MIB);
        rig.enqueue("large", true, &session).await;
        rig.row("large", |r| r.done >= MIB as i64).await;
        // Only that connection is lost, which the terminal gets again itself.
        cut.send_replace(());
        let row = rig.ended("large").await;
        assert_eq!(row.error, Some(Failure::Interrupted));
        rig.retry("large");
        rig.done("large").await;
        rig.enqueue("large.back", false, &session).await;
        rig.done("large.back").await;
        assert!(std::fs::read(rig.dir.join("large.back")).unwrap() == bytes);
        assert_eq!((rig.logins().1, rig.errors()), (0, vec![]));
        let paths = ["mosh", "large"].map(|name| rig.path(name)).join(" ");
        rig.shell(&session, &format!("rm -- {paths}")).await;
        session.stop();
    });
}

/// Slow enough that a few megabytes are still on their way when a test sees
/// the first of them arrive.
const SLOW: f64 = 5e6;

/// A link that carries `rate` bytes a second each way, whatever the number of
/// connections, and takes `delay` one way.
async fn link(rate: f64, delay: Duration) -> String {
    type Free = Arc<Mutex<Instant>>;
    async fn carry(
        mut from: impl AsyncReadExt + Unpin,
        mut to: impl AsyncWriteExt + Unpin + Send + 'static,
        free: Free,
        rate: f64,
        delay: Duration,
    ) {
        let (on, mut way) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
        tokio::spawn(async move {
            while let Some((due, bytes)) = way.recv().await {
                sleep_until(due).await;
                if to.write_all(&bytes).await.is_err() {
                    return;
                }
            }
        });
        let mut buffer = vec![0; 2800];
        while let Ok(n) = from.read(&mut buffer).await
            && n > 0
        {
            let sent = {
                let mut free = free.lock().unwrap();
                // Timers are late by a moment, which the link must not lose.
                let now = Instant::now() - Duration::from_millis(5);
                *free = (*free).max(now) + Duration::from_secs_f64(n as f64 / rate);
                *free
            };
            sleep_until(sent).await;
            if on.send((sent + delay, buffer[..n].to_vec())).is_err() {
                return;
            }
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let [up, down] = [(); 2].map(|()| Arc::new(Mutex::new(Instant::now())));
    tokio::spawn(async move {
        while let Ok((near, _)) = listener.accept().await {
            let far = TcpStream::connect(fixture()).await.unwrap();
            near.set_nodelay(true).unwrap();
            far.set_nodelay(true).unwrap();
            let ((near_in, near_out), (far_in, far_out)) = (near.into_split(), far.into_split());
            tokio::spawn(carry(near_in, far_out, up.clone(), rate, delay));
            tokio::spawn(carry(far_in, near_out, down.clone(), rate, delay));
        }
    });
    addr
}

/// How long each of some keys takes to show, in order of time.
async fn echoes(rig: &Rig, session: &Session) -> Vec<Duration> {
    let mut took = Vec::new();
    for round in 0..3 {
        let mut typed = format!("t{round}");
        rig.put(session, &typed).await;
        rig.shows(session, |t| t.trim_end().ends_with(&typed)).await;
        for key in "abcdefghijklmnop".chars() {
            sleep(Duration::from_millis(70)).await;
            typed.push(key);
            let began = Instant::now();
            rig.put(session, &key.to_string()).await;
            rig.shows(session, |t| t.trim_end().ends_with(&typed)).await;
            took.push(began.elapsed());
        }
        rig.put(session, "\u{15}").await;
        rig.shows(session, |t| t.trim_end().ends_with("ready>"))
            .await;
    }
    took.sort();
    took
}

#[test]
#[ignore = "requires a local secure shell fixture"]
fn what_is_typed_does_not_wait_long_behind_a_transfer() {
    run(async |rig| {
        let at = |took: &[Duration], part: usize| took[(took.len() - 1) * part / 100];
        for (mbit, trip) in [(5u32, 60), (20, 40)] {
            let rate = f64::from(mbit) * 125_000.0;
            let addr = link(rate, Duration::from_millis(trip / 2)).await;
            let session = rig.terminal(u64::from(mbit), &addr, false).await;
            let idle = echoes(rig, &session).await;
            let (name, back) = (format!("busy{mbit}"), format!("busy{mbit}.back"));
            // Enough for as long as the keys take.
            rig.write(&name, (rate * 14.0) as usize);
            for name in [&name, &back] {
                rig.enqueue(name, *name != back, &session).await;
                let from = rig.row(name, |r| r.done >= MIB as i64).await.done;
                let began = Instant::now();
                let busy = echoes(rig, &session).await;
                let sent = rig.row(name, |_| true).await.done - from;
                let speed = 100.0 * sent as f64 / began.elapsed().as_secs_f64() / rate;
                println!(
                    "{mbit} Mbit/s, {trip} ms, {name}: {:?} {:?} idle, {:?} {:?} with {speed:.0}%",
                    at(&idle, 50),
                    at(&idle, 95),
                    at(&busy, 50),
                    at(&busy, 95),
                );
                assert!(at(&busy, 50) < at(&idle, 50) + Duration::from_millis(100));
                rig.done(name).await;
            }
            rig.shell(&session, &format!("rm -- {}", rig.path(&name)))
                .await;
            session.stop();
        }
    });
}

/// A terminal on a link that lets batches grow, and a file to send over it.
async fn batches(rig: &Rig) -> Session {
    rig.write("queued", 40 * MIB);
    let addr = link(20e6, Duration::ZERO).await;
    rig.terminal(1, &addr, false).await
}
/// How much was sent when an upload is given up.
const SENT: u64 = 4 * MIB as u64;

impl Rig {
    /// Stops the program that serves the files of this very connection. A
    /// shell may have started it.
    async fn stop_serving(&self, session: &Session) {
        let find = "p=$(pgrep -P $PPID,$(pgrep -d, -P $PPID) sftp-server)";
        let stopped = format!("{find} && kill -STOP $p && echo stopped");
        assert_eq!(self.shell(session, &stopped).await, "stopped");
    }
    /// Lets it go on with what it got before the upload was given up. Of a
    /// batch that is not `confirmed`, only the part that was on its way may be
    /// in the file at `path` once it ends.
    async fn nothing_follows(&self, session: &Session, path: &str, confirmed: u64) {
        let go_on = "kill -CONT $p; while kill -0 $p 2>/dev/null; do sleep .02; done";
        self.shell(session, go_on).await;
        let size = self.shell(session, &format!("stat -c %s {path}")).await;
        let more = size.trim().parse::<u64>().unwrap() - confirmed;
        assert!(more < 256 * 1024, "{more} bytes after the cancel");
        self.shell(session, &format!("rm -- {path}")).await;
        self.types(session).await;
        assert_eq!((self.logins(), self.errors()), ((1, 0), vec![]));
    }
}

/// An upload puts a batch on the way at once. What the server did not take of
/// it must not arrive after the cancel, when the next one may already write.
#[test]
#[ignore = "requires a local secure shell fixture with a window well below a batch"]
fn a_cancelled_transfer_leaves_nothing_to_be_written() {
    run(async |rig| {
        let session = batches(rig).await;
        rig.enqueue("queued", true, &session).await;
        rig.row("queued", |r| r.done >= SENT as i64).await;
        rig.stop_serving(&session).await;
        let id = "queued".into();
        let queue = rig.queue.run;
        rig.kernel.files.command(queue, Command::Cancel { id });
        let row = rig.ended("queued").await;
        assert_eq!(row.state, State::Cancelled);
        let path = rig.path("queued");
        rig.nothing_follows(&session, &path, row.done as u64).await;
        session.stop();
    });
}

#[test]
#[ignore = "requires a local secure shell fixture with a window well below a batch"]
fn a_cancelled_paste_leaves_nothing_to_be_written() {
    run(async |rig| {
        let session = batches(rig).await;
        let user = env::var("MOKE_SSH_IT_USER").unwrap();
        let name = format!("pasted-{}", rig.kernel.port.instance());
        let (sent, mut progress) = watch::channel(0);
        let (owner, lane) = (Owner::default(), rig.kernel.lane.clone());
        let batch = attach::Attachment {
            owner: owner.clone(),
            connector: Beside {
                session: session.clone(),
            },
            local: attach::LocalPaths { lane: lane.clone() },
            lane,
            pools: &rig.kernel.pools,
            progress: sent,
            left: attach::Left::default(),
        };
        let source = attach::Source {
            uri: rig.dir.join("queued").display().to_string(),
            name: Some(name.clone()),
            mime: None,
            fallback: name.clone(),
        };
        let server = session.server_once_ready();
        let pasting = batch.upload(&user, server, vec![source], std::future::pending());
        let cancel = async {
            progress.wait_for(|sent| *sent >= SENT).await.unwrap();
            rig.stop_serving(&session).await;
            owner.revoke();
        };
        let (pasted, ()) = tokio::join!(pasting, cancel);
        let cancelled = attach::Error::File(FileError::Cancelled);
        assert_eq!(pasted.err(), Some(cancelled));
        let folder = moke_domain::attachment_directory(&user).unwrap();
        let confirmed = *progress.borrow();
        rig.nothing_follows(&session, &format!("{folder}/{name}"), confirmed)
            .await;
        session.stop();
    });
}
