// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Terminal session ownership. No window, graphics or apartment types here.
use crate::control::Desktop as Kernel;
use moke_desktop::windows::Launch;
use moke_domain::{EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost};
use moke_kernel::{
    control::{Admission, Notice, OperationId},
    rules::{Context, InputResult, Source, Stage},
    session::{Input, Seed, Session, Snapshot, Text},
};

use moke_vt::{
    Frame, Size,
    engine::{Mutation, Place, VtInput, VtScrollRoute},
};
use std::{sync::Arc, time::Duration};

pub type Result<T> = std::result::Result<T, &'static str>;

pub struct Shell {
    pub session: Session,
    pub question: u64,
    pub diagnostic: Arc<std::sync::OnceLock<i32>>,

    pub directory_token: Option<String>,
    pub control: Option<Arc<moke_pty::Control>>,
    pub(crate) op: OperationId,
    pub(crate) published: i64,
    pub through: u64,
    size: Size,
    pub history_generation: i64,
    pub encoding_revision: i64,
    epoch: i64,
    visible: bool,
}

fn seed(view: u64, size: Size) -> Seed {
    Seed {
        id: format!("local-{view}"),
        target: EffectiveTarget {
            host: RouteHost {
                id: "local".into(),
                telnet: false,
                use_mosh: false,
                auth: RouteAuth::Password,
                network_id: String::new(),
                jump_id: String::new(),
                endpoint: RouteEndpoint {
                    address: String::new(),
                    port: 0,
                    username: String::new(),
                },
            },
            jump: None,
            network: None,
        },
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
        size,
        cursor: 0,
        palette: None,
        history: 10_000,
        forwards: Vec::new(),
    }
}

