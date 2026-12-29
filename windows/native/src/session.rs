// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Terminal session ownership. No window, graphics or apartment types here.
use crate::control::Desktop as Kernel;
use moke_desktop::{find, windows::Launch};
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
    pub local: Option<moke_desktop::local_shell::PasteShell>,
    id: String,
    pub question: u64,
    answered: Arc<AtomicU64>,
    pub diagnostic: Arc<std::sync::OnceLock<i32>>,

    pub directory_token: Option<String>,
    pub control: Option<Arc<moke_pty::Control>>,
    pub(crate) op: OperationId,
    inbox: moke_desktop::control::Inbox,
    pub(crate) published: i64,
    pub through: u64,
    size: Size,
    pub history_generation: i64,
    pub encoding_revision: i64,
    context: Context,
    pub(crate) visibility_owner: Arc<()>,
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
        palette: Some(moke_domain::colors::palette("default", "").table()),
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
    /// Shows the sample as if a program had drawn it. Nothing reads its input.
    #[cfg(test)]
    pub async fn sample(kernel: &Kernel, view: u64, size: Size, sample: Vec<u8>) -> Result<Self> {
        let link = moke_kernel::session::Local::preview(sample).ok_or("invalid")?;
        let (membership, connector) = link.link();
        let op = OperationId {
            instance: kernel.port.instance(),
            serial: view,
        };
        let seed = seed(view, size);
        let quiet = Default::default();
        Self::start(
            &kernel.port,
            kernel.listen(op).ok_or("rejected")?,
            seed,
            membership,
            connector,
            quiet,
            None,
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
            kernel.listen(op).ok_or("rejected")?,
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
        link: &moke_desktop::remote::sessions::Link,
        size: Size,
    ) -> Result<Self> {
        let op = OperationId {
            instance: kernel.port.instance(),
            serial: login.attempt,
        };
        let inbox = kernel.listen(op).ok_or("rejected")?;
        let session = kernel
            .open_remote(login, link, seed(op.serial, size))
            .await?;
        Ok(Self::bound(
            session,
            link.scope.connection_id.clone(),
            inbox,
            size,
            Default::default(),
            None,
        ))
    }
    async fn start(
        port: &moke_kernel::port::Port,
        inbox: moke_desktop::control::Inbox,
        spec: Seed,
        membership: moke_kernel::session::Membership,
        connector: moke_kernel::session::Connector,
        diagnostic: Arc<std::sync::OnceLock<i32>>,
        directory_token: Option<String>,
    ) -> Result<Self> {
        let op = inbox.owner();
        let size = spec.size;
        let id = spec.id.clone();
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
        Ok(Self::bound(
            session,
            id,
            inbox,
            size,
            diagnostic,
            directory_token,
        ))
    }
    fn bound(
        session: Session,
        id: String,
        inbox: moke_desktop::control::Inbox,
        size: Size,
        diagnostic: Arc<std::sync::OnceLock<i32>>,
        directory_token: Option<String>,
    ) -> Self {
        Self {
            local: None,
            session,
            id,
            question: 0,
            answered: Default::default(),
            diagnostic,
            published: 0,

            directory_token,
            control: None,
            op: inbox.owner(),
            inbox,
            through: 0,
            size,
            history_generation: 0,
            encoding_revision: 0,
            context: Context::default(),
            visibility_owner: Default::default(),
        }
    }
    pub async fn close(self, kernel: &Kernel) {
        drop(self.visibility_owner);
        #[cfg(not(test))]
        crate::clipboard::discard_revoked();
        kernel.unregister(self.op.serial);
        self.session.stop();
        let port = &kernel.port;
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(item) = self.inbox.next().await {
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

    pub fn pane_sample(&self) -> u64 {
        self.context.sample
    }
    #[cfg(test)]
    pub fn visibility_epoch(&self) -> i64 {
        self.context.epoch
    }

    pub async fn visibility(&mut self, visible: bool) -> Result<()> {
        if self.context.epoch != 0 && self.context.visible == visible {
            return Ok(());
        }
        self.renew_visibility(visible).await
    }
    pub async fn renew_visibility(&mut self, visible: bool) -> Result<()> {
        self.visibility_owner = Arc::new(());
        #[cfg(not(test))]
        crate::clipboard::discard_revoked();
        self.bind_context(Context {
            visible,
            epoch: self.context.epoch + 1,
            ..self.context
        })
        .await
    }
    pub async fn bind_pane(&mut self, sample: u64) -> Result<()> {
        self.bind_context(Context {
            sample,
            ..self.context
        })
        .await
    }
    async fn bind_context(&mut self, context: Context) -> Result<()> {
        self.session
            .turn(move |d| d.context(context, context.epoch as u64))
            .await
            .map_err(|_| "closed")?
            .map_err(|_| "context")?;
        self.context = context;
        Ok(())
    }
    pub async fn text(&self, mut text: moke_desktop::remote::InputText) -> Result<()> {
        let question = self.question;
        if question == 0 {
            return self
                .write(Input::Bytes(std::mem::take(&mut *text).into_bytes()), true)
                .await;
        }
        // Plain commits contain no editing keys or line endings. Keep the
        // wiping owner in the turn until the kernel takes the answer, even
        // when the session closes before the turn can run.
        self.session
            .turn(move |d| {
                let _ = d.terminal().read_from(None);
                d.paste_answer(question, std::mem::take(&mut *text))
                    .map(|_| ())
                    .map_err(|_| "input")
            })
            .await
            .map_err(|_| "closed")?
    }

    pub async fn write(&self, input: Input, follow: bool) -> Result<()> {
        self.send([input], follow).await
    }
    /// Nothing else comes between the inputs.
    pub async fn send<const N: usize>(&self, inputs: [Input; N], follow: bool) -> Result<()> {
        let question = self.question;
        #[cfg(test)]
        crate::worker::tests::record(&inputs);
        self.session
            .turn(move |d| {
                if inputs
                    .iter()
                    .any(|input| matches!(input, Input::Encode(VtInput::Mouse { .. }, _)))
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
                for input in inputs {
                    match d.typed(question, input, Source::User) {
                        InputResult::Accepted => (),
                        InputResult::Busy => return Err("busy"),
                        InputResult::TooLarge => return Err("too_large"),
                        _ => return Err("input"),
                    }
                }
                Ok(())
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
    pub async fn frame(
        &mut self,
        query: Option<(find::Search, i32)>,
    ) -> Result<(Frame, Option<find::Update>)> {
        let has_base = self.published != 0;
        let session_id = self.id.clone();
        let count = self.size.rows as usize;
        let batch = (65536 / self.size.cols as usize).min(256);
        let (frame, published, found) = self
            .session
            .turn(move |d| {
                let t = d.terminal();
                let mut found = query.map(|(q, covered)| {
                    find::capture(
                        t,
                        q,
                        crate::selection::BINDING,
                        has_base,
                        count as i32,
                        covered,
                    )
                });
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
                        if let Some(update) = &mut found
                            && matches!(update.report.status, find::Status::Found(..))
                        {
                            update.marks = snapshot.find_highlights().into();
                        }
                        Ok(id)
                    })
                    .unwrap_or_else(|error| {
                        if let Some(update) = &mut found {
                            update.unconfirmed(error);
                        }
                        0
                    });
                Ok::<_, moke_vt::Error>((f, published, found))
            })
            .await
            .map_err(|_| "closed")?
            .map_err(|_| "frame")?;
        self.published = published;
        Ok((frame, found))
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

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
pub struct PasteTarget {
    question: u64,
    answered: Arc<AtomicU64>,
    session: Session,
    revision: i64,
    context: Context,
}
impl Shell {
    // A transfer can finish before its next snapshot. Don't replay
    // deferred keys or accept another input for a submitted question.
    pub fn answer_submitted(&self) -> bool {
        self.question != 0 && self.answered.load(Ordering::Acquire) == self.question
    }
    pub fn paste_target(&self) -> PasteTarget {
        PasteTarget {
            question: self.question,
            answered: self.answered.clone(),
            session: self.session.clone(),
            revision: self.encoding_revision,
            context: self.context,
        }
    }
}
impl PasteTarget {
    pub async fn prepare(
        self,
        mut text: moke_desktop::remote::InputText,
        cancel: Arc<AtomicBool>,
        revoked: Arc<AtomicBool>,
        opening: Option<Arc<AtomicBool>>,
    ) -> Result<Option<moke_kernel::session::Paste>> {
        // Login answers stay on their original question. They never become
        // terminal paste previews, even if the clipboard includes a return.
        if self.question != 0 {
            return self
                .session
                .turn(move |d| {
                    if cancel.load(Ordering::Acquire)
                        || revoked.load(Ordering::Acquire)
                        || opening.is_some_and(|flag| flag.load(Ordering::Acquire))
                        || d.encoding_revision() != self.revision
                    {
                        return Err("cancelled");
                    }
                    let submitted = d
                        .paste_answer(self.question, std::mem::take(&mut *text))
                        .map_err(|_| "cancelled")?;
                    if submitted {
                        self.answered.store(self.question, Ordering::Release);
                    }
                    Ok(None)
                })
                .await
                .map_err(|_| "closed")?;
        }
        self.session
            .prepare_paste(std::mem::take(&mut *text), self.revision, self.context)
            .await
            .map(Some)
            .map_err(|_| "cancelled")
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
                match second.inbox.next().await {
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
                let item = second.inbox.next().await.expect("dispatcher stopped");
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
