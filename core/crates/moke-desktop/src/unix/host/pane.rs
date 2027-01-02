// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    open::{Found, Refused},
    *,
};
use crate::{
    control::Inbox,
    remote::{Login, sessions::Link},
    session::{
        seed,
        status::{End, Status},
    },
    transfer::Delivery,
    unix::{Process, Started},
};
use moke_kernel::{
    control::{Admission, Notice, OperationId},
    rules::{Context, Source},
    session::Session,
};
use moke_vt::engine::Mutation;

#[cfg(test)]
#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Counts {
    pub captured: usize,
    pub presented: usize,
    pub resized: usize,
}

pub(super) struct Pane {
    #[cfg(test)]
    pub counts: Counts,
    pub view: u64,
    pub attempt: u64,
    pub name: String,
    pub shell: Option<String>,
    pub last_directory: Option<String>,
    pub row: rows::Row,
    pub status: Status,
    /// Whether the row has already accounted for its current visibility.
    pub noticed: bool,
    /// Why it was never usable. A session that worked before it ended has none.
    pub reason: Option<&'static str>,
    id: String,
    pub session: Session,
    inbox: Inbox,
    pub opening: Option<(u64, Flag)>,
    /// The reauthentication request, including the interval before it enters the login.
    pub control_request: Option<(u64, Weak<AtomicBool>)>,
    pub remote: Option<(Arc<Login>, Arc<Link>)>,
    started: Option<Started>,
    pub process: Option<Process>,
    monitor: tokio::task::JoinHandle<()>,
    pub context: Context,
    pub window_epoch: Option<u64>,
    pub stage: Stage,
    pub question: u64,
    pub dirty: bool,
    pub mouse: mouse::Mouse,
    pub find: crate::find::Finder,
    pub find_retry: Option<tokio::time::Instant>,
    pub find_covered: i32,
    pub find_epoch: u64,
    pub size: Size,
    pub last: Value,
    pub list: Value,
    pub remote_name: String,
    pub destination: &'static str,
    pub wait: Option<crate::remote::sessions::desktop::Attachment>,
    pub proof: Option<crate::remote::sessions::CloseProof>,
    pub picker: Option<(u64, Arc<Link>)>,
    pub composing: bool,
    pub paste_shell: Option<crate::local_shell::PasteShell>,
    pub transfer: Option<paste::Transfer>,
    pub discarded: Option<(Focus, u64)>,
    /// What was typed while a paste was on its way.
    pub early: Vec<Work>,
    pub overflowed: bool,
    /// Opened in the place of a session that had ended or failed.
    pub again: bool,
    /// That session, until this one can be used.
    pub previous: Option<Box<Pane>>,
    /// The attempt after this one, if that was given up.
    pub rolled_back: u64,
}

