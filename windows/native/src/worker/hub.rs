// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
mod choices;
mod files;
pub(crate) use files::Data as FileData;
mod network;
#[cfg(all(test, debug_assertions))]
mod panes;
mod remote;
mod tabs;
mod transport;
use moke_desktop::layout::{self, Change};
mod window;
use crate::preferences::{self, Answer, Job, Reply};
use moke_desktop::operations::{self, Source};
use moke_desktop::remote::upload::Uploads;
use std::{task::Poll, time::Duration};
use tokio::time::Instant;

pub(super) use moke_desktop::remote::sessions::desktop::Attachment;

pub(super) struct Hub {
    files: Option<Box<files::Files>>,
    workspace: window::Workspace,
    pub shared: Arc<Shared>,
    /// Unknown until the window reports it. No session starts before that, as
    /// its program can ask for the colors at once.
    look: Option<Look>,
    /// Shells which are ready to start, and wait for the look.
    prepared: Vec<Reply>,
    settings: Value,
    colors: Arc<Colors>,
    views: Vec<View>,
    current: u64,
    serial: u64,
    high: u64,
    jobs: preferences::Jobs,
    remote_management: bool,
    /// Whether sessions attached from now on let the wheel reach their history.
    tmux_scroll: bool,
    warned_access: bool,
    warned_read: bool,
    answers: mpsc::UnboundedReceiver<Reply>,
    items: std::collections::HashMap<String, Value>,
    starts: mpsc::UnboundedSender<remote::Start>,
    started: mpsc::UnboundedReceiver<remote::Start>,
    choices: std::collections::HashMap<u64, choices::Pending>,
    finishes: mpsc::UnboundedSender<choices::Finished>,
    finished: mpsc::UnboundedReceiver<choices::Finished>,
    sections: moke_desktop::session::list::Sections,
    marks: moke_domain::SessionRowMarks,
    directory: moke_desktop::remote::Directory,
    cursor: usize,
    writes: usize,
    queries: Vec<probe::Batch>,
}
// Only one value lives across the select. Keep the frequent snapshot
// inline instead of allocating and freeing a box for every output burst.
#[allow(clippy::large_enum_variant)]
enum Ready {
    Snapshot(usize, Result<Snapshot>),
    Transfer(usize, Result<moke_desktop::transfer::Delivery>),
    Sample(usize, (u64, crate::shell::Foreground)),
}

async fn next(views: &mut [View], cursor: usize) -> Ready {
    std::future::poll_fn(|cx| {
        for n in 0..views.len() {
            let i = (cursor + n) % views.len();
            let v = &mut views[i];
            if let Some(t) = v.transfer.as_mut() {
                if t.cancel.load(Ordering::Acquire) {
                    return Poll::Ready(Ready::Transfer(i, Err("cancelled")));
                }
                if let Poll::Ready(result) = t.task.as_mut().poll(cx) {
                    return Poll::Ready(Ready::Transfer(i, result));
                }
            }
            if let Some(task) = v.look.probe.as_mut()
                && let Poll::Ready(sample) = task.as_mut().poll(cx)
            {
                return Poll::Ready(Ready::Sample(i, sample));
            }
            if let Some(s) = v.updates.as_mut()
                && let Poll::Ready(result) = s.as_mut().poll(cx)
            {
                return Poll::Ready(Ready::Snapshot(i, result));
            }
        }
        Poll::Pending
    })
    .await
}

impl View {
    fn reopen(&mut self) {
        self.expires = None;
        self.last = Value::Null;
        self.shared.events.notify(self.id, "reopened", Value::Null);
    }
}

impl Hub {
    pub fn new(shared: Arc<Shared>) -> Self {
        let (jobs, answers) = preferences::start();
        let (starts, started) = mpsc::unbounded_channel();
        let (finishes, finished) = mpsc::unbounded_channel();
        Self {
            shared,
            look: None,
            prepared: vec![],
            settings: Value::Null,
            colors: Default::default(),
            jobs,
            files: None,
            workspace: Default::default(),
            remote_management: false,
            tmux_scroll: true,
            warned_access: false,
            warned_read: false,
            answers,
            views: vec![],
            current: 0,
            serial: 0,
            high: 0,
            items: Default::default(),
            starts,
            started,
            choices: Default::default(),
            finishes,
            finished,
            sections: Default::default(),
            marks: Default::default(),
            directory: Default::default(),
            cursor: 0,
            writes: 0,
            queries: vec![],
        }
    }
    pub async fn close(&mut self, kernel: &Kernel) {
        let deadline = self.shared.deadline();
        kernel.networks.seal();
        if tokio::time::timeout_at(deadline, self.drain(kernel, deadline))
            .await
            .is_err()
        {
            kernel.networks.terminate();
        }
    }
    async fn drain(&mut self, kernel: &Kernel, deadline: Instant) {
        if let Some(writer) = self.workspace.writer.take() {
            writer.finish().await;
        }
        self.cancel_choices(kernel, true).await;
        self.finish_files(kernel, deadline).await;
        self.finish_uploads(|_| true).await;
        for v in &self.views {
            if let Some(s) = &v.shell {
                s.session.stop();
            }
        }
        for v in &mut self.views {
            v.close(kernel).await;
        }
        self.views.clear();
        kernel.finish_guards().await;
        if !kernel.sessions.finish().await {
            self.shared.events.notify(0, "error", json!("closed"));
        }
        kernel.catalog.finish().await;
        if kernel.networks.close(deadline).await.is_err() {
            kernel.networks.terminate();
        }
    }
    /// For views that are about to close for good. They wait together.
    async fn finish_uploads(&mut self, of: impl Fn(&View) -> bool) {
        let views = self.views.iter_mut().filter(|v| of(v));
        let uploads: Vec<_> = views.filter_map(|v| v.uploads.take()).collect();
        Uploads::finish(&uploads).await;
    }
    fn index(&self, id: u64) -> Option<usize> {
        self.views.iter().position(|v| v.id == id)
    }
    fn ensure(&mut self, id: u64) -> usize {
        if let Some(i) = self.index(id) {
            return i;
        }
        let mut v = View::new(self.shared.clone(), self.colors.clone());
        v.id = id;
        self.views.push(v);
        self.views.len() - 1
    }
    async fn detach(&mut self, i: usize) {
        if self.views[i].id == self.current {
            self.current = 0;
        }
        self.views[i].detach().await;
    }

    async fn routed(&mut self, kernel: &Kernel, route: Route, message: Message) {
        let Some(i) = self.index(route.view) else {
            return;
        };
        let v = &self.views[i];
        if v.window == 0 || v.surface.binding != route.binding || v.removed || v.expires.is_some() {
            return;
        }
        match message {
            Message::Current(departed) => {
                if route.view != PREVIEW {
                    if let Some(tab) = self.workspace.tree.tab(route.view) {
                        if tab.visible(Some(route.view)) != route.view {
                            return;
                        }
                        self.workspace.selected = Some(route.view);
                    } else if v.phase != "new" {
                        return;
                    }
                }
                if let Some(old) = self.index(self.current).filter(|&old| old != i) {
                    self.views[old].leave().await;
                }
                self.current = route.view;
                let v = &mut self.views[i];
                v.departed = departed;
                // Retire clipboard escapes begun while this view was not current.
                v.window_lease = Arc::default();
                let _ = v.sync_visibility().await;
                return;
            }
            Message::Size(..) => (),
            Message::Focus(_) if self.current == route.view => (),
            Message::Key(..) | Message::Text(..) | Message::Compose(_) | Message::Pointer(..) => {
                if !v.visible()
                    || (!matches!(message, Message::Pointer(..))
                        && (self.current != route.view || !v.focus))
                {
                    return;
                }
                match route.destination {
                    Some(d) if d.allowed && Some(d) == v.input() => (),
                    None if v.login.is_none() && v.item.get("source").is_none() => (),
                    _ => return,
                }
            }
            _ => return,
        }
        let v = &mut self.views[i];
        if let Err(e) = v.action(kernel, message).await {
            v.error(e);
        }
    }

    /// Every session follows, shown or not, and so do new ones.
    async fn recolor(&mut self) {
        let look = self.look.unwrap_or(Look::Dark);
        let colors = Arc::new(Colors::new(&self.settings, look));
        if colors == self.colors {
            return;
        }
        self.colors = colors;
        for v in &mut self.views {
            if let Err(code) = v.recolor(self.colors.clone()).await {
                v.error(code);
            }
        }
    }
    pub async fn run(&mut self, kernel: &Kernel, mut rx: mpsc::UnboundedReceiver<Message>) {
        if kernel.port.tmux_start().await.is_err() {
            return;
        }
        let shared = self.shared.clone();
        let mut cuts = kernel.networks.cuts();
        let mut remote = kernel.sessions.changes();
        let mut changes = kernel.catalog.config_changes();
        let mut comparisons = kernel.catalog.comparison_changes();
        let mut directory = kernel.catalog.directory();
        self.directory = directory.borrow_and_update().clone();
        let reaper = moke_desktop::file_panel::host::reap(
            &kernel.0,
            self.file_bridge().and_then(|b| b.take_reaper()),
        );
        tokio::pin!(reaper);
        while !self.shared.events.closing.load(Ordering::Acquire) {
            let wake = self
                .views
                .iter()
                .flat_map(|v| {
                    [
                        v.expires,
                        (v.dirty && v.visible() && !v.surface.waiting()).then_some(v.frame_due),
                        v.look.due,
                        v.attachment.as_ref().map(Attachment::wake),
                    ]
                })
                .flatten()
                .min();
            let mut changed = true;
            let page = rx
                .is_empty()
                .then(|| self.views.iter().position(|v| v.find.paging && v.visible()))
                .flatten();
            tokio::select! {
                _=&mut reaper=>unreachable!(),
                update=files::next(&self.files),if self.files.is_some()=>{
                    changed=false;
                    self.files_update(kernel,update).await;
                }
                _=std::future::ready(()), if page.is_some()=>{
                    changed=false;
                    self.views[page.unwrap()].find_page().await;
                }
                _=shared.frame_shown.notified()=>{
                    changed=false;
                    for v in self.views.iter_mut().filter(|v| v.visible()) { v.publish_find(); }
                }
                (batch,results)=probe::next(&mut self.queries)=>self.probed(batch,results),
                Ok(())=changes.changed()=>{
                    let generation=*changes.borrow_and_update();
                    self.shared.events.notify(0,"configChanged",json!(generation));
                }
                Ok(())=cuts.changed()=>{
                    let snapshot=cuts.borrow_and_update().clone();
                    self.evict_networks(kernel,&snapshot).await;
                }
                Ok(())=remote.changed()=>{},
                Ok(())=comparisons.changed()=>{},
                Ok(())=directory.changed()=>{
                    self.directory=directory.borrow_and_update().clone();
                    kernel.sessions.directory_changed(&self.directory).await;
                },
                Some(result)=self.finished.recv()=>self.chosen(kernel,result).await,
                Some(start)=self.started.recv(),if self.look.is_some()=>self.start_ssh(kernel,start).await,
                Some(answer)=self.answers.recv()=>self.answer(kernel,answer).await,
                message=rx.recv()=>{
                    let Some(message)=message else{break};
                    if matches!(message,Message::Shutdown){break}
                    changed=matches!(message,Message::Command(..)|Message::Surface{..}|Message::Detach(_)|Message::Activation)
                        || matches!(&message, Message::To(_, msg) if matches!(**msg, Message::Current(_)|Message::Focus(_)));
                    self.message(kernel,message).await;
                }
                ready=next(&mut self.views,self.cursor)=>{
                    changed=false;
                    match ready{
                        Ready::Sample(i,(epoch,result))=>self.views[i].sampled(kernel,epoch,result).await,
                        Ready::Snapshot(i,result)=>{
                            self.cursor=i+1;
                            let v=&mut self.views[i];
                            v.updates=None;
                            match result{
                                Ok(s)=>{changed=self.snapshot_ready(kernel,i,s).await;},
                                Err(code)=>{changed=true;v.phase="failed";v.reason="start";v.error(code);v.close(kernel).await;}
                            }
                        }
                        Ready::Transfer(i,result)=>self.views[i].resume_input(kernel,End::Complete(result)).await,
                    }
                }
                _=tokio::time::sleep_until(wake.unwrap_or_else(Instant::now)),if wake.is_some()=>{changed=false;}
            }
            self.settle(kernel, changed).await;
        }
        // A settings change or deletion can precede shutdown in the same UI
        // turn. Forward those already accepted and give the ordered writer
        // a bounded chance to commit before retiring its reply channel.
        while let Ok(message) = rx.try_recv() {
            if matches!(message, Message::Command(_, _, op, _, _) if op.is_preference_write()) {
                self.message(kernel, message).await;
            }
        }
        self.jobs.prioritize_writes();
        let _ = tokio::time::timeout(Duration::from_millis(750), async {
            while self.writes != 0 {
                let Some(reply) = self.answers.recv().await else {
                    break;
                };
                if reply.op.is_preference_write() {
                    self.answer(kernel, reply).await;
                }
            }
        })
        .await;
        // The final preference reply may have disabled restoration after
        // the last normal publication. Drain that change before teardown.
        self.remember_window();
        self.close(kernel).await;
    }
    async fn snapshot_ready(&mut self, kernel: &Kernel, i: usize, snapshot: Snapshot) -> bool {
        if let Some(bridge) = self.files.as_ref().and_then(|f| f.bridge.as_ref())
            && snapshot
                .update
                .programs
                .iter()
                .any(|signal| matches!(signal, moke_vt::status::ProgramSignal::Prompt))
        {
            bridge.refresh(self.views[i].id);
        }
        if !self.views[i].update(kernel, snapshot).await {
            return false;
        }
        self.depart(i);
        true
    }