impl Shell {
    #[cfg(test)]
    pub async fn open(
        kernel: &Kernel,
        view: u64,
        size: Size,
        program: moke_pty::Program,
        name: String,
    ) -> Result<Self> {
        Self::launch(
            kernel,
            view,
            size,
            Launch {
                directory_token: None,
                options: moke_desktop::ShellOptions {
                    program,
                    name,
                    version: "test".into(),
                },
                raw: Default::default(),
            },
        )
        .await
    }
    pub async fn launch(
        kernel: &Kernel,
        view: u64,
        size: Size,
        mut launch: Launch,
    ) -> Result<Self> {
        let port = &kernel.port;
        let op = OperationId {
            instance: port.instance(),
            serial: view,
        };

        let directory_token = launch.directory_token.take();
        let diagnostic = Arc::new(std::sync::OnceLock::new());
        let (membership, connector) = launch.link_diagnosed(diagnostic.clone());
        Self::start(
            port,
            op,
            seed(view, size),
            membership,
            connector,
            diagnostic,
            directory_token,
        )
        .await
    }
    pub async fn connect(
        kernel: &Kernel,
        login: Arc<moke_desktop::remote::Login>,
        size: Size,
    ) -> Result<Self> {
        let op = OperationId {
            instance: kernel.port.instance(),
            serial: login.attempt,
        };
        let mut spec = seed(op.serial, size);
        spec.target = login.host.target.clone();
        let (membership, connector) = moke_kernel::session::SshOptions {
            startup: None,
            observer: None,
            observe_default: false,
            suppress_login: false,
            server: None,
        }
        .link(kernel.ssh.clone());
        let port = login.port()?;
        kernel.register(login);
        let result = Self::start(
            &port,
            op,
            spec,
            membership,
            connector,
            Default::default(),
            None,
        )
        .await;
        if result.is_err() {
            kernel.unregister(op.serial)
        }
        result
    }
    async fn start(
        port: &moke_kernel::port::Port,
        op: OperationId,
        spec: Seed,
        membership: moke_kernel::session::Membership,
        connector: moke_kernel::session::Connector,
        diagnostic: Arc<std::sync::OnceLock<i32>>,
        directory_token: Option<String>,
    ) -> Result<Self> {
        let size = spec.size;
        if port
            .open_session(op, spec, membership, connector)
            .await
            .map_err(|_| "closed")?
            != Admission::Accepted
        {
            return Err("rejected");
        }
        let session = port
            .session(op)
            .await
            .map_err(|_| "closed")?
            .ok_or("start")?;
        Ok(Self {
            session,
            question: 0,
            diagnostic,
            published: 0,

            directory_token,
            control: None,
            op,
            through: 0,
            size,
            history_generation: 0,
            encoding_revision: 0,
            epoch: 0,
            visible: false,
        })
    }
    pub async fn close(self, kernel: &Kernel) {
        kernel.unregister(self.op.serial);
        self.session.stop();
        let port = &kernel.port;
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(item) = kernel.next(self.op).await {
                if matches!(item, Notice::Terminal {op,..} if op==self.op) {
                    break;
                }
            }
        })
        .await;
        let _ = port.dispose(self.op).await;
    }

    pub async fn resize(&mut self, size: Size) -> Result<()> {
        if self.size == size {
            return Ok(());
        }
        self.session
            .turn(move |d| d.control(Mutation::Resize { size, anchor: None }))
            .await
            .map_err(|_| "closed")?
            .map_err(|_| "resize")?;
        self.size = size;
        Ok(())
    }

    pub async fn visibility(&mut self, visible: bool) -> Result<()> {
        if self.epoch != 0 && self.visible == visible {
            return Ok(());
        }
        self.epoch += 1;
        let epoch = self.epoch;
        self.session
            .turn(move |d| {
                d.context(
                    Context {
                        visible,
                        epoch,
                        ..Default::default()
                    },
                    epoch as u64,
                )
            })
            .await
            .map_err(|_| "closed")?
            .map_err(|_| "context")?;
        self.visible = visible;
        Ok(())
    }
    pub async fn write(&self, input: Input, follow: bool) -> Result<()> {
        let question = self.question;
        self.session
            .turn(move |d| {
                if matches!(&input, Input::Encode(VtInput::Mouse { .. }, _))
                    && !matches!(
                        d.terminal()
                            .current_scroll_route(moke_vt::engine::VtScrollMode::Smart),
                        Ok(VtScrollRoute::Wheel | VtScrollRoute::Ignore)
                    )
                {
                    return Ok(());
                }
                if follow {
                    let _ = d.terminal().read_from(None);
                }
                match d.typed(question, input, Source::User) {
                    InputResult::Accepted => Ok(()),
                    InputResult::Busy => Err("busy"),
                    InputResult::TooLarge => Err("too_large"),
                    _ => Err("input"),
                }
            })
            .await
            .map_err(|_| "closed")?
    }
    pub async fn scroll(&self, lines: i32, frame: &Frame) -> Result<()> {
        let row = frame
            .first
            .saturating_sub(lines)
            .clamp(-(frame.history as i32), 0);
        let place = (row < 0).then_some(Place {
            history_generation: self.history_generation,
            position: frame.shift as i64 + i64::from(row),
        });
        self.session
            .turn(move |d| d.terminal().read_from(place))
            .await
            .map_err(|_| "closed")?
            .map_err(|_| "scroll")
    }
    pub async fn frame(&mut self) -> Result<Frame> {
        let session_id = format!("local-{}", self.op.serial);
        let count = self.size.rows as usize;
        let batch = (65536 / self.size.cols as usize).min(256);
        let (frame, published) = self
            .session
            .turn(move |d| {
                let t = d.terminal();
                let first = t.reading().map_or(0, |r| r.row.min(0));
                // Keep the lower edge available for a partially visible row.
                let count = count + usize::from(first < 0);
                let mut f = t.read_rows(t.version(), first, count.min(batch))?;
                while f.rows.len() < count {
                    let offset = f.rows.len();
                    let mut part = t.read_rows(
                        f.version,
                        first + offset as i32,
                        (count - offset).min(batch),
                    )?;
                    for row in &mut part.rows {
                        for c in &mut row.cells {
                            if let Some(index) = &mut c.link_index {
                                *index += f.links.len()
                            }
                        }
                    }
                    f.rows.extend(part.rows);
                    f.links.extend(part.links);
                }
                // Register the exact rows read above before any other turn
                // can change the screen. Never suppress display on a budget
                // miss: disable gestures until the next successful frame.
                let request = crate::selection::request(session_id, &f);
                let published = d
                    .frame(request)
                    .and_then(|snapshot| {
                        let stamp = snapshot.stamp().clone();
                        let id = stamp.frame_id;
                        d.confirm(stamp)?;
                        Ok(id)
                    })
                    .unwrap_or(0);
                Ok::<_, moke_vt::Error>((f, published))
            })
            .await
            .map_err(|_| "closed")?
            .map_err(|_| "frame")?;
        self.published = published;
        Ok(frame)
    }
}

pub fn next(shell: Option<&Shell>) -> impl Future<Output = Result<Snapshot>> + use<> {
    let shell = shell.map(|s| (s.session.clone(), s.through));
    async move {
        match shell {
            Some((s, after)) => s.next(after).await.map_err(|_| "closed"),
            None => std::future::pending().await,
        }
    }
}

pub fn ready(snapshot: &Snapshot) -> bool {
    snapshot.stage == Stage::Ready
}