impl Pane {
    /// Opens what was found for a request, by its number and the flag that gives it up.
    pub async fn open<W: Wake + Send + Sync + 'static>(
        w: &mut Window<'_, W>,
        view: u64,
        size: Size,
        (command, cancel): (u64, Flag),
        found: Found,
        retry: Option<crate::remote::Retry>,
    ) -> std::result::Result<Self, Refused> {
        let d = w.desktop;
        let again = retry.is_some();
        w.attempt += 1;
        let attempt = w.attempt;
        let owner = OperationId {
            instance: d.port.instance(),
            serial: attempt,
        };
        let inbox = d.listen(owner).ok_or("rejected")?;
        let seed = seed(format!("local-{attempt}"), size, w.colors().0.table());
        let mut remote = None;
        let mut started = None;
        let mut paste_shell = None;
        let mut shell = None;
        let (id, name, session) = if let Found::Shell(launch) = found {
            let name = launch.name.clone();
            shell = Some(launch.shell.clone());
            let program = &launch.program.program;
            let id = crate::local_shell::ShellId::Unix(program.to_string_lossy().into_owned());
            paste_shell = Some(id.paste_shell(program));
            let (membership, connector, receipt) = launch.link_observed();
            started = Some(receipt);
            let id = seed.id.clone();
            let admitted = d
                .port
                .open_session(owner, seed, membership, connector)
                .await
                == Ok(Admission::Accepted);
            let session = if admitted {
                d.port.session(owner).await.ok().flatten()
            } else {
                None
            };
            let Some(session) = session else {
                if admitted {
                    let _ = d.port.dispose(owner).await;
                }
                return Err("launch.start".into());
            };
            (id, name, session)
        } else {
            // The guard of a mosh session has the number after it.
            w.attempt += 1;
            let link = match found {
                Found::Staged(link) => link,
                Found::Host(host) => {
                    let previous = w.panes.get(&view).filter(|_| again);
                    let retry = retry.unwrap_or_default();
                    let previous = previous.and_then(|p| p.link()).map(|link| &**link);
                    if retry != crate::remote::Retry::Edited
                        && previous.is_none()
                        && let Some(saved) = w.restore_target(view)
                    {
                        d.sessions.restore(*host, saved).await?
                    } else {
                        d.sessions.open_retry(*host, previous, retry).await?
                    }
                }
                Found::Shell(_) => unreachable!(),
            };
            d.sessions.adopt(&link);
            let shared = w.shared.clone();
            let login = Login::new(
                d.port.clone(),
                link.host.clone(),
                attempt,
                d.catalog.clone(),
                cancel.clone(),
                move |event, body| shared.events.notify(view, event, body),
            );
            let name = login.host.card["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&login.host.target.host.endpoint.address)
                .to_owned();
            // Before anything that the login asks.
            w.shared.events.notify(
                view,
                "session",
                json!({"source":login.host.card["source"],
                "name":name,"title":name,"phase":"starting","stage":"connecting",
                "attempt":attempt,"question":0,"paneSample":0}),
            );
            let session = match d.open_remote(login.clone(), &link, seed).await {
                Ok(session) => session,
                Err(code) => {
                    d.sessions.rejected(&link).await;
                    d.sessions.close(&link).await;
                    let known = crate::message::text(code, false).is_some();
                    return Err(Refused {
                        code: if known { code } else { "connect" },
                        login: Some((login, link)),
                    });
                }
            };
            let id = link.scope.connection_id.clone();
            remote = Some((login, link));
            (id, name, session)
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
            shell,
            last_directory: None,
            row: Default::default(),
            status: Default::default(),
            noticed: false,
            reason: None,
            session,
            inbox,
            remote,
            started,
            process: None,
            monitor,
            opening: Some((command, cancel)),
            control_request: None,
            stage: Stage::Connecting,
            context: Context::default(),
            window_epoch: None,
            size,
            #[cfg(test)]
            counts: Counts::default(),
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
            composing: false,
            paste_shell,
            transfer: None,
            discarded: None,
            early: vec![],
            overflowed: false,
            again,
            previous: None,
            rolled_back: 0,
        })
    }

    pub fn cancelled(&self) -> bool {
        self.opening
            .as_ref()
            .is_some_and(|(_, flag)| flag.load(Ordering::Acquire))
    }

    pub(super) fn phase_stage(&self) -> (&'static str, &'static str) {
        match self.stage {
            Stage::Ready => ("ready", self.link().map_or("ready", |l| l.ready_stage())),
            Stage::Asking => ("starting", "asking"),
            s if s.terminal() => {
                let ended = if self.remote.is_some() {
                    self.reason.is_none()
                } else {
                    s == Stage::Ended
                };
                (if ended { "ended" } else { "failed" }, "disconnected")
            }
            _ => ("starting", "connecting"),
        }
    }

    pub fn publish<W: Wake>(&mut self, events: &Events<W>) {
        let (phase, stage) = self.phase_stage();
        let end = match &self.remote {
            _ if !self.stage.terminal() => None,
            Some(_) => Some(End::Disconnected),
            None => Some(End::Ended),
        };
        let mut body = self
            .status
            .row(&self.row.text, &self.row.custom, end, self.seen());
        body["source"] = match &self.remote {
            Some((login, _)) => login.host.card["source"].clone(),
            None => "local".into(),
        };
        body["name"] = self.name.clone().into();
        body["phase"] = phase.into();
        body["stage"] = stage.into();
        body["reason"] = self.reason.unwrap_or("").into();
        body["attempt"] = self.attempt.into();
        body["question"] = self.question.into();
        body["paneSample"] = 0.into();
        if let Some((login, link)) = &self.remote {
            if login.host.target.host.telnet {
                login.describe_telnet(&mut body);
            } else if login.host.uses_mosh() {
                body["protocol"] = "mosh".into();
            }
            if self.stage.terminal()
                && let Some(detail) = login.detail()
            {
                body["failureDetail"] = detail.into();
            }
            body["tmux"] = link.enabled.into();
            body["paneSample"] = self.context.sample.into();
            if link.enabled {
                body["remoteList"] = self.list.clone();
                body["remoteName"] = self.remote_name.clone().into();
                body["destination"] = self.destination.into();
            }
            body["host"] = login.host.card.clone();
        } else if let Some(shell) = &self.shell {
            body["shell"] = shell.clone().into();
        }
        if self.rolled_back != 0 {
            body["rollbackFrom"] = self.rolled_back.into();
        }
        let mut publish = |mut body: Value| {
            if body != self.last {
                self.last.clone_from(&body);
                body["seconds"] = self.status.seconds().into();
                events.notify(self.view, "session", body);
            }
        };
        if let Some((login, link)) = &self.remote {
            login.publish_connection(body, Some(link), self.stage.terminal(), publish);
        } else {
            publish(body);
        }
    }
    pub fn update<W: Wake>(&mut self, events: &Events<W>, snap: Option<&Snapshot>) {
        if self.cancelled() {
            return;
        }
        self.collect_process();
        let stage = snap.map_or(Stage::Failed, |s| s.stage);
        self.status.changed |= self.stage != stage;
        self.stage = stage;
        let question = snap.map_or(0, |s| s.question);
        let question_changed = self.question != question;
        self.question = question;
        self.dirty |= snap.is_some();
        if self.stage == Stage::Ready && self.link().is_some_and(|l| l.enabled) {
            return;
        }
        if self.stage.terminal() {
            self.wait = None;
            let key = snap.map_or("", |s| s.failure_key.as_str());
            let error = snap.and_then(|s| s.failure.as_ref());
            if let Some((login, _)) = &self.remote {
                login.closed(error);
                // A mosh socket can be ready for input before its first reply.
                if self.opening.is_some() || key == "Unanswered" {
                    self.reason = Some(login.open_failure(key, error));
                }
            } else if self.opening.is_some() && self.stage == Stage::Failed {
                self.reason = Some("launch.start");
            }
        }
        // An established local shell has no connection fields to publish.
        // Its output can still change the row in Status::observe and labels.
        if self.remote.is_some()
            || self.opening.is_some()
            || self.stage != Stage::Ready
            || question_changed
            || self.status.changed
            || self.last.is_null()
        {
            self.publish(events);
        }
        if (self.stage == Stage::Ready || self.stage.terminal())
            && let Some((id, _)) = self.opening.take()
        {
            let result = if self.stage == Stage::Ready {
                Ok(Some(json!({"view":self.view})))
            } else {
                Err(self.reason.unwrap_or("launch.start"))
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
        #[cfg(test)]
        if resize {
            self.counts.resized += 1;
        }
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
    pub async fn capture(&mut self, binding: u64, serial: u64) -> Result<(Image, Option<Drawn>)> {
        #[cfg(test)]
        {
            self.counts.captured += 1;
        }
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
        let frozen = frozen.map_err(|e| self.find.unconfirmed(e)).ok();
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
    ) -> Result<Delivery> {
        self.session
            .turn(move |d| {
                let input = match (key, text) {
                    (Some(key), None) => Input::Encode(key, 1),
                    (None, Some(mut text)) => {
                        if question != 0 {
                            let _ = d.terminal().read_from(None);
                            return d
                                .paste_answer(question, std::mem::take(&mut *text))
                                .map(|submitted| {
                                    if submitted {
                                        Delivery::Submitted
                                    } else {
                                        Delivery::Inline
                                    }
                                })
                                .map_err(|_| "stale");
                        }
                        Input::committed(text)
                    }
                    _ => return Err("invalid"),
                };
                let _ = d.terminal().read_from(None);
                match d.typed(question, input, Source::User) {
                    InputResult::Accepted => Ok(Delivery::Inline),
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
    pub fn foreground(&mut self) -> impl Future<Output = Foreground> + Send + use<> {
        self.collect_process();
        let ended = self.stage.terminal();
        let process = self.process.clone().filter(|_| !ended);
        async move {
            match process {
                Some(process) => process.foreground().await,
                None if ended => Foreground::Idle,
                None => Foreground::Unknown,
            }
        }
    }

    /// What is left of an attempt that did not get anywhere takes the place of the one before.
    /// The login of that one is given back.
    pub fn fail(
        &mut self,
        attempt: u64,
        remote: Option<(Arc<Login>, Arc<Link>)>,
        reason: Option<&'static str>,
    ) -> Option<(Arc<Login>, Arc<Link>)> {
        self.attempt = attempt;
        self.status.changed = true;
        self.stage = Stage::Failed;
        self.reason = reason;
        self.proof = None;
        self.picker = None;
        self.rolled_back = 0;
        std::mem::replace(&mut self.remote, remote)
    }

    /// Another attempt never began. Why is all that there is to tell now.
    pub fn untried(&mut self, code: &'static str) {
        if let Some((login, _)) = &self.remote {
            login.forget();
            self.reason = Some(code);
            self.last = Value::Null;
        }
    }

    /// Stops where it is and stays as it looks.
    pub fn abandon(&mut self, code: &'static str) {
        self.monitor.abort();
        self.session.stop();
        self.status.changed = true;
        self.stage = Stage::Failed;
        self.question = 0;
        self.reason = Some(code);
    }

    /// Stops it now. The rest waits for what is left of it, for a few seconds at most.
    pub fn end(mut self, d: &Desktop) -> impl Future<Output = Result<()>> + Send + use<> {
        const PATIENCE: Duration = Duration::from_secs(5);
        self.monitor.abort();
        d.unregister(self.attempt);
        self.session.stop();
        let (port, sessions) = (d.port.clone(), d.sessions.clone());
        async move {
            let op = self.inbox.owner();
            let stopped = tokio::time::timeout(PATIENCE, async {
                while let Some(item) = self.inbox.next().await {
                    if matches!(item,Notice::Terminal{op:id,..} if id==op) {
                        return true;
                    }
                }
                false
            })
            .await
            .unwrap_or(false);
            let _ = port.dispose(op).await;
            if let Some((_, link)) = &self.remote {
                sessions.close(link).await;
            }
            let reaped = tokio::time::timeout(PATIENCE, async {
                if let Some(started) = self.started.take() {
                    self.process = started.await.ok().and_then(|r| r.ok());
                }
                match &self.process {
                    Some(process) => process.reaped().await.is_ok(),
                    None => true,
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
}