    async fn settle(&mut self, kernel: &Kernel, mut changed: bool) {
        let now = Instant::now();
        let expired = |v: &View| v.expires.is_some_and(|end| now >= end);
        self.finish_uploads(expired).await;
        let mut answered = vec![];
        let mut gone = Vec::new();
        for (i, v) in self.views.iter_mut().enumerate() {
            if v.cancelled() && v.created_opening {
                // Creation has already succeeded. Cancelling the separate
                // terminal login keeps that exact object for a later restart.
                v.phase = "failed";
                v.stage = "disconnected";
                v.reason = "cancelled";
                v.status.changed = true;
                v.finish_open(Err("cancelled"));
                v.close(kernel).await;
            } else if v.cancelled() {
                let (id, _) = v.opening.take().unwrap();
                v.close(kernel).await;
                if !v.restore_previous() {
                    gone.push((i, Some(id)));
                    continue;
                }
                self.shared.events.finish(id, Err("cancelled"));
            } else if v.phase == "starting"
                && v.opening.is_some()
                && (v.login.as_ref().is_some_and(|l| l.invalidated())
                    || v.link.as_ref().is_some_and(|l| l.enabled && l.changed()))
            {
                v.show_previous();
                v.phase = "failed";
                v.reason = "conflict";
                v.stage = "disconnected";
                v.status.changed = true;
                v.finish_open(Err("conflict"));
                v.close(kernel).await;
            } else if expired(v) {
                if self.files.is_none() {
                    v.discard(kernel).await;
                }
                gone.push((i, None));
                continue;
            }
            v.sync_pane().await;
            v.sync_find().await;
            if let Some(link) = v.link.as_ref().filter(|l| l.enabled) {
                link.visibility(
                    &kernel.port,
                    (v.in_sight || v.phase == "attaching") && v.expires.is_none() && !v.removed,
                    v.stage == "selecting",
                )
                .await;
                if v.phase == "ready"
                    && v.expires.is_none()
                    && !v.removed
                    && !link.changed()
                    && link.take_refresh()
                {
                    self.serial += 1;
                    kernel
                        .sessions
                        .refresh_open(self.serial, link.clone())
                        .await;
                }
                if v.phase == "attaching" && !v.removed && v.expires.is_none() {
                    let mut result = link.attachment();
                    if result == Ok(false)
                        && let Some(wait) = &mut v.attachment
                    {
                        match wait.due(now) {
                            Ok(true) => {
                                self.serial += 1;
                                kernel
                                    .sessions
                                    .refresh_open(self.serial, link.clone())
                                    .await;
                            }
                            Ok(false) => (),
                            Err(e) => result = Err(e),
                        }
                    }
                    match result {
                        Ok(true) => {
                            v.attachment = None;
                            v.phase = "ready";
                            v.stage = link.ready_stage();
                            kernel.sessions.track(link, self.tmux_scroll).await;
                            v.status.changed = true;
                            v.finish_open(Ok(()));
                            if let Some(picker) = v.answered.take()
                                && v.stage == "ready"
                            {
                                answered.push(picker)
                            }
                        }
                        Err(e) => {
                            v.show_previous();
                            v.phase = "failed";
                            v.reason = e;
                            v.stage = "disconnected";
                            v.status.changed = true;
                            v.finish_open(Err(e));
                            v.close(kernel).await;
                        }
                        Ok(false) => (),
                    }
                }
            }
            if v.look.due.is_some_and(|at| now >= at) {
                v.start_probe();
            }
            changed |= v.status.changed || v.removed;
            v.status.changed = false;
            if v.dirty && now >= v.frame_due && !v.surface.waiting() {
                v.dirty = false;
                v.frame_due = now + v.period;
                if v.visible()
                    && let Err(code) = v.refresh().await
                {
                    v.error(code);
                }
            }
        }
        changed |= !gone.is_empty();
        for (i, command) in gone {
            self.depart(i);
            if let Some(id) = command {
                self.shared.events.finish(id, Err("cancelled"));
            }
        }
        for (source, link) in answered {
            self.retire_picker(kernel, source, &link).await;
        }
        self.cancel_choices(kernel, false).await;
        for v in self.views.extract_if(.., |v| v.removed) {
            self.shared.events.forget(v.id);
            if self.current == v.id {
                self.current = 0;
            }
            if v.window != 0 {
                v.surface.retire();
            }
            if let Some(files) = &mut self.files {
                files.retire(kernel, v).await;
            }
        }
        if changed {
            let ids = self
                .views
                .iter()
                .flat_map(|v| {
                    v.link
                        .iter()
                        .chain(v.previous.iter().filter_map(|p| p.link.as_ref()))
                })
                .filter(|l| !l.host.target.host.telnet)
                .map(|l| l.scope.connection_id.clone())
                .collect();
            kernel.sessions.order(ids).await;
            self.publish();
        }
        if self.files.is_some() {
            self.sync_files();
        }
    }
    async fn message(&mut self, kernel: &Kernel, msg: Message) {
        match msg {
            Message::Surface {
                surface,
                view,
                window,
            } => {
                if view <= self.high && self.index(view).is_none() && !self.provisional(view) {
                    self.shared.retired().push(view);
                    return;
                }
                let i = self.ensure(view);
                if self.views[i].window != 0 {
                    self.detach(i).await;
                }
                let v = &mut self.views[i];
                if let Err(e) = v
                    .action(
                        kernel,
                        Message::Surface {
                            surface,
                            view,
                            window,
                        },
                    )
                    .await
                {
                    v.error(e);
                }
            }
            Message::Detach(view) => {
                if let Some(i) = self.index(view) {
                    self.detach(i).await;
                }
            }
            Message::To(route, message) => self.routed(kernel, route, *message).await,
            Message::Activation => {
                for v in self.views.iter_mut().filter(|v| v.window != 0) {
                    if let Err(e) = v.sync_visibility().await {
                        v.error(e);
                    }
                }
            }
            Message::Backup(cmd) => {
                let shared = self.shared.clone();
                let catalog = kernel.catalog.clone();
                let networks = kernel.networks.clone();
                tokio::spawn(async move {
                    let id = cmd.id;
                    let result = shared
                        .backups
                        .run(catalog, networks, *cmd, network::options, |data| {
                            shared.events.notify(0, "backupRefresh", data)
                        })
                        .await;
                    shared.events.complete(id, result);
                });
            }
            Message::NetworkSave(id, args, secret, cancel) => {
                self.network(
                    kernel,
                    Job {
                        id,
                        view: 0,
                        op: Op::NetworkSave,
                        args,
                        cancel,
                    },
                    Some(secret),
                );
            }
            Message::SaveKey(id, input, cancel) => {
                let shared = self.shared.clone();
                let catalog = kernel.catalog.clone();
                tokio::spawn(async move {
                    let result = catalog.save_key(*input, &cancel).await;
                    shared.events.complete(id, result.map(Some));
                });
            }
            Message::Link {
                view,
                id,
                point,
                drawn,
            } => {
                let link = match self.index(view).filter(|&i| self.views[i].visible()) {
                    Some(i) => self.views[i].drawn_link(point, drawn).await,
                    None => None,
                };
                let link = link.map(|l| json!({"url":l.url,"opens":l.opens}));
                self.shared
                    .events
                    .complete(id, Ok(Some(json!({"link":link}))));
            }
            Message::SaveHost(id, args, password, cancel) => {
                let shared = self.shared.clone();
                let catalog = kernel.catalog.clone();
                tokio::spawn(async move {
                    let result = catalog.save_with(&args, Some(password), &cancel).await;
                    shared.events.complete(id, result.map(Some));
                });
            }
            Message::Appearance(look) => {
                self.look = Some(look);
                self.recolor().await;
                for reply in std::mem::take(&mut self.prepared) {
                    self.answer(kernel, reply).await;
                }
            }
            Message::Cancel => {
                for login in self.views.iter().filter_map(|v| v.login.as_ref()) {
                    login.cancel_control();
                }
            }
            Message::Answer {
                view,
                id,
                attempt,
                ask,
                prompt,
                cancel,
            } => {
                let result = if cancel.load(Ordering::Acquire) {
                    Err("cancelled")
                } else {
                    self.index(view)
                        .map(|i| &self.views[i])
                        .filter(|v| v.expires.is_none() && !v.removed)
                        .and_then(|v| v.login.as_ref().filter(|login| {
                            login.attempt == attempt
                                && (v.phase == "starting" || v.phase == "ready" && login.controlling())
                        }))
                        .or_else(|| self.management_login(view, attempt))
                        .ok_or("stale")
                        .and_then(|login| login.answer(attempt, ask, prompt))
                };
                self.shared.events.finish(id, result);
            }
            Message::Command(view, id, op, cancel, args) => {
                let provisional =
                    view > self.high && matches!(op, Op::RemoteSelect | Op::RemoteCreate);
                // A cancelled paste still has a place in its view's input.
                let result =
                    if !matches!(op, Op::Paste | Op::DropFiles) && cancel.load(Ordering::Acquire) {
                        if op == Op::Open && view > self.high {
                            self.high = view;
                            self.abandon_open(view);
                        }
                        Err("cancelled")
                    } else {
                        self.command(
                            kernel,
                            Job {
                                view,
                                id,
                                op,
                                cancel,
                                args,
                            },
                        )
                        .await
                    };
                if result.is_err() && (provisional || op == Op::Open && view > self.high) {
                    self.high = self.high.max(view);
                    self.drop_provisional(view);
                }
                match result {
                    Ok(None) => (),
                    // An admitted write finishes asynchronously, even if
                    // it fails with the very same error code.
                    Err(code) if matches!(op, Op::RemoteCreate | Op::RemoteRename) => {
                        self.shared.events.reject_management(id, code);
                    }
                    other => self.shared.events.complete(id, other),
                }
            }
            // View actions must arrive through a binding, including local input.
            Message::Key(..)
            | Message::Text(..)
            | Message::Compose(_)
            | Message::Pointer(..)
            | Message::Size(..)
            | Message::Current(_)
            | Message::Focus(_)
            | Message::Refused(_)
            | Message::Shutdown => (),
        }
    }
    async fn command(&mut self, kernel: &Kernel, mut job: Job) -> Result<Option<Value>> {
        let Job { id, view, op, .. } = job;
        let mut data = json!({});
        match op {
            Op::ControlLogin => {
                self.login_control(job)?;
                return Ok(None);
            }
            Op::TransportEvent | Op::TelnetCoding => self.transport(kernel, &job).await?,
            Op::Find | Op::FindStep | Op::FindClose => {
                let i = self
                    .index(view)
                    .filter(|&i| {
                        self.views[i].visible() || (op == Op::FindClose && self.views[i].attached())
                    })
                    .ok_or("stale")?;
                self.views[i].find_command(id, op, &job.args).await?;
            }
            Op::Layout => return self.edit_layout(&job).await,
            Op::RestoreWindow => return self.restore_window(kernel, &job).await.map(Some),
            Op::NetworkOpen
            | Op::NetworkClose
            | Op::NetworkStatus
            | Op::NetworkDevices
            | Op::NetworkDelete
            | Op::NetworkLogout
            | Op::NetworkList
            | Op::NetworkWatch
            | Op::NetworkLoginUrl
            | Op::NetworkCancel => {
                self.network(kernel, job, None);
                return Ok(None);
            }
            Op::Files => return self.files_command(job),
            Op::Info => {
                if job.args["tmuxClose"] == 1 {
                    self.remote_management = true;
                    data = json!({"abi":ABI,"remote":1,"config":1,"tmux":1,
                        "tmuxCreate":1,"tmuxManage":1,"tmuxClose":1,"find":1,"savedLogin":1,"transports":1});
                } else {
                    data = json!({"abi":ABI,"remote":0});
                }
                data["files"] = moke_desktop::file_panel::enabled().into();
            }
            Op::RemoteCreate | Op::RemoteRename | Op::RemoteCloseCheck
                if !self.remote_management =>
            {
                return Err("unsupported");
            }
            Op::RemoteCreate
            | Op::RemoteRename
            | Op::RemoteRefresh
            | Op::RemoteShell
            | Op::RemoteSelect => {
                return self.choose(kernel, job).await;
            }
            Op::Hosts
            | Op::DuplicateHost
            | Op::DeleteHost
            | Op::SaveHost
            | Op::Keys
            | Op::ClearFingerprint
            | Op::CopyPublicKey
            | Op::DeleteKey
            | Op::ImportPreview
            | Op::Import
            | Op::UseKey => {
                return self.request(kernel, job).await;
            }
            Op::Open if job.args.get("host").is_some() => return self.request(kernel, job).await,
            Op::Restart
                if job.args.get("host").is_some() || self.index(view).is_some_and(|i| {
                    self.views[i].login.is_some() || self.views[i].deferred_host().is_some()
                        || self.views[i].item.get("default").is_some()
                }) =>
            {
                return self.request(kernel, job).await;
            }
            Op::Copy | Op::CopyLink | Op::SelectAll
                if self.index(view).is_some_and(|i| {
                    let v = &self.views[i];
                    !v.visible()
                        || !v.surface.has_picture(v.generation)
                        || v.stage == "selecting"
                        || v.shell.as_ref().is_some_and(|shell| shell.question != 0)
                }) =>
            {
                return Err("stale");
            }
            Op::Paste
                if self
                    .index(view)
                    .is_some_and(|i| self.views[i].login.is_some()) =>
            {
                let i = self.index(view).unwrap();
                let v = &mut self.views[i];
                let stamp = v.input().ok_or("stale")?;
                if self.current != view || !stamp.permits_paste(&job.args) {
                    return Err("stale");
                }
                v.action(kernel, Message::Command(view, id, op, job.cancel, job.args))
                    .await?;
                return Ok(None);
            }
            Op::Shells
            | Op::Set
            | Op::Settings
            | Op::Crashes
            | Op::CrashNotice
            | Op::DeleteCrash => {
                if op == Op::Settings
                    && let Some(lang) = job.args["language"].as_str()
                {
                    kernel.catalog.set_chinese(lang == "zh");
                    if let Some(f) = self.files.as_mut() {
                        f.zh = lang == "zh";
                    }
                }
                self.jobs.send(job).map_err(|_| "closed")?;
                if op.is_preference_write() {
                    self.writes += 1;
                }
                return Ok(None);
            }
            Op::Open | Op::Restart => {
                if op == Op::Open && view <= self.high {
                    return Err("already_open");
                }
                let after = job.args["after"].as_u64();
                let mut target = None;
                if op == Op::Open {
                    let duplicate = job.args["duplicate"].as_u64();
                    let source = duplicate
                        .or(after)
                        .and_then(|id| self.index(id))
                        .map(|i| &self.views[i])
                        .filter(|v| !v.removed && v.expires.is_none() && v.phase != "new");
                    let origin = source.map(|v| Source {
                        remote: v.login.is_some()
                            || v.item.get("source").is_some()
                            || v.deferred_host().is_some(),
                        shell: v.item["id"].as_str(),
                    });
                    if let Some(field) = operations::open_from(&mut job.args, origin)?
                        && let Some(source) = source
                    {
                        job.args[field] = json!(source.status.place());
                        if source.shell.is_some() {
                            target = Some(probe::Target::new(source));
                        }
                    }
                }
                let i = if op == Op::Restart {
                    let i = self.index(view).ok_or("missing")?;
                    let v = &self.views[i];
                    if v.expires.is_some() || !matches!(v.phase, "ended" | "failed") {
                        return Err("busy");
                    }
                    job.args["shell"] = v.item["id"].clone();
                    job.args["directory"] = json!(v.status.directory);
                    job.args["restored"] = v.restore.is_some().into();
                    i
                } else {
                    let Some(i) = self.admit(&job)? else {
                        return Ok(None);
                    };
                    i
                };
                let v = &mut self.views[i];
                if op == Op::Restart {
                    v.save_previous();
                }
                if let Some(key) = job.args["shell"].as_str() {
                    v.item = self
                        .items
                        .get(key)
                        .cloned()
                        .unwrap_or_else(|| preferences::missing_item(key));
                }
                if op == Op::Restart {
                    v.select(false);
                    v.finish_input(End::Stop("cancelled")).await;
                    v.cropped = 0;
                    v.mouse = 0;
                }
                v.look = Default::default();
                v.status.restart();
                v.detail_code = None;
                v.opening = Some((id, job.cancel.clone()));
                v.phase = "starting";
                v.reason = "";
                v.typed = false;
                if let Some(target) = target {
                    self.queries.push(probe::Batch::new(job, vec![target]));
                    return Ok(None);
                }
                if self.jobs.send(job).is_err() {
                    v.opening = None;
                    v.phase = "failed";
                    return Err("closed");
                }
                return Ok(None);
            }
            Op::Foreground => {
                let targets = self
                    .views
                    .iter()
                    .filter(|v| {
                        v.id != PREVIEW
                            && v.phase != "new"
                            && if view == 0 {
                                v.login.is_none()
                            } else {
                                view == v.id
                            }
                    })
                    .map(probe::Target::new)
                    .collect::<Vec<_>>();
                if view != 0 && targets.is_empty() {
                    return Err("missing");
                }
                self.queries.push(probe::Batch::new(job, targets));
                return Ok(None);
            }
            Op::RemoteCloseCheck => {
                let i = self.index(view).ok_or("stale")?;
                let v = &mut self.views[i];
                if v.expires.is_some()
                    || v.opening.is_some()
                    || v.login
                        .as_ref()
                        .is_none_or(|login| job.args["attempt"] != login.attempt)
                {
                    return Err("stale");
                }
                let proof = v
                    .link
                    .as_ref()
                    .ok_or("unsupported")?
                    .close_proof(v.phase == "ready", job.args["confirmClose"] != false)?;
                data = proof.report();
                v.close_proof = Some(proof);
            }
            Op::Close => {
                let i = self.index(view).ok_or("missing")?;
                if self.views[i].removed {
                    return Err("missing");
                }
                if self.provisional(view) {
                    self.drop_provisional(view);
                    return Ok(Some(json!({"undo":false})));
                }
                if self.workspace.delivered != Some(self.workspace.tree.revision()) {
                    self.publish_groups();
                }
                let old = &self.views[i];
                let checked = self.remote_management
                    && old.opening.is_none()
                    && old.link.as_ref().is_some_and(|l| l.enabled && !l.pending());
                if (checked || old.close_proof.is_some()) && job.args.get("closeToken").is_none() {
                    return Err("stale");
                }
                if let Some(value) = job.args.get("closeToken") {
                    let token = value.as_str().ok_or("stale")?;
                    let proof = old.close_proof.as_ref().ok_or("stale")?;
                    let link = old.link.as_ref().ok_or("stale")?;
                    if old
                        .login
                        .as_ref()
                        .is_none_or(|l| job.args["attempt"] != l.attempt)
                        || !proof.accepts(token, link)
                    {
                        return Err("stale");
                    }
                }
                let new = old.phase == "new";
                let pending_remote = old.opening.is_some()
                    && old.login.is_none()
                    && old.item.get("source").is_some();
                let undo = operations::can_defer(
                    old.expires,
                    self.workspace.tree.has_other(view),
                    job.args["requireUndo"] == true && !new,
                )? && !new
                    && !pending_remote;
                if let Some(files) = self.file_bridge()
                    && let Some(question) = files.before_close(id, view)?
                {
                    return Ok(Some(question));
                }
                // A lookup which has no row yet also has no slot to close.
                let mut next = if new {
                    json!({})
                } else {
                    self.change(Change::Close { view, keep: undo }, &job.args["folded"])
                        .inspect_err(|_| {
                            if let Some(bridge) = self.file_bridge() {
                                bridge.reopen(view)
                            }
                        })?
                };
                next["undo"] = undo.into();
                self.views[i].close_proof = None;
                self.detach(i).await;
                let v = &mut self.views[i];
                if v.opening.is_some() && (v.login.is_some() || new || pending_remote) {
                    if let Some((_, cancel)) = &v.opening {
                        cancel.store(true, Ordering::Release);
                    }
                    v.close(kernel).await;
                    if new || pending_remote {
                        v.removed = true;
                        self.shared.retired().push(v.id);
                        return Ok(Some(next));
                    }
                    v.phase = "failed";
                    v.reason = "connect";
                    v.stage = "disconnected";
                }
                if undo {
                    v.expires = Some(operations::deadline())
                } else {
                    if self.files.is_none() {
                        v.discard(kernel).await;
                    }
                    v.removed = true;
                }
                data = next;
            }
            Op::Undo => {
                let i = self.index(view).ok_or("expired")?;
                self.reopen(kernel, i)?;
            }
            Op::Rename => {
                let i = self.index(view).ok_or("missing")?;
                self.views[i].custom =
                    moke_kernel::session::display_label(job.args["title"].as_str().unwrap().trim());
            }
            Op::CopyLink => {
                let i = self.index(view).ok_or("stale")?;
                let window = self.views[i].window;
                let url = job.args["url"].as_str().ok_or("invalid")?.to_owned();
                let shared = self.shared.clone();
                tokio::spawn(async move {
                    let result = links::copy(window, url, job.cancel).await;
                    shared.events.finish(job.id, result);
                });
                return Ok(None);
            }
            #[cfg(debug_assertions)]
            Op::Panic => panic!("test panic"),
            _ => {
                let Some(i) = self.index(view) else {
                    if op == Op::Copy {
                        return Ok(Some(data));
                    }
                    return Err(if matches!(op, Op::Paste | Op::PasteDecision) {
                        "stale"
                    } else {
                        "missing"
                    });
                };
                self.views[i]
                    .action(kernel, Message::Command(view, id, op, job.cancel, job.args))
                    .await?;
                return Ok(None);
            }
        }
        Ok(Some(data))
    }
    fn probed(&mut self, batch: probe::Batch, results: Vec<crate::shell::Foreground>) {
        let mut job = batch.job;
        if job.cancel.load(Ordering::Acquire) {
            if job.op == Op::Foreground {
                self.shared.events.finish(job.id, Err("cancelled"))
            }
            return;
        }
        if job.op == Op::Open {
            let Some(i) = self.index(job.view) else {
                return;
            };
            if !matches!(&self.views[i].opening,Some((id,_)) if *id==job.id) {
                return;
            }
            let source = &batch.targets[0];
            if let Some(v) = self.index(source.view).map(|i| &self.views[i]) {
                let field = if job.args["duplicate"].is_u64() {
                    "directory"
                } else {
                    "current"
                };
                let directory = results
                    .first()
                    .filter(|_| source.current(v))
                    .and_then(|s| s.directory.as_deref())
                    .unwrap_or_else(|| v.status.place());
                job.args[field] = json!(directory);
            }
            if self.jobs.send(job).is_err() {
                self.views[i].phase = "failed";
                self.views[i].finish_open(Err("panic"));
            }
            return;
        }
        let (mut running, mut unknown) = (0, 0);
        let mut one = None;
        for (n, t) in batch.targets.iter().enumerate() {
            let result = results.get(n).filter(|_| {
                self.index(t.view)
                    .is_some_and(|i| t.current(&self.views[i]))
            });
            let (state, program) = match result {
                Some(r) if !r.unknown && r.program.is_empty() => ("idle", ""),
                Some(r) if !r.unknown => {
                    running += 1;
                    ("running", r.program.as_str())
                }
                _ => {
                    unknown += 1;
                    ("unknown", "")
                }
            };
            if job.view != 0 {
                one = Some(json!({"state":state,"program":program}));
            }
        }
        if job.view == 0 {
            unknown += self
                .views
                .iter()
                .filter(|v| {
                    v.phase != "new"
                        && v.id != PREVIEW
                        && v.login.is_none()
                        && !batch.targets.iter().any(|t| t.view == v.id)
                })
                .count();
        }
        self.shared.events.complete(
            job.id,
            Ok(Some(one.unwrap_or_else(
                || json!({"running":running,"unknown":unknown}),
            ))),
        );
    }
    async fn answer(&mut self, kernel: &Kernel, reply: Reply) {
        if self.look.is_none() && matches!(reply.answer, Ok(Answer::Start(_))) {
            self.prepared.push(reply);
            return;
        }
        let Reply {
            view,
            id,
            op,
            answer,
            warnings,
        } = reply;
        if op.is_preference_write() {
            self.writes -= 1;
        }
        for warning in warnings {
            match warning {
                "tooBroad" | "unverified" if std::mem::replace(&mut self.warned_access, true) => {
                    continue;
                }
                "read" if std::mem::replace(&mut self.warned_read, true) => continue,
                _ => (),
            }
            self.shared.events.notify(0, "storage", json!(warning));
        }
        if !matches!(op, Op::Open | Op::Restart) {
            let mut scroll = self.tmux_scroll;
            let data = answer.map(|a| {
                let Answer::Data(value) = a else {
                    unreachable!()
                };
                if let Some(items) = value["items"].as_array() {
                    for entry in items {
                        if let Some(key) = entry["id"].as_str() {
                            self.items.insert(key.into(), entry.clone());
                        }
                    }
                }
                if matches!(op, Op::Settings | Op::Set) {
                    self.shared
                        .direct
                        .store(value["rightClickPaste"] == true, Ordering::Release);
                    self.shared
                        .auto_copy
                        .store(value["copyOnSelect"] == true, Ordering::Release);
                    scroll = value["tmuxScroll"] != false;
                    self.workspace.enabled = value["restoreWindow"] == true;
                    self.settings = value.clone();
                }
                Some(value)
            });
            if std::mem::replace(&mut self.tmux_scroll, scroll) != scroll {
                for link in self.views.iter().filter_map(|v| v.link.as_ref()) {
                    kernel.sessions.track(link, scroll).await;
                }
            }
            self.recolor().await;
            self.shared.events.complete(id, data);
            return;
        }
        let Some(i) = self.index(view) else { return };
        let v = &mut self.views[i];
        if !matches!(&v.opening,Some((pending,c)) if *pending==id && !c.load(Ordering::Acquire)) {
            return;
        }
        let prepared = match answer {
            Ok(Answer::Start(p)) => p,
            Err(e) => {
                v.phase = "failed";
                v.reason = e;
                v.finish_open(Err(e));
                return;
            }
            _ => unreachable!(),
        };
        let preferences::Prepared {
            local,
            launch,
            item,
            home,
            missing,
        } = *prepared;
        self.items
            .insert(item["id"].as_str().unwrap().into(), item.clone());
        v.item = item;
        v.home = home;
        v.status.directory = launch
            .options
            .program
            .directory
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(mut missing) = missing {
            missing["opened"] = v.item["name"].clone();
            self.shared.events.notify(view, "fallback", missing);
        }
        self.serial += 1;
        let size = v.launch_grid();
        match Shell::launch(kernel, self.serial, size, &self.colors.table, launch).await {
            Ok(mut shell) => {
                shell.local = Some(local);
                let _ = shell.visibility(v.on_show).await;
                v.updates = Some(Box::pin(session::next(Some(&shell))));
                v.shell = Some(shell);
            }
            Err(e) => {
                v.phase = "failed";
                v.reason = e;
                v.finish_open(Err(e));
            }
        }
    }
    fn publish(&mut self) {
        self.publish_groups();
        self.remember_window();
    }
}