use std::sync::atomic::{AtomicBool, Ordering};
pub struct PasteTarget {
    question: u64,
    session: Session,
    revision: i64,
    context: Context,
}
impl Shell {
    pub async fn end_paste(&self, bracket: Arc<AtomicBool>) -> Result<()> {
        // Test the flag inside the same queue that sends the opener. An
        // interrupted turn may already be enqueued but not have run yet.
        self.session
            .turn(move |d| {
                if bracket.load(Ordering::Acquire)
                    && d.input(Input::Bytes(b"\x1b[201~".to_vec()), Source::User)
                        != InputResult::Accepted
                {
                    return Err("input");
                }
                Ok(())
            })
            .await
            .map_err(|_| "closed")?
    }
    pub fn paste_target(&self) -> PasteTarget {
        PasteTarget {
            question: self.question,
            session: self.session.clone(),
            revision: self.encoding_revision,
            context: Context {
                visible: true,
                epoch: self.epoch,
                ..Default::default()
            },
        }
    }
}
impl PasteTarget {
    pub async fn send(
        self,
        text: String,
        cancel: Arc<AtomicBool>,
        bracket: Arc<AtomicBool>,
    ) -> Result<()> {
        use moke_vt::engine::VtExtraKey;
        if self.question != 0 {
            return self
                .session
                .turn(move |d| {
                    if cancel.load(Ordering::Acquire) {
                        return Err("cancelled");
                    }
                    match d.typed(self.question, Input::Bytes(text.into_bytes()), Source::User) {
                        InputResult::Accepted => Ok(()),
                        _ => Err("stale"),
                    }
                })
                .await
                .map_err(|_| "closed")?;
        }
        let expected = self.context;
        let revision = self.revision;
        // Encode once so CRLF, ESC filtering and bracketed-paste boundaries
        // are independent of transport chunk boundaries.
        let bytes = self
            .session
            .turn(move |d| {
                let t = d.terminal();
                let _ = t.read_from(None);
                t.encode_input(revision, VtInput::Paste { text })
            })
            .await
            .map_err(|_| "closed")?
            .map_err(|_| "changed")?
            .ok_or("input")?;
        let text = String::from_utf8(bytes).map_err(|_| "input")?;
        let mut rest = text.as_str();
        if let Some(inner) = rest
            .strip_prefix("\x1b[200~")
            .and_then(|s| s.strip_suffix("\x1b[201~"))
        {
            let flag = cancel.clone();
            self.session
                .turn(move |d| {
                    if flag.load(Ordering::Acquire) {
                        return Err("cancelled");
                    }
                    if d.input(Input::Bytes(b"\x1b[200~".to_vec()), Source::User)
                        != InputResult::Accepted
                    {
                        return Err("busy");
                    }
                    bracket.store(true, Ordering::Release);
                    Ok(())
                })
                .await
                .map_err(|_| "closed")??;
            rest = inner;
        }
        while !rest.is_empty() {
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled");
            }
            let (part, next) = rest.split_at(rest.floor_char_boundary(2048));
            let key = VtExtraKey::Macro {
                bytes: part.as_bytes().to_vec(),
            };
            let (tx, rx) = tokio::sync::oneshot::channel();
            // A receipt is sent on dequeue. Dropping the receiver withdraws
            // an outstanding chunk before the PTY writer can take it.
            self.session
                .turn(move |d| d.insert(VtInput::Extra { key, modifiers: 0 }, expected, tx))
                .await
                .map_err(|_| "closed")?;
            match rx.await.map_err(|_| "closed")? {
                InputResult::Accepted => (),
                InputResult::Busy => return Err("busy"),
                _ => return Err("cancelled"),
            }
            rest = next;
            if !rest.is_empty() {
                tokio::time::sleep(Duration::from_millis(4)).await;
            }
        }
        Ok(())
    }
}

#[test]
fn closing_a_session_preserves_another_sessions_request() {
    use moke_kernel::control::{Decision, PlatformReply, ReplyKind};
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        let scenario = async {
            let open = |id| {
                Shell::open(
                    &kernel,
                    id,
                    Size {
                        cols: 80,
                        rows: 24,
                        cell_width: 8,
                        cell_height: 18,
                    },
                    moke_pty::Program {
                        program: std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                            .join("System32")
                            .join("cmd.exe"),
                        args: ["/d", "/q"].map(Into::into).into(),
                        ..Default::default()
                    },
                    "cmd".into(),
                )
            };
            let mut first = open(1).await.unwrap();
            let mut second = open(2).await.unwrap();
            for s in [&mut first, &mut second] {
                loop {
                    let snap = next(Some(s)).await.unwrap();
                    s.through = snap.through;
                    assert!(!snap.stage.terminal());
                    if ready(&snap) {
                        break;
                    }
                }
            }
            let op = OperationId {
                serial: 3,
                ..second.op
            };
            assert_eq!(
                kernel
                    .port
                    .submit(op, ReplyKind::Permission, second.op.serial, 10000)
                    .await
                    .unwrap(),
                Admission::Accepted
            );
            first.close(&kernel).await;
            let id = loop {
                match kernel.next(second.op).await {
                    Some(Notice::Result { op: root, .. }) if root == second.op => continue,
                    Some(Notice::Request { id, .. }) => break id,
                    other => panic!("unexpected delivery {other:?}"),
                }
            };
            assert_eq!(id.owner, op);
            assert_eq!(
                kernel
                    .port
                    .reply(id, PlatformReply::Permission { granted: true })
                    .await
                    .unwrap(),
                Decision::Accepted
            );
            loop {
                let item = kernel.next(second.op).await.expect("dispatcher stopped");
                if matches!(item,Notice::Terminal{op:owner,..} if owner==op) {
                    break;
                }
            }
            let _ = kernel.port.dispose(op).await;
            second.close(&kernel).await;
        };
        tokio::time::timeout(Duration::from_secs(15), scenario)
            .await
            .unwrap()
    })
}
