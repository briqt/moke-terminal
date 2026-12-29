// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::{
    control::Inbox,
    remote::{Login, sessions::Link},
    unix::{Process, Started, local_seed},
};
use moke_kernel::{
    control::{Admission, Notice, OperationId},
    rules::{Context, Source},
    session::Session,
};
use moke_vt::engine::Mutation;

/// The macOS and Linux windows have one sentence for a host that cannot be
/// reached. They get the code of it until they show `message::text`.
fn known(code: &'static str) -> &'static str {
    match code {
        "unknownHost" | "hostRefused" | "hostUnreachable" | "jumpRefused" | "jumpUnreachable"
        | "beyondJump" | "networkUnreachable" | "connectTimeout" | "reset" | "disconnected"
        | "protocol" | "timeout" => "connect",
        "authInput" => "auth",
        code => code,
    }
}

pub(super) struct Pane {
    pub view: u64,
    pub attempt: u64,
    pub name: String,
    pub row: rows::Row,
    id: String,
    pub session: Session,
    inbox: Inbox,
    pub opening: Option<(u64, Flag)>,
    pub remote: Option<(Arc<Login>, Arc<Link>)>,
    started: Option<Started>,
    pub process: Option<Process>,
    monitor: tokio::task::JoinHandle<()>,
    pub context: Context,
    pub stage: Stage,
    waiting: Option<(&'static str, u64)>,
    pub question: u64,
    pub dirty: bool,
    pub mouse: mouse::Mouse,
    pub find: crate::find::Finder,
    pub find_retry: Option<tokio::time::Instant>,
    pub find_covered: i32,
    pub find_epoch: u64,
    size: Size,
    last: Value,
    pub list: Value,
    pub remote_name: String,
    pub destination: &'static str,
    pub wait: Option<crate::remote::sessions::desktop::Attachment>,
    pub proof: Option<crate::remote::sessions::CloseProof>,
    pub picker: Option<(u64, Arc<Link>)>,
}

impl Pane {
    pub async fn open<W: Wake + Send + Sync + 'static>(
        w: &Window<'_, W>,
        c: &Command,
        reference: Option<&Value>,
        previous: Option<&Pane>,
        staged: Option<Arc<Link>>,
    ) -> Result<Self> {
        let d = w.desktop;
        let view = c.view;
        let attempt = w.attempt;
        let owner = OperationId {
            instance: d.port.instance(),
            serial: attempt,
        };
        let inbox = d.listen(owner).ok_or("rejected")?;
        let mut seed = local_seed(format!("local-{attempt}"), w.size);
        seed.palette = Some(w.colors().0.table());
        let mut remote = None;
        let mut started = None;
        let (name, port, membership, connector) = if reference.is_some() || staged.is_some() {
            let previous = previous
                .and_then(|p| p.remote.as_ref())
                .map(|(_, link)| link.as_ref());
            let host = match &staged {
                Some(link) => link.host.clone(),
                None => {
                    d.catalog
                        .opening(reference.ok_or("invalid")?, previous.map(|l| &l.host))
                        .await?
                }
            };
            let name = host.card["address"].as_str().ok_or("invalid")?.to_owned();
            let shared = w.shared.clone();
            let login = Login::new(
                d.port.clone(),
                host.clone(),
                attempt,
                d.catalog.clone(),
                c.cancel.clone(),
                move |event, body| shared.events.notify(view, event, body),
            );
            let port = login.port()?;
            let link = match staged {
                Some(link) => link,
                None => d.sessions.open_link(host, previous).await?,
            };
            let options = match link.options() {
                Ok(options) => options,
                Err(code) => {
                    d.sessions.rejected(&link).await;
                    d.sessions.close(&link).await;
                    return Err(code);
                }
            };
            seed.id = link.scope.connection_id.clone();
            seed.target = login.host.target.clone();
            let (membership, connector) = options.link(d.ssh.clone());
            d.sessions.adopt(&link);
            w.shared.events.notify(
                view,
                "session",
                json!({"source":login.host.card["source"],
                "name":name,"title":name,"phase":"starting","stage":"connecting",
                "attempt":attempt,"question":0,"paneSample":0}),
            );
            d.register(login.clone());
            remote = Some((login, link));
            (name, port, membership, connector)
        } else {
            let launch = w.launch(&c.args).await?;
            let name = launch.name.clone();
            let (membership, connector, receipt) = launch.link_observed();
            started = Some(receipt);
            (name, d.port.clone(), membership, connector)
        };
        let id = seed.id.clone();
        let admitted =
            port.open_session(owner, seed, membership, connector).await == Ok(Admission::Accepted);
        let Some(session) = (if admitted {
            port.session(owner).await.ok().flatten()
        } else {
            None
        }) else {
            if let Some((_, link)) = &remote {
                d.unregister(attempt);
                d.sessions.rejected(link).await;
                d.sessions.close(link).await;
            }
            if admitted {
                let _ = port.dispose(owner).await;
            }
            return Err("start");
        };
        let tx = w.tx.clone();
        let watch = session.clone();
        let monitor = tokio::spawn(async move {
            let mut through = 0;
            loop {
                let update = watch.next(through).await.ok();
                if let Some(s) = &update {
                    through = s.through;
                }
                let last = update.as_ref().is_none_or(|s| s.stage.terminal());
                let (ack, wait) = oneshot::channel();
                if tx
                    .send(Work::Update(view, attempt, update.map(Box::new), ack))
                    .await
                    .is_err()
                    || last
                    || wait.await.is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            view,
            attempt,
            id,
            name,
            row: Default::default(),
            session,
            inbox,
            remote,
            started,
            process: None,
            monitor,
            opening: Some((c.id, c.cancel.clone())),
            stage: Stage::Connecting,
            waiting: None,
            context: Context::default(),
            size: w.size,
            dirty: false,
            mouse: Default::default(),
            find: Default::default(),
            find_retry: None,
            find_covered: 0,
            find_epoch: 0,
            question: 0,
            last: Value::Null,
            list: Value::Null,
            remote_name: String::new(),
            destination: "pending",
            wait: None,
            proof: None,
            picker: None,
        })
    }

    pub fn cancelled(&self) -> bool {
        self.opening
            .as_ref()
            .is_some_and(|(_, flag)| flag.load(Ordering::Acquire))
    }

    pub fn publish<W: Wake>(&mut self, events: &Events<W>) {
        let (phase, stage) = match self.stage {
            Stage::Ready => ("ready", self.link().map_or("ready", |l| l.ready_stage())),
            Stage::Asking => ("starting", "asking"),
            Stage::Ended => ("ended", "disconnected"),
            s if s.terminal() => ("failed", "disconnected"),
            _ => ("starting", "connecting"),
        };
        let mut body = json!({"source":self.remote.as_ref().map_or("local",|(l,_)|l.host.card["source"].as_str().unwrap_or("saved")),
            "name":self.name,"title":self.row.text.title,"idle":self.row.text.idle,"userTitle":self.row.custom,"phase":phase,"stage":stage,"attempt":self.attempt,
            "question":self.question,"paneSample":0});
        if let Some((login, link)) = &self.remote {
            if let Some((state, age)) = self.waiting {
                body["moshWait"] = state.into();
                body["moshSeconds"] = age.into();
            }
            body["tmux"] = link.enabled.into();
            body["paneSample"] = self.context.sample.into();
            if link.enabled {
                body["remoteList"] = self.list.clone();
                body["remoteName"] = self.remote_name.clone().into();
                body["destination"] = self.destination.into();
            }
            body["jump"] = login.on_jump().into();
            body["host"] = login.host.card.clone();
            if let Some((saved, presented)) = login.change() {
                body["oldFingerprint"] = saved.into();
                body["newFingerprint"] = presented.into();
            }
        }
        if body != self.last {
            events.notify(self.view, "session", body.clone());
            self.last = body;
        }
    }
    pub fn update<W: Wake>(&mut self, events: &Events<W>, snap: Option<&Snapshot>) {
        if self.cancelled() {
            return;
        }
        self.collect_process();
        if let Some(s) = snap {
            self.row.observe(s);
        }
        self.waiting = crate::remote::mosh_wait(snap.and_then(|s|s.mosh));
        self.stage = snap.map_or(Stage::Failed, |s| s.stage);
        self.question = snap.map_or(0, |s| s.question);
        self.dirty |= snap.is_some();
        if self.stage == Stage::Ready && self.link().is_some_and(|l| l.enabled) {
            return;
        }
        if self.stage.terminal() {
            self.wait = None;
        }
        self.publish(events);
        if (self.stage == Stage::Ready || self.stage.terminal())
            && let Some((id, _)) = self.opening.take()
        {
            let result = if self.stage == Stage::Ready {
                Ok(Some(json!({"view":self.view})))
            } else {
                Err(self.remote.as_ref().map_or("shell", |(login, _)| {
                    known(login.failure(snap.and_then(|s| s.failure.as_ref())))
                }))
            };
            events.complete_open(self.view, id, result);
        }
    }
    pub async fn show(&mut self, visible: bool, binding: u64, size: Size) {
        let mut ctx = self.context;
        if ctx.visible != visible {
            ctx.epoch += 1;
            ctx.visible = visible;
        }
        let resize = visible && self.size != size;
        if self.context == ctx && !resize {
            return;
        }
        self.mouse.reset();
        let ok = self
            .session
            .turn(move |d| {
                if !visible {
                    d.detach(binding as i64);
                }
                d.context(ctx, ctx.epoch as u64)?;
                if resize {
                    d.control(Mutation::Resize { size, anchor: None })?;
                }
                Ok::<_, moke_vt::Error>(())
            })
            .await;
        if matches!(ok, Ok(Ok(()))) {
            self.context = ctx;
            if visible {
                self.size = size;
                self.dirty = true;
            }
        }
    }
    pub async fn capture(&mut self, binding: u64, serial: u64) -> Result<(Image, Drawn)> {
        let id = self.id.clone();
        let size = self.size;
        let mut crop = crate::pointer::crop_pixels(self.mouse.cropped, size.cell_height);
        let query = self.find.request(self.find_covered);
        let has_base = self.mouse.has_base();
        self.find_retry = None;
        let result = self
            .session
            .turn(move |d| {
                crate::find::read_frame(d, id, binding as i64, size, has_base, query, crop > 0)
            })
            .await
            .map_err(|_| "closed")?;
        let crate::find::Candidate {
            frame,
            frozen,
            update,
        } = result.map_err(|_| "frame")?;
        self.find_epoch = frame.epoch;
        let query_id = update.as_ref().map(|u| u.query.id as u64);
        if let Some(update) = update {
            if update.align_top {
                self.mouse.cropped = 0;
                crop = 0;
            }
            self.find.stage(update);
        }
        let frozen = frozen.map_err(|e| {
            self.find.unconfirmed(e);
            "frame"
        })?;
        if frame.rows.len() <= usize::from(frame.size.rows) {
            crop = 0;
        }
        let focus = Focus {
            view: self.view,
            binding,
            attempt: self.attempt,
            question: self.question,
        };
        let (mut image, drawn) =
            self.mouse
                .image(focus, self.context.sample, serial, frame, frozen, crop);
        if let Some(query) = query_id {
            image.add_matches(query, &self.find.marks);
        }
        Ok((image, drawn))
    }

    pub async fn write(
        &self,
        question: u64,
        key: Option<VtInput>,
        text: Option<InputText>,
    ) -> Result<()> {
        self.session
            .turn(move |d| {
                let input = match (key, text) {
                    (Some(key), None) => Input::Encode(key, 1),
                    (None, Some(mut text)) => {
                        let text = std::mem::take(&mut *text);
                        if question != 0 {
                            return d
                                .paste_answer(question, text)
                                .map(|_| ())
                                .map_err(|_| "stale");
                        }
                        Input::Bytes(text.into_bytes())
                    }
                    _ => return Err("invalid"),
                };
                let _ = d.terminal().read_from(None);
                match d.typed(question, input, Source::User) {
                    InputResult::Accepted => Ok(()),
                    InputResult::Busy => Err("busy"),
                    _ => Err("stale"),
                }
            })
            .await
            .map_err(|_| "closed")?
    }
    fn collect_process(&mut self) {
        if let Some(started) = &mut self.started
            && let Ok(process) = started.try_recv()
        {
            self.process = process.ok();
            self.started = None;
        }
    }
    pub async fn foreground(&mut self) -> Foreground {
        if self.stage.terminal() {
            return Foreground::Idle;
        }
        self.collect_process();
        if let Some(p) = &self.process {
            p.foreground().await
        } else {
            Foreground::Unknown
        }
    }

    pub async fn close(mut self, d: &Desktop) -> Result<()> {
        self.monitor.abort();
        d.unregister(self.attempt);
        self.session.stop();
        let op = self.inbox.owner();
        let stopped = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(item) = self.inbox.next().await {
                if matches!(item,Notice::Terminal{op:id,..} if id==op) {
                    return true;
                }
            }
            false
        })
        .await
        .unwrap_or(false);
        let _ = d.port.dispose(op).await;
        if let Some((_, link)) = self.remote {
            d.sessions.close(&link).await;
        }
        let reaped = tokio::time::timeout(Duration::from_secs(5), async {
            if let Some(started) = self.started {
                self.process = started.await.ok().and_then(|r| r.ok());
            }
            if let Some(process) = self.process {
                process.reaped().await.is_ok()
            } else {
                true
            }
        })
        .await
        .unwrap_or(false);
        if stopped && reaped {
            Ok(())
        } else {
            Err("close")
        }
    }
}