#[cfg(test)]
#[path = "../../../../core/crates/moke-app/tests/support/paste_order.rs"]
mod model;

#[cfg(test)]
mod tests {
    use super::*;

    impl Hub {
        // The local console in these input schedules is always view 1.
        async fn send_local(&mut self, kernel: &Kernel, msg: Message) {
            let message = match msg {
                Message::Command(..) | Message::Surface { .. } => msg,
                _ => Message::To(
                    Route {
                        view: 1,
                        binding: self.views[0].surface.binding,
                        destination: None,
                    },
                    Box::new(msg),
                ),
            };
            self.message(kernel, message).await;
        }
    }

    fn stroke(vk: u32, scan: u32, modifiers: u32) -> Message {
        let key = Key {
            message: 256,
            vk,
            scan_flags: scan << 16 | 1,
            modifiers,
        };
        Message::Key(input::Keys::default().claim(key, false).unwrap(), 0)
    }

    #[test]
    fn a_revoked_paste_key_keeps_the_following_enter_from_the_shell() {
        paste_before_blur(false);
    }

    #[test]
    fn a_cancelled_paste_keeps_enter_out_until_the_focus_message() {
        paste_before_blur(true);
    }

    fn paste_before_blur(started: bool) {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let mut v = super::super::tests::command_view(&kernel).await;
                let session = v.shell.as_ref().unwrap().session.clone();
                for _ in 0..20 {
                    let before = session.place().await.unwrap();
                    if started {
                        v.action(&kernel, stroke(86, 47, 9)).await.unwrap();
                        assert!(v.pasting());
                        v.departed.store(true, Ordering::Release);
                        v.resume_input(&kernel, End::Complete(Err("cancelled")))
                            .await;
                    } else {
                        v.revoked.store(true, Ordering::Release);
                        v.action(&kernel, stroke(86, 47, 9)).await.unwrap();
                    }
                    // The UI has revoked the paste. Its focus message is still
                    // behind this Enter in the worker's input queue.
                    v.action(&kernel, stroke(13, 28, 0)).await.unwrap();
                    assert_eq!(session.place().await.unwrap(), before);
                    v.action(&kernel, Message::Focus(None)).await.unwrap();
                    v.departed = Default::default();
                    v.action(&kernel, Message::Focus(Some(Default::default())))
                        .await
                        .unwrap();
                    v.action(&kernel, stroke(13, 28, 0)).await.unwrap();
                    assert_ne!(session.place().await.unwrap(), before);
                }
                // The worker normally applies snapshots between keystrokes.
                // Catch up with the console modes after the queued presses.
                v.write(Input::Bytes(b"echo ^READY\r".to_vec()))
                    .await
                    .unwrap();
                super::super::tests::wait_for_line(&mut v, "READY").await;

                // A temporary loss of keyboard focus does not revoke
                // the surface that accepted an earlier paste.
                v.start_transfer(
                    Action::Text("echo ^PASTED".to_owned().into()),
                    0,
                    Default::default(),
                )
                .await
                .unwrap();
                v.revoked.store(true, Ordering::Release);
                v.action(&kernel, Message::Focus(None)).await.unwrap();
                let delivered = transfer::next(&mut v.transfer).await;
                assert_eq!(delivered, Ok(moke_desktop::transfer::Delivery::Inline));
                v.resume_input(&kernel, End::Complete(delivered)).await;
                v.action(&kernel, Message::Focus(Some(Default::default())))
                    .await
                    .unwrap();
                v.write(Input::Bytes(vec![13])).await.unwrap();
                super::super::tests::wait_for_line(&mut v, "PASTED").await;
                v.close(&kernel).await;
            })
            .await
            .unwrap()
        });
    }

    #[test]
    fn detaching_discards_the_paste_and_enter_held_behind_shift_enter() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let view = super::super::tests::command_view(&kernel).await;
                let size = view.size;
                let mut hub = Hub::new(view.shared.clone());
                hub.add_fixture(view);
                hub.current = 1;
                for n in 1..=20 {
                    // Do not poll the foreground lookup until after detaching.
                    hub.send_local(&kernel, stroke(13, 28, input::SHIFT)).await;
                    hub.send_local(&kernel, stroke(86, 47, 9)).await;
                    hub.send_local(&kernel, stroke(13, 28, 0)).await;
                    assert!(hub.views[0].shift_enter.is_some());
                    assert_eq!(hub.views[0].early.len(), 2);
                    hub.views[0].departed.store(true, Ordering::Release);
                    if n % 2 == 0 {
                        hub.views[0].revoked.store(true, Ordering::Release);
                        hub.send_local(&kernel, Message::Focus(None)).await;
                    }
                    hub.message(&kernel, Message::Detach(1)).await;
                    let v = &mut hub.views[0];
                    assert!(v.early.is_empty());
                    v.sampled(&kernel, v.look.epoch, Default::default()).await;
                    assert!(v.shift_enter.is_none());
                    hub.message(
                        &kernel,
                        Message::Surface {
                            surface: Surface::new(2 * n + 1),
                            window: 1,
                            view: 1,
                        },
                    )
                    .await;
                    hub.send_local(&kernel, Message::Current(Default::default()))
                        .await;
                    hub.send_local(&kernel, Message::Size(size, 2 * n + 1))
                        .await;
                    hub.send_local(&kernel, Message::Focus(Some(Default::default())))
                        .await;
                }
                hub.close(&kernel).await;
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn blur_after_a_sent_paste_must_not_submit_the_line_without_the_second_paste() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let mut view = super::super::tests::command_view(&kernel).await;
                view.write(Input::Bytes(b"echo ^READY\r".to_vec()))
                    .await
                    .unwrap();
                super::super::tests::wait_for_line(&mut view, "READY").await;
                let session = view.shell.as_ref().unwrap().session.clone();
                let mut hub = Hub::new(view.shared.clone());
                hub.add_fixture(view);
                hub.current = 1;
                let (tx, mut rx) = mpsc::unbounded_channel();
                let v = &mut hub.views[0];
                v.start_transfer(
                    Action::Text("echo part".to_owned().into()),
                    0,
                    Default::default(),
                )
                .await
                .unwrap();
                v.action(&kernel, stroke(86, 47, 9)).await.unwrap();
                assert_eq!(v.early.len(), 1);
                // Hold Enter outside the view until the transfer wins.
                assert!(tx.send(stroke(13, 28, 0)).is_ok());
                let result = transfer::next(&mut v.transfer).await;
                assert_eq!(result, Ok(moke_desktop::transfer::Delivery::Inline));
                v.revoked.store(true, Ordering::Release);
                v.resume_input(&kernel, End::Complete(result)).await;
                assert!(!v.pasting() && v.early.is_empty());
                let before = session.place().await.unwrap();
                hub.send_local(&kernel, rx.try_recv().unwrap()).await;
                assert_eq!(session.place().await, Some(before), "unexpected Enter");
                hub.send_local(&kernel, Message::Focus(None)).await;
                hub.send_local(&kernel, Message::Focus(Some(Default::default())))
                    .await;
                hub.send_local(&kernel, stroke(13, 28, 0)).await;
                assert_ne!(session.place().await, Some(before));
                hub.close(&kernel).await;
            })
            .await
            .unwrap();
        });
    }

    fn with_sample_hub(check: impl AsyncFnOnce(&Kernel, &mut Hub)) {
        use super::super::tests::shown;
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let view =
                    shown(async |size| Shell::sample(&kernel, 1, size, b"ready".to_vec()).await)
                        .await;
                let mut hub = Hub::new(view.shared.clone());
                hub.add_fixture(view);
                hub.current = 1;
                check(&kernel, &mut hub).await;
                hub.close(&kernel).await;
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn a_foreground_result_cannot_release_enter_past_a_lost_paste() {
        use super::super::tests::RETURNS;
        with_sample_hub(async |kernel, hub| {
            let mut counts = vec![];
            for full in [false, true] {
                RETURNS.set(0);
                hub.send_local(kernel, stroke(13, 28, input::SHIFT)).await;
                if full {
                    for _ in 0..256 {
                        hub.send_local(kernel, Message::Text("x".to_owned().into(), 0))
                            .await;
                    }
                }
                hub.send_local(kernel, stroke(86, 47, 9)).await;
                let enter = stroke(13, 28, 0);
                if !full {
                    hub.send_local(kernel, stroke(13, 28, 0)).await;
                }
                let v = &mut hub.views[0];
                assert_eq!(v.early.len(), if full { 256 } else { 2 });
                // Let the foreground result win over either the focus
                // message or the key still waiting in the channel.
                if !full {
                    v.revoked.store(true, Ordering::Release);
                }
                v.sampled(kernel, v.look.epoch, Default::default()).await;
                if full {
                    hub.send_local(kernel, enter).await;
                }
                counts.push(RETURNS.get());
                hub.send_local(kernel, Message::Focus(None)).await;
                hub.send_local(kernel, Message::Focus(Some(Default::default())))
                    .await;
            }
            // Only the original Shift+Enter is delivered each time.
            assert_eq!(counts, [1, 1]);
        });
    }

    #[test]
    fn an_admitted_paste_cancelled_before_dispatch_keeps_enter_out() {
        use super::super::tests::RETURNS;
        with_sample_hub(async |kernel, hub| {
            let cancel = hub.shared.events.accept(1).unwrap();
            let paste = Message::Command(1, 1, Op::Paste, cancel, json!({}));
            let enter = stroke(13, 28, 0);
            assert_eq!(hub.shared.events.cancel(1), OK);
            RETURNS.set(0);
            hub.send_local(kernel, paste).await;
            hub.send_local(kernel, enter).await;
            assert_eq!(RETURNS.get(), 0);
            let Message::Key(key, _) = stroke(13, 28, 0) else {
                unreachable!()
            };
            let fresh = Message::Key(key, hub.shared.input_epoch.stamp());
            hub.send_local(kernel, fresh).await;
            assert_eq!(RETURNS.get(), 1);
        });
    }

    fn decision(hub: &Hub, token: u64, accept: bool) -> Message {
        let cancel = hub.shared.events.accept(token).unwrap();
        Message::Command(
            1,
            token,
            Op::PasteDecision,
            cancel,
            json!({"token":token,"accept":accept}),
        )
    }

    #[test]
    fn typing_before_and_after_a_paste_decision_keeps_its_place() {
        use super::super::tests::{RETURNS, TYPED, prompt};
        with_sample_hub(async |kernel, hub| {
            let clock = hub.shared.input_epoch.clone();
            let mut got = Vec::new();
            let mut expected = Vec::new();
            for r in model::rounds(7) {
                TYPED.take();
                RETURNS.set(0);
                let v = &mut hub.views[0];
                v.start_transfer(
                    Action::Text("b\nc".to_owned().into()),
                    0,
                    Default::default(),
                )
                .await
                .unwrap();
                let mut before = String::new();
                let mut token = 0;
                for (n, i) in r.replies.into_iter().enumerate() {
                    // The last one reaches the worker after the question, before anybody saw it.
                    if n == 2 {
                        token = prompt(v).await["token"].as_u64().unwrap();
                    }
                    before.push_str(&i.to_string());
                    v.action(kernel, Message::Text(i.to_string().into(), clock.stamp()))
                        .await
                        .unwrap();
                }
                assert!(v.waiting_for_paste() && TYPED.with_borrow(String::is_empty));
                // The decision and the next word are already in the channel.
                let (tx, mut rx) = mpsc::unbounded_channel();
                assert!(tx.send(decision(hub, token, r.accept)).is_ok());
                assert!(
                    tx.send(Message::Text(r.after.clone().into(), clock.stamp()))
                        .is_ok()
                );
                let Message::Key(key, _) = stroke(13, 28, 0) else {
                    unreachable!()
                };
                assert!(tx.send(Message::Key(key, clock.stamp())).is_ok());
                while let Ok(msg) = rx.try_recv() {
                    hub.send_local(kernel, msg).await;
                }
                let v = &mut hub.views[0];
                assert_eq!(v.pasting(), r.accept);
                if r.accept {
                    let outcome = transfer::next(&mut v.transfer).await;
                    assert!(outcome.is_ok());
                    v.resume_input(kernel, End::Complete(outcome)).await;
                }
                got.push((TYPED.take(), RETURNS.get()));
                let before = if r.accept { before } else { String::new() };
                expected.push((before + &r.after, 1));
            }
            assert_eq!(got, expected);
        });
    }

    #[test]
    fn a_paste_that_was_cut_off_says_so_in_a_window_without_the_keyboard() {
        with_sample_hub(async |kernel, hub| {
            let v = &mut hub.views[0];
            let size = v.size;
            for (code, minimized, told) in [
                ("interrupted", false, &["paste.interrupted"][..]),
                ("interrupted", true, &["paste.interrupted"]),
                // None of this one arrived.
                ("busy", false, &[]),
            ] {
                v.start_transfer(Action::Text("b".to_owned().into()), 0, Default::default())
                    .await
                    .unwrap();
                v.revoked.store(true, Ordering::Release);
                v.action(kernel, Message::Focus(None)).await.unwrap();
                if minimized {
                    let gone = Message::Size(Size::default(), v.generation);
                    v.action(kernel, gone).await.unwrap();
                }
                crate::tests::drain(&v.shared.events);
                v.resume_input(kernel, End::Complete(Err(code))).await;
                let events = crate::tests::drain(&v.shared.events);
                let errors = events.iter().filter(|e| e["event"] == "error");
                let codes: Vec<_> = errors.map(|e| e["code"].as_str().unwrap()).collect();
                assert_eq!(codes, told, "{code}, minimized {minimized}");
                let back = Message::Size(size, v.generation);
                v.action(kernel, back).await.unwrap();
                let focus = Message::Focus(Some(Default::default()));
                v.action(kernel, focus).await.unwrap();
            }
        });
    }

    /// The keyboard as the interface gives it away. The view notices that before the messages.
    struct Keyboard(Arc<AtomicBool>);

    impl Keyboard {
        fn of(hub: &Hub) -> Self {
            Self(hub.views[0].revoked.clone())
        }

        fn away_and_back(&mut self) -> [Message; 2] {
            std::mem::take(&mut self.0).store(true, Ordering::Release);
            [Message::Focus(None), Message::Focus(Some(self.0.clone()))]
        }

        /// The window asks something else, which refuses whatever was pasted before.
        fn question(&mut self, hub: &Hub, id: u64) -> [Message; 3] {
            let cancel = hub.shared.events.accept(id).unwrap();
            let no = json!({"token":0,"accept":false});
            let refusal = Message::Command(1, id, Op::PasteDecision, cancel, no);
            let [away, back] = self.away_and_back();
            [refusal, away, back]
        }
    }

    /// Runs the current paste until it ends or has to ask.
    async fn advance(v: &mut View) -> Option<Result<moke_desktop::transfer::Delivery>> {
        use std::task::Poll;
        std::future::poll_fn(|cx| {
            let t = v.transfer.as_mut().unwrap();
            if let Poll::Ready(outcome) = t.task.as_mut().poll(cx) {
                Poll::Ready(Some(outcome))
            } else if v.waiting_for_paste() {
                Poll::Ready(None)
            } else {
                Poll::Pending
            }
        })
        .await
    }

    #[test]
    fn a_question_of_the_window_refuses_a_paste_before_and_after_it_asks() {
        use super::super::tests::{RETURNS, TYPED};
        with_sample_hub(async |kernel, hub| {
            let mut keyboard = Keyboard::of(hub);
            for (id, (text, asks)) in [("b\nc", true), ("b\nc", false), ("b", false)]
                .into_iter()
                .enumerate()
            {
                TYPED.take();
                RETURNS.set(0);
                let paste = Action::Text(text.to_owned().into());
                let v = &mut hub.views[0];
                v.start_transfer(paste, 0, Default::default())
                    .await
                    .unwrap();
                if asks {
                    assert_eq!(advance(v).await, None);
                }
                // Typed before, so it belongs to the paste.
                hub.send_local(kernel, stroke(13, 28, 0)).await;
                for msg in keyboard.question(hub, 1 + id as u64) {
                    hub.send_local(kernel, msg).await;
                }
                hub.send_local(kernel, Message::Text("new".to_owned().into(), 0))
                    .await;
                hub.send_local(kernel, stroke(13, 28, 0)).await;
                let v = &mut hub.views[0];
                assert_eq!(v.pasting(), !asks);
                if !asks {
                    let outcome = advance(v).await.expect("no question after the answer");
                    v.resume_input(kernel, End::Complete(outcome)).await;
                }
                assert!(!hub.views[0].pasting());
                assert_eq!(
                    (TYPED.take().as_str(), RETURNS.get()),
                    ("new", 1),
                    "{text:?}"
                );
            }
        });
    }

    #[test]
    fn a_command_is_not_run_without_what_was_typed_before_the_second_question() {
        use super::super::tests::{RETURNS, TYPED};
        #[derive(Clone, Copy, PartialEq)]
        enum Ends {
            After,
            During,
            /// The second question is there, but the worker does not know that yet.
            Before,
            /// Something without a question had the keyboard in between.
            Lost,
        }
        with_sample_hub(async |kernel, hub| {
            let mut keyboard = Keyboard::of(hub);
            for (round, end) in [Ends::After, Ends::During, Ends::Before, Ends::Lost]
                .into_iter()
                .enumerate()
            {
                TYPED.take();
                RETURNS.set(0);
                let id = round as u64 * 2 + 1;
                let paste = Action::Text("b\nc".to_owned().into());
                let v = &mut hub.views[0];
                v.start_transfer(paste, 0, Default::default())
                    .await
                    .unwrap();
                for msg in keyboard.question(hub, id) {
                    hub.send_local(kernel, msg).await;
                }
                hub.send_local(kernel, Message::Text("echo ".to_owned().into(), 0))
                    .await;
                let mut again = Vec::new();
                if end == Ends::Lost {
                    again.extend(keyboard.away_and_back());
                } else {
                    again.extend(keyboard.question(hub, id + 1));
                }
                let ends = match end {
                    Ends::Before => 0,
                    Ends::During => 2,
                    _ => again.len(),
                };
                for (n, msg) in again.into_iter().enumerate() {
                    if n == ends {
                        let v = &mut hub.views[0];
                        let outcome = advance(v).await.unwrap();
                        v.resume_input(kernel, End::Complete(outcome)).await;
                    }
                    hub.send_local(kernel, msg).await;
                }
                hub.send_local(kernel, Message::Text("reboot".to_owned().into(), 0))
                    .await;
                let v = &mut hub.views[0];
                if matches!(end, Ends::During | Ends::Before) {
                    assert!(!v.pasting());
                    hub.send_local(kernel, stroke(13, 28, 0)).await;
                } else {
                    // The return is still in the channel when the paste gives way.
                    let enter = stroke(13, 28, 0);
                    let outcome = advance(v).await.unwrap();
                    v.resume_input(kernel, End::Complete(outcome)).await;
                    hub.send_local(kernel, enter).await;
                }
                let expected = if end == Ends::Lost {
                    (String::new(), 0)
                } else {
                    ("echo reboot".to_owned(), 1)
                };
                assert_eq!((TYPED.take(), RETURNS.get()), expected);
                for msg in keyboard.away_and_back() {
                    hub.send_local(kernel, msg).await;
                }
            }
        });
    }

    #[test]
    fn refused_lines_never_arrive_and_new_input_always_does() {
        use super::super::tests::TYPED;
        use model::Act;
        for seed in [7, 149, 303] {
            with_sample_hub(async |kernel, hub| {
                let clock = hub.shared.input_epoch.clone();
                let mut keyboard = Keyboard::of(hub);
                let mut dice = model::Dice(seed);
                let mut id = 0;
                for _ in 0..40 {
                    TYPED.take();
                    // What a paste sends is not typed, so only the keys are compared. Behind
                    // another one it does not outlast a question.
                    let mut asked = false;
                    let mut script = dice.acts();
                    for act in &mut script {
                        asked |= *act == Act::Question;
                        match *act {
                            Act::Line(c) => *act = Act::Key(c),
                            Act::Lines(c, _) if asked => *act = Act::Key(c),
                            _ => (),
                        }
                    }
                    let mut acts = script.iter();
                    let mut posted = std::collections::VecDeque::new();
                    while acts.len() != 0 || !posted.is_empty() || hub.views[0].pasting() {
                        let choice = dice.roll(3);
                        let v = &mut hub.views[0];
                        if acts.len() == 0 && posted.is_empty() {
                            assert!(!v.waiting_for_paste(), "{script:?} still asks");
                        }
                        if choice == 0
                            && let Some(act) = acts.next()
                        {
                            id += 1;
                            let text = match *act {
                                Act::Question => {
                                    posted.extend(keyboard.question(hub, id));
                                    continue;
                                }
                                Act::Key(c) | Act::Line(c) => c.to_string(),
                                Act::Lines(a, b) => format!("{a}\n{b}"),
                            };
                            posted.push_back(Message::Text(text.into(), clock.stamp()));
                        } else if choice == 1 && v.pasting() && !v.waiting_for_paste() {
                            if let Some(outcome) = advance(v).await {
                                assert!(outcome.is_err(), "{script:?}");
                                v.resume_input(kernel, End::Complete(outcome)).await;
                            }
                        } else if let Some(msg) = posted.pop_front() {
                            hub.send_local(kernel, msg).await;
                        }
                    }
                    crate::tests::drain(&hub.shared.events);
                    model::verify(&script, &TYPED.take());
                }
            });
        }
    }

    /// The program sets its modes back, and the view hears of it.
    async fn reset(kernel: &Kernel, v: &mut View) {
        let session = v.shell.as_ref().unwrap().session.clone();
        let before = session.turn(|d| d.encoding_revision()).await;
        let reset = session.turn(|d| d.control(moke_vt::engine::Mutation::Reset));
        reset.await.unwrap().unwrap();
        assert_ne!(session.turn(|d| d.encoding_revision()).await, before);
        let snapshot = session.turn(|d| d.snapshot(0)).await.unwrap();
        v.update(kernel, snapshot).await;
    }

    #[test]
    fn a_mode_change_keeps_a_paste_its_question_and_the_enter_behind_it() {
        use super::super::tests::{RETURNS, prompt};
        with_sample_hub(async |kernel, hub| {
            for (id, text) in ["part", "b\nc"].into_iter().enumerate() {
                RETURNS.set(0);
                let v = &mut hub.views[0];
                v.start_transfer(Action::Text(text.to_owned().into()), 0, Default::default())
                    .await
                    .unwrap();
                if id == 1 {
                    let token = prompt(v).await["token"].as_u64().unwrap();
                    reset(kernel, v).await;
                    assert!(v.waiting_for_paste());
                    v.decide_paste(token, true).await.unwrap();
                }
                reset(kernel, v).await;
                assert!(v.pasting());
                hub.send_local(kernel, stroke(13, 28, 0)).await;
                assert_eq!(RETURNS.get(), 0);
                let v = &mut hub.views[0];
                let outcome = advance(v).await.unwrap();
                assert_eq!(outcome, Ok(moke_desktop::transfer::Delivery::Inline));
                v.resume_input(kernel, End::Complete(outcome)).await;
                assert_eq!(RETURNS.get(), 1, "{text:?}");
            }
        });
    }

    #[test]
    fn a_mode_change_during_a_foreground_lookup_keeps_the_paste_behind_it() {
        use super::super::tests::{COPIED, RETURNS};
        with_sample_hub(async |kernel, hub| {
            RETURNS.set(0);
            COPIED.with(|text| text.replace("pasted".into()));
            hub.send_local(kernel, stroke(13, 28, input::SHIFT)).await;
            hub.send_local(kernel, stroke(86, 47, 9)).await;
            hub.send_local(kernel, stroke(13, 28, 0)).await;
            let v = &mut hub.views[0];
            reset(kernel, v).await;
            assert!(v.shift_enter.is_some());
            assert_eq!(v.early.len(), 2);
            v.sampled(kernel, v.look.epoch, Default::default()).await;
            assert!(v.pasting());
            assert_eq!(RETURNS.get(), 1);
            let outcome = advance(v).await.unwrap();
            assert_eq!(outcome, Ok(moke_desktop::transfer::Delivery::Inline));
            v.resume_input(kernel, End::Complete(outcome)).await;
            assert_eq!(RETURNS.get(), 2);
        });
    }

    #[test]
    fn a_paste_asks_if_the_program_no_longer_takes_it_as_a_whole() {
        use super::super::tests::{prompt, shown};
        use std::task::{Context, Waker};
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let output = b"\x1b[?2004hready".to_vec();
                let mut v = shown(async |size| Shell::sample(&kernel, 1, size, output).await).await;
                let session = v.shell.as_ref().unwrap().session.clone();
                while session.turn(|d| d.terminal().paste_request()).await == Ok(None) {
                    tokio::task::yield_now().await;
                }
                v.start_transfer(
                    Action::Text("b\nc".to_owned().into()),
                    0,
                    Default::default(),
                )
                .await
                .unwrap();
                // Hold the session until both its preparation and the change wait there in order.
                let mut cx = Context::from_waker(Waker::noop());
                let (go, held) = std::sync::mpsc::channel::<()>();
                let mut hold = Box::pin(session.turn(move |_| held.recv().unwrap()));
                assert!(hold.as_mut().poll(&mut cx).is_pending());
                let task = &mut v.transfer.as_mut().unwrap().task;
                assert!(task.as_mut().poll(&mut cx).is_pending());
                let change = session.turn(|d| d.control(moke_vt::engine::Mutation::Reset));
                let mut change = Box::pin(change);
                assert!(change.as_mut().poll(&mut cx).is_pending());
                assert!(!v.waiting_for_paste());
                go.send(()).unwrap();
                hold.await.unwrap();
                change.await.unwrap().unwrap();
                let asked = prompt(&mut v).await;
                assert_eq!(asked["lines"], 2);
                v.decide_paste(asked["token"].as_u64().unwrap(), true)
                    .await
                    .unwrap();
                let outcome = advance(&mut v).await;
                assert_eq!(outcome, Some(Ok(moke_desktop::transfer::Delivery::Inline)));
                v.finish_input(End::Complete(outcome.unwrap())).await;
                v.close(&kernel).await;
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn a_full_queue_keeps_the_prefix_but_not_the_return_at_completion() {
        use super::super::tests::{COPIED, RETURNS, TYPED};
        with_sample_hub(async |kernel, hub| {
            let clock = hub.shared.input_epoch.clone();
            let enter = || {
                let Message::Key(key, _) = stroke(13, 28, 0) else {
                    unreachable!()
                };
                Message::Key(key, clock.stamp())
            };
            for r in model::rounds(149) {
                TYPED.take();
                RETURNS.set(0);
                let v = &mut hub.views[0];
                v.start_transfer(Action::Text("a".to_owned().into()), 0, Default::default())
                    .await
                    .unwrap();
                for i in 0..256 + r.excess {
                    let msg = if (i == 17 && r.accept) || (i == 256 && r.paste_at_limit) {
                        stroke(86, 47, 9)
                    } else {
                        Message::Text("x".to_owned().into(), clock.stamp())
                    };
                    hub.send_local(kernel, msg).await;
                }
                let old = enter();
                let v = &mut hub.views[0];
                let outcome = transfer::next(&mut v.transfer).await;
                assert!(outcome.is_ok());
                v.resume_input(kernel, End::Complete(outcome)).await;
                hub.send_local(kernel, old).await;
                if r.accept {
                    let v = &mut hub.views[0];
                    assert!(v.pasting());
                    let saved = COPIED.replace("x".into());
                    let sent = transfer::next(&mut v.transfer).await;
                    COPIED.set(saved);
                    assert!(sent.is_ok());
                    v.resume_input(kernel, End::Complete(sent)).await;
                }
                let typed = 256 - usize::from(r.accept);
                assert_eq!(TYPED.take(), "x".repeat(typed), "{r:?}");
                assert_eq!(RETURNS.get(), 0, "{r:?}");
                hub.send_local(kernel, Message::Text(r.after.clone().into(), clock.stamp()))
                    .await;
                hub.send_local(kernel, enter()).await;
                assert_eq!(TYPED.take(), r.after);
                assert_eq!(RETURNS.get(), 1);
            }
        });
    }

    #[test]
    fn detaching_does_not_cancel_a_copy() {
        use super::super::tests::{begin_copy, finish_copy};
        with_sample_hub(async |kernel, hub| {
            begin_copy(&mut hub.views[0]).await;
            hub.message(kernel, Message::Detach(1)).await;
            finish_copy(&mut hub.views[0]).await;
        });
    }

    // The Unix host checks the bytes on a PTY. The same schedules run
    // through the hub here, observing the actual console Return events.
    #[test]
    fn a_return_only_follows_a_complete_line() {
        use super::super::tests::{COPIED, RETURNS, prompt};
        use model::Event::*;
        with_sample_hub(async |kernel, hub| {
            let size = hub.views[0].size;
            let clock = hub.shared.input_epoch.clone();
            let key = |vk, scan, mods| {
                let Message::Key(k, _) = stroke(vk, scan, mods) else {
                    unreachable!()
                };
                Message::Key(k, clock.stamp())
            };
            let text = |s: &str| Message::Text(s.to_owned().into(), clock.stamp());
            let mut generation = 1;
            let saved = COPIED.take();
            for seed in [7, 149, 303] {
                for line in model::lines(seed) {
                    RETURNS.set(0);
                    hub.send_local(kernel, text("a")).await;
                    COPIED.with(|slot| {
                        slot.replace(if line.event == Prompt { "b\nc" } else { "b" }.into())
                    });
                    hub.send_local(kernel, key(86, 47, 9)).await;
                    assert!(hub.views[0].pasting(), "{seed}: {line:?}");
                    let mut queue = std::collections::VecDeque::new();
                    if line.second {
                        queue.push_back(key(86, 47, 9));
                    }
                    for _ in 0..line.letters {
                        queue.push_back(text("x"));
                    }
                    queue.push_back(key(13, 28, 0));
                    for _ in 0..line.taken {
                        hub.send_local(kernel, queue.pop_front().unwrap()).await;
                    }
                    let v = &mut hub.views[0];
                    match line.event {
                        Interrupt => queue.push_back(key(67, 46, 8)),
                        Prompt => {
                            let token = prompt(v).await["token"].as_u64().unwrap();
                            queue.push_back(decision(hub, token, false));
                        }
                        Rebind => {
                            v.departed.store(true, Ordering::Release);
                            generation += 1;
                            queue.push_back(Message::Surface {
                                surface: Surface::new(generation),
                                window: 1,
                                view: 1,
                            });
                            queue.push_back(Message::Size(size, generation));
                            queue.push_back(Message::Current(Default::default()));
                            queue.push_back(Message::Focus(Some(Default::default())));
                        }
                        _ => {
                            let outcome = match line.event {
                                Failed => Err("clipboard"),
                                Empty => Err("no_text"),
                                _ => transfer::next(&mut v.transfer).await,
                            };
                            if line.event == Blur {
                                v.revoked.store(true, Ordering::Release);
                                if line.refresh {
                                    v.action(kernel, Message::Activation).await.unwrap();
                                }
                                queue.push_back(Message::Focus(None));
                                queue.push_back(Message::Focus(Some(Default::default())));
                            }
                            v.resume_input(kernel, End::Complete(outcome)).await;
                        }
                    }
                    COPIED.with(|slot| slot.replace("c".into()));
                    for message in queue {
                        hub.send_local(kernel, message).await;
                    }
                    let v = &mut hub.views[0];
                    if v.pasting() {
                        assert!(line.second && line.event == Complete);
                        let sent = transfer::next(&mut v.transfer).await;
                        v.resume_input(kernel, End::Complete(sent)).await;
                    }
                    assert_eq!(
                        RETURNS.get(),
                        usize::from(line.event == Complete),
                        "{seed}: {line:?}"
                    );
                    hub.send_local(kernel, key(13, 28, 0)).await;
                    assert_eq!(
                        RETURNS.get(),
                        1 + usize::from(line.event == Complete),
                        "fresh input after {line:?}"
                    );
                    let _ = crate::tests::drain(&hub.shared.events);
                }
            }
            COPIED.set(saved);
        });
    }

    #[test]
    fn the_menu_gets_the_link_of_the_picture_it_was_opened_on() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let mut v = super::super::tests::command_view(&kernel).await;
                let row = |v: &View, text: &str| {
                    v.frame.as_ref()?.rows.iter().position(|row| {
                        let line: String = row.cells.iter().map(|c| c.text.as_str()).collect();
                        line.trim_end() == text
                    })
                };
                v.write(moke_kernel::session::Input::Bytes(
                    b"echo see https://example.org/a http://localhost:8080/b\r".to_vec(),
                ))
                .await
                .unwrap();
                let line = "see https://example.org/a http://localhost:8080/b";
                while row(&v, line).is_none() {
                    let snapshot = session::next(v.shell.as_ref()).await.unwrap();
                    v.shell.as_mut().unwrap().through = snapshot.through;
                    v.refresh().await.unwrap();
                }
                let y = 11 + row(&v, line).unwrap() as i32 * i32::from(v.size.grid().cell_height);
                let x = |col: i32| v.size.padding() + col * i32::from(v.size.grid().cell_width);
                let (site, local, text) = (x(6), x(30), x(1));
                v.surface.show(&v.shared);
                let drawn = v.surface.presented();
                let shared = v.shared.clone();
                let mut hub = Hub::new(shared.clone());
                hub.add_fixture(v);
                hub.current = 1;
                let open = json!({"url":"https://example.org/a","opens":true});
                let copy = json!({"url":"http://localhost:8080/b","opens":false});
                for (id, view, x, drawn, link) in [
                    (1, 1, site, drawn.clone(), open),
                    (2, 1, local, drawn.clone(), copy),
                    (3, 1, text, drawn.clone(), Value::Null),
                    (4, 1, site, Default::default(), Value::Null),
                    (5, 2, site, drawn, Value::Null),
                ] {
                    let _cancel = shared.events.accept(id).unwrap();
                    let point = (x, y);
                    hub.message(
                        &kernel,
                        Message::Link {
                            view,
                            id,
                            point,
                            drawn,
                        },
                    )
                    .await;
                    let events = crate::tests::drain(&shared.events);
                    let reply = events.iter().find(|e| e["id"] == id).unwrap();
                    assert_eq!(
                        (&reply["status"], &reply["data"]["link"]),
                        (&json!("ok"), &link)
                    );
                }
                links::copy(1, "https://example.org/a".into(), Default::default())
                    .await
                    .unwrap();
                let copied = exchange(1, None, Default::default(), 0, TEXT)
                    .await
                    .unwrap();
                assert_eq!(copied.text(), "https://example.org/a");
                hub.close(&kernel).await;
            })
            .await
            .unwrap()
        });
    }

    #[test]
    fn remote_management_requires_the_disconnect_handshake() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            let shared = Shared::new(Wake(0));
            let mut hub = Hub::new(shared);
            let command = |op, args| Job {
                id: 1,
                view: if op == Op::Info { 0 } else { 3 },
                op,
                args,
                cancel: Default::default(),
            };
            let info = hub
                .command(&kernel, command(Op::Info, json!({})))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(info, json!({"abi":ABI,"remote":0,"files":moke_desktop::file_panel::enabled()}));
            for op in [Op::RemoteCreate, Op::RemoteRename, Op::RemoteCloseCheck] {
                assert_eq!(
                    hub.command(&kernel, command(op, json!({}))).await,
                    Err("unsupported")
                );
            }
            let info = hub
                .command(&kernel, command(Op::Info, json!({"tmuxClose":1})))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                info,
                json!({"abi":ABI,"remote":1,"config":1,"tmux":1,
                "tmuxCreate":1,"tmuxManage":1,"tmuxClose":1,"find":1,"savedLogin":1,"transports":1,"files":moke_desktop::file_panel::enabled()})
            );
            for op in [Op::RemoteCreate, Op::RemoteRename, Op::RemoteCloseCheck] {
                assert_eq!(
                    hub.command(&kernel, command(op, json!({"sourceView":3})))
                        .await,
                    Err("stale")
                );
            }
            let cancel = hub.shared.events.accept(2).unwrap();
            hub.message(
                &kernel,
                Message::Command(3, 2, Op::RemoteRename, cancel, json!({})),
            )
            .await;
            hub.shared.events.accept(3).unwrap();
            hub.shared.events.complete(3, Err("stale"));
            let results = crate::tests::drain(&hub.shared.events);
            assert_eq!(results[0]["notApplied"], true);
            assert!(results[1].get("notApplied").is_none());
            hub.close(&kernel).await;
        })
    }

    #[test]
    fn a_rejected_remote_open_cannot_recreate_a_blank_pane() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            let shared = Shared::new(Wake(0));
            let mut hub = Hub::new(shared.clone());
            for view in [2, 3] {
                if view == 2 {
                    hub.ensure(view);
                }
                let cancel = shared.events.accept(view).unwrap();
                hub.message(
                    &kernel,
                    Message::Command(
                        view,
                        view,
                        Op::RemoteSelect,
                        cancel,
                        json!({"sourceView":1,"attempt":4,"generation":2,"token":"stale"}),
                    ),
                )
                .await;
                hub.settle(&kernel, true).await;
                hub.message(
                    &kernel,
                    Message::Surface {
                        surface: Surface::new(1),
                        view,
                        window: 1,
                    },
                )
                .await;
                assert!(hub.index(view).is_none());
                assert_eq!(hub.current, 0);
            }
            hub.close(&kernel).await;
        })
    }

    #[test]
    #[cfg(debug_assertions)]
    #[ignore = "requires an isolated MOKE_TEST_HOME"]
    fn cancelled_restart_preserves_screen_and_cancelled_open_detaches() {
        assert!(std::env::var_os("MOKE_TEST_HOME").is_some());
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            let shared = Shared::new(Wake(0));
            let mut hub = Hub::new(shared.clone());
            let i = hub.fixture(1);
            hub.current = 1;
            let v = &mut hub.views[i];
            v.window = 1;
            v.phase = "ended";
            v.reason = "crash";
            v.detail_code = Some(88);
            v.item = json!({"id":"cmd","name":"Command Prompt"});
            v.size = Size {
                width: 600,
                height: 400,
                dpi: 96,
                ..Default::default()
            };
            let mut t = moke_vt::Terminal::new(v.size.grid(), 100).unwrap();
            t.feed(b"KEEP").unwrap();
            let old = Arc::new(t.read_rows(t.version(), 0, 1).unwrap());
            v.frame = Some(old.clone());
            v.paint();
            for (id, op) in [(1, Op::Restart), (2, Op::Open)] {
                hub.current = id;
                let cancel = shared.events.accept(id).unwrap();
                hub.command(
                    &kernel,
                    Job {
                        id,
                        view: id,
                        op,
                        args: json!({"shell":"cmd"}),
                        cancel,
                    },
                )
                .await
                .unwrap();
                assert_eq!(shared.events.cancel(id), OK);
                hub.settle(&kernel, false).await;
                if id == 1 {
                    let v = &hub.views[0];
                    assert_eq!(
                        (v.phase, v.reason, v.detail_code),
                        ("ended", "crash", Some(88))
                    );
                    assert!(Arc::ptr_eq(&old, &v.surface.scene().frame));
                    assert_eq!(hub.current, 1);
                }
            }
            assert_eq!(hub.current, 0);
            assert!(Arc::ptr_eq(&old, &hub.views[0].surface.scene().frame));
            assert!(hub.index(1).is_some() && hub.index(2).is_none());
            assert_eq!(shared.retired.lock().unwrap().as_slice(), &[2]);
            let events = crate::tests::drain(&shared.events);
            for id in 1..=2 {
                assert_eq!(
                    events
                        .iter()
                        .filter(|v| v["id"] == id && v["status"] == "cancelled")
                        .count(),
                    1
                );
            }
            assert_eq!(
                events
                    .iter()
                    .filter(|v| v["event"] == "exit" && v["view"] == 2)
                    .count(),
                1
            );
        })
    }
    #[test]
    #[cfg(debug_assertions)]
    #[ignore = "requires a fresh MOKE_TEST_HOME"]
    fn shutdown_finishes_a_queued_crash_deletion() {
        use moke_desktop::windows::crash::{Architecture, Build, Capture, Fault};
        use moke_desktop::windows::storage::Storage;
        let home = preferences::test_home().unwrap();
        let store = Storage::open_profile(&home).unwrap();
        store
            .record_crash(&Capture {
                build: Build {
                    version: [0, 1, 0, 0],
                    os: [10, 0, 1],
                    arch: Architecture::X64,
                    debug: true,
                },
                fault: Fault::Native { code: 1 },
            })
            .unwrap();
        let id = store.crashes().unwrap().remove(0).id;
        let kernel = Kernel::new();
        let shared = Shared::new(Wake(0));
        let mut hub = Hub::new(shared.clone());
        let (tx, rx) = mpsc::unbounded_channel();
        let flag = shared.events.accept(1).unwrap();
        tx.send(Message::Command(
            0,
            1,
            Op::DeleteCrash,
            flag,
            json!({"reportId":id}),
        ))
        .unwrap();
        shared.events.closing.store(true, Ordering::Release);
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(5), hub.run(&kernel, rx))
                .await
                .unwrap();
        });
        let events = crate::tests::drain(&shared.events);
        assert!(events.iter().any(|v| v["id"] == 1 && v["status"] == "ok"));
        assert!(store.crashes().unwrap().is_empty());
    }

    #[test]
    fn stalled_close_check_keeps_serving_commands_and_times_out_unknown() {
        let kernel = Kernel::new();
        let shared = Shared::new(Wake(0));
        let mut hub = Hub::new(shared.clone());
        let i = hub.fixture(1);
        hub.views[i].phase = "ready";
        let (tx, rx) = mpsc::unbounded_channel();
        let start = Instant::now();
        kernel.handle().block_on(async {
            let drive = async {
                for (id, op) in [(1, Op::Foreground), (2, Op::Info), (3, Op::Foreground)] {
                    let flag = shared.events.accept(id).unwrap();
                    tx.send(Message::Command(
                        if id == 2 { 0 } else { 1 },
                        id,
                        op,
                        flag,
                        json!({"fixture":"stalled"}),
                    ))
                    .unwrap();
                }
                let mut answers = vec![];
                while answers.len() < 3 {
                    for event in crate::tests::drain(&shared.events) {
                        if event["id"].is_u64() {
                            if event["id"] == 2 {
                                assert_eq!(shared.events.cancel(3), OK);
                                tx.send(Message::Cancel).unwrap();
                            }
                            answers.push(event)
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                assert_eq!(answers[0]["id"], 2);
                assert_eq!(answers[1]["status"], "cancelled");
                assert_eq!(answers[2]["data"]["state"], "unknown");
                println!("foreground timeout {:?}", start.elapsed());
                tx.send(Message::Shutdown).unwrap();
            };
            tokio::time::timeout(Duration::from_secs(2), async {
                tokio::join!(hub.run(&kernel, rx), drive);
            })
            .await
            .unwrap();
        });
        drop(kernel);
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    #[test]
    fn storage_warnings_are_once_per_process() {
        let kernel = Kernel::new();
        let shared = Shared::new(Wake(0));
        let mut hub = Hub::new(shared.clone());
        kernel.handle().block_on(async {
            for id in 1..=3 {
                hub.answer(
                    &kernel,
                    Reply {
                        id,
                        view: 0,
                        op: Op::Settings,
                        answer: Ok(Answer::Data(json!({}))),
                        warnings: vec!["read", "tooBroad", "unverified"],
                    },
                )
                .await;
            }
        });
        let events = crate::tests::drain(&shared.events);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["value"], "read");
        assert_eq!(events[1]["value"], "tooBroad");
    }
    #[test]
    fn colors_reach_shown_hidden_and_ended_sessions_but_not_what_programs_changed() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            let scenario = async {
                let table = |id| moke_domain::colors::palette(id, "").table();
                let (dark, light) = (table("default"), table("default_light"));
                let mut hub = Hub::new(Shared::new(Wake(0)));
                let size = Size {
                    width: 960,
                    height: 580,
                    dpi: 96,
                    ..Default::default()
                };
                // The first one is shown, the second is not, the third is
                // gone but for its picture.
                for id in 1..=3 {
                    let i = hub.ensure(id);
                    let v = &mut hub.views[i];
                    let sample = b"\x1b]4;1;#123456\x07\x1b]12;#abcdef\x07ready".to_vec();
                    let mut shell = Shell::sample(&kernel, id, size.grid(), sample)
                        .await
                        .unwrap();
                    let picture = loop {
                        let snap = session::next(Some(&shell)).await.unwrap();
                        shell.through = snap.through;
                        // The session is ready before its first output is.
                        let picture = shell.frame(None).await.unwrap().0;
                        if picture.rows[0].cells.iter().any(|c| c.text == "y") {
                            break picture;
                        }
                    };
                    assert_eq!(picture.colors[256..258], dark[256..258]);
                    v.frame = Some(Arc::new(picture));
                    v.phase = "ready";
                    v.size = size;
                    v.window = usize::from(id == 1);
                    if id == 3 {
                        shell.close(&kernel).await;
                    } else {
                        v.shell = Some(shell);
                    }
                }
                let shown = |v: &View, table: &moke_vt::Palette, high| {
                    let scene = v.surface.scene();
                    assert_eq!(scene.table[2..258], table[2..258]);
                    assert_eq!(scene.table[1], [0x12, 0x34, 0x56]);
                    assert_eq!(scene.table[258], [0xab, 0xcd, 0xef]);
                    assert_eq!(scene.frame.size, size.grid());
                    assert_eq!(scene.colors.high, high);
                };
                let in_use = async |hub: &Hub, i: usize| {
                    let session = hub.views[i].shell.as_ref().unwrap().session.clone();
                    let read = session.turn(|d| {
                        let t = d.terminal();
                        t.read_rows(t.version(), 0, 1).unwrap().colors
                    });
                    read.await.unwrap()
                };

                hub.message(&kernel, Message::Appearance(Look::Light)).await;
                shown(&hub.views[0], &light, false);
                for i in 0..2 {
                    let colors = in_use(&hub, i).await;
                    assert_eq!(colors[2..258], light[2..258], "{i}");
                    assert_eq!(colors[1], [0x12, 0x34, 0x56]);
                }
                hub.views[2].window = 1;
                hub.views[2].paint();
                shown(&hub.views[2], &light, false);
                hub.views[2].window = 0;

                // Another scheme and more contrast come with the settings.
                // Contrast is a matter of drawing, which programs do not see.
                hub.writes = 2;
                for (patch, id, high) in [
                    (json!({"schemeLight":"alucard"}), "alucard", false),
                    (
                        json!({"schemeLight":"alucard","highContrast":true}),
                        "alucard",
                        true,
                    ),
                ] {
                    let reply = Reply {
                        view: 0,
                        id: 1,
                        op: Op::Set,
                        answer: Ok(Answer::Data(patch)),
                        warnings: vec![],
                    };
                    hub.answer(&kernel, reply).await;
                    shown(&hub.views[0], &table(id), high);
                    assert_eq!(in_use(&hub, 1).await[2..258], table(id)[2..258]);
                }

                // New sessions start with these.
                let i = hub.ensure(4);
                assert_eq!(hub.views[i].colors.table, table("alucard"));

                // The colors of a contrast theme replace everything.
                hub.message(&kernel, Message::Appearance(Look::Contrast))
                    .await;
                let theme = Colors::new(&Value::Null, Look::Contrast);
                assert_eq!(in_use(&hub, 1).await[256..258], theme.table[256..258]);
                assert_eq!(hub.views[0].surface.scene().table, theme.table);
                assert!(!theme.high);

                // The one on the screen has just ended, and the hub is still to
                // hear of it. Its picture follows, and nobody sees an error.
                let session = hub.views[0].shell.as_ref().unwrap().session.clone();
                session.stop();
                while session.turn(|_| ()).await.is_ok() {
                    tokio::task::yield_now().await;
                }
                crate::tests::drain(&hub.shared.events);
                hub.message(&kernel, Message::Appearance(Look::Light)).await;
                shown(&hub.views[0], &table("alucard"), true);
                let events = crate::tests::drain(&hub.shared.events);
                assert!(!events.iter().any(|e| e["event"] == "error"), "{events:?}");
                for v in &mut hub.views {
                    v.close(&kernel).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(15), scenario)
                .await
                .unwrap()
        })
    }
    #[test]
    fn a_session_starts_once_the_look_of_the_window_is_known() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            let scenario = async {
                let mut hub = Hub::new(Shared::new(Wake(0)));
                let i = hub.fixture(1);
                hub.views[i].phase = "starting";
                hub.views[i].opening = Some((1, Default::default()));
                let system = std::env::var_os("SystemRoot").unwrap();
                let program = moke_pty::Program {
                    program: std::path::PathBuf::from(system).join("System32\\cmd.exe"),
                    args: ["/d", "/q"].map(Into::into).into(),
                    ..Default::default()
                };
                let prepared = preferences::Prepared {
                    launch: session::plain(program, "cmd".into()),
                    local: moke_desktop::local_shell::PasteShell::Cmd,
                    item: json!({"id":"cmd","name":"cmd"}),
                    missing: None,
                    home: String::new(),
                };
                let start = Reply {
                    view: 1,
                    id: 1,
                    op: Op::Restart,
                    answer: Ok(Answer::Start(Box::new(prepared))),
                    warnings: vec![],
                };
                hub.answer(&kernel, start).await;
                // Settings are read before the window can know its look.
                let settings = Reply {
                    view: 0,
                    id: 2,
                    op: Op::Settings,
                    answer: Ok(Answer::Data(json!({"schemeLight":"alucard"}))),
                    warnings: vec![],
                };
                hub.answer(&kernel, settings).await;
                assert!(hub.views[i].shell.is_none());
                assert_eq!(hub.views[i].phase, "starting");

                hub.message(&kernel, Message::Appearance(Look::Light)).await;
                let session = hub.views[i].shell.as_ref().unwrap().session.clone();
                let read = session.turn(|d| {
                    let t = d.terminal();
                    t.read_rows(t.version(), 0, 1).unwrap().colors
                });
                let light = moke_domain::colors::palette("alucard", "").table();
                assert_eq!(read.await.unwrap(), light);
                hub.views[i].close(&kernel).await;
            };
            tokio::time::timeout(Duration::from_secs(15), scenario)
                .await
                .unwrap()
        })
    }
    #[test]
    fn undo_keeps_running_shell_and_deadline_releases_it() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            let scenario = async {
                let mut hub = Hub::new(Shared::new(Wake(0)));
                let i = hub.fixture(1);
                hub.views[i].phase = "ready";
                let view = 2;
                let i = hub.fixture(view);
                let program = moke_pty::Program {
                    program: std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                        .join("System32")
                        .join("cmd.exe"),
                    args: ["/d", "/q"].map(Into::into).into(),
                    directory: Some(std::env::temp_dir()),
                    ..Default::default()
                };
                let mut shell = Shell::open(
                    &kernel,
                    view,
                    moke_vt::Size {
                        cols: 80,
                        rows: 25,
                        cell_width: 8,
                        cell_height: 18,
                    },
                    program,
                    "cmd".into(),
                )
                .await
                .unwrap();
                loop {
                    let snap = session::next(Some(&shell)).await.unwrap();
                    assert!(!snap.stage.terminal());
                    shell.through = snap.through;
                    if session::ready(&snap) {
                        break;
                    }
                }
                let control = shell
                    .session
                    .extension()
                    .await
                    .unwrap()
                    .downcast::<moke_pty::Control>()
                    .unwrap();
                let session = shell.session.clone();
                let job = |op| Job {
                    op,
                    id: 1,
                    view,
                    cancel: Default::default(),
                    args: json!({}),
                };
                hub.views[i].shell = Some(shell);
                hub.views[i].phase = "ready";
                let place = session.place().await;
                hub.command(&kernel, job(Op::Close)).await.unwrap();
                // Whoever closed it was away, also after undoing that.
                assert_ne!(session.place().await, place);
                assert!(
                    hub.views[i].expires.unwrap().duration_since(Instant::now())
                        > Duration::from_secs(4)
                );
                let s = hub.views[i].shell.as_mut().unwrap();
                s.write(Input::Bytes(b"echo UNDO-^OK\r".to_vec()), false)
                    .await
                    .unwrap();
                loop {
                    let snap = session::next(Some(s)).await.unwrap();
                    s.through = snap.through;
                    let text = session
                        .turn(|d| d.terminal().transcript_text().unwrap())
                        .await
                        .unwrap();
                    if text.lines().any(|l| l.trim() == "UNDO-OK") {
                        break;
                    }
                }
                hub.command(&kernel, job(Op::Undo)).await.unwrap();
                let again = hub.views[i]
                    .shell
                    .as_ref()
                    .unwrap()
                    .session
                    .extension()
                    .await
                    .unwrap()
                    .downcast::<moke_pty::Control>()
                    .unwrap();
                assert!(Arc::ptr_eq(&control, &again));
                hub.command(&kernel, job(Op::Close)).await.unwrap();
                let (tx, rx) = mpsc::unbounded_channel();
                let release = async {
                    control.exited().await;
                    let _ = tx.send(Message::Shutdown);
                };
                tokio::join!(hub.run(&kernel, rx), release);
            };
            tokio::time::timeout(Duration::from_secs(18), scenario)
                .await
                .unwrap()
        })
    }
}
