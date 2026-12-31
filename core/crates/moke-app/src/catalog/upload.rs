// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Files and pictures pasted or dropped onto a remote terminal. They travel
//! on the connection the session already has, as one batch at a time. The
//! paths go where the user pasted, or wait for the user once that is no
//! longer certain.
use moke_kernel::{
    Kernel,
    executor::{Owner, Pools},
    files::{
        FileError, attach,
        attach::{Attachment, Left, LocalPaths, Source},
        local::Lane,
        remote::Beside,
    },
    rules::InputResult,
    session::{AttachClaim, InputPlace, Session, display_label},
};
use moke_ssh::SshError;
use serde_json::{Value, json};
use std::{
    any::Any,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;

/// A batch that ends sooner needs no progress on the screen.
const QUIET: Duration = Duration::from_millis(400);
const STEP: Duration = Duration::from_millis(200);

/// Always show the port and keep it distinct from an IPv6 address.
pub fn destination(endpoint: &moke_domain::RouteEndpoint) -> String {
    let moke_domain::RouteEndpoint {
        username,
        address,
        port,
    } = endpoint;
    if address.contains(':') && !address.starts_with('[') {
        format!("{username}@[{address}]:{port}")
    } else {
        format!("{username}@{address}:{port}")
    }
}

/// One regular file of this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub size: u64,
}

/// What to send, and what has to stay until it was sent.
#[derive(Clone, Default)]
pub struct Batch {
    pub items: Vec<Item>,
    /// Such as a temporary picture, deleted with the last owner.
    pub keep: Option<Arc<dyn Any + Send + Sync>>,
}

/// The terminal a batch goes to, as it was when the user decided.
pub struct Goal {
    pub session: Session,
    pub user: String,
    /// `None` leaves the paths to the user.
    pub place: Option<InputPlace>,
}

enum Stage {
    /// Its files are looked up, or its picture is written, on a worker.
    Reading,
    Asking,
    Sending(Owner),
    /// Told to stop. Its files are being removed.
    Stopping,
    /// Sent, but not inserted.
    Sent(Vec<String>),
    Failed(&'static str),
}

struct Current {
    token: u64,
    batch: Batch,
    stage: Stage,
}

pub enum Report {
    /// The whole state of the batch, after every change. `closed` ends it.
    State(Value),
    /// Nothing was started, for this reason.
    Refused(&'static str),
}
pub type Tell = Arc<dyn Fn(Report) + Send + Sync>;

// Attachments borrow the terminal connection. Once the kernel revokes it,
// SFTP may no longer be able to remove a partially written batch.
#[derive(Default)]
pub(super) struct ByNetwork(Mutex<std::collections::HashMap<String, Weak<OnNetwork>>>);

#[derive(Default)]
struct OnNetwork {
    paused: AtomicBool,
    views: Mutex<Vec<Weak<Shared>>>,
}

impl ByNetwork {
    fn group(&self, id: &str) -> Arc<OnNetwork> {
        let mut groups = self.0.lock().unwrap();
        groups.retain(|_, group| group.strong_count() > 0);
        if let Some(group) = groups.get(id).and_then(Weak::upgrade) {
            return group;
        }
        let group = Arc::new(OnNetwork::default());
        groups.insert(id.to_owned(), Arc::downgrade(&group));
        group
    }

    // The catalog serializes retirements. Keep new batches out until the
    // store has answered, also on views created while cleanup was running.
    pub(super) async fn pause(&self, id: &str) -> Result<Pause, &'static str> {
        let group = self.group(id);
        group.paused.store(true, Ordering::SeqCst);
        let mut pause = Pause {
            group,
            interrupted: false,
        };
        let views: Vec<_> = pause
            .group
            .views
            .lock()
            .unwrap()
            .iter()
            .filter_map(Weak::upgrade)
            .map(Uploads)
            .collect();
        for view in &views {
            pause.interrupted |= view.stop_current(None);
        }
        if !Uploads::cleaned(&views, false).await {
            return Err("uploadPending");
        }
        Ok(pause)
    }
}

pub(super) struct Pause {
    group: Arc<OnNetwork>,
    pub interrupted: bool,
}

impl Drop for Pause {
    fn drop(&mut self) {
        self.group.paused.store(false, Ordering::SeqCst);
    }
}

struct Shared {
    network: Option<Arc<OnNetwork>>,
    tell: Tell,
    pools: Pools,
    lane: Lane,
    runtime: tokio::runtime::Handle,
    state: Mutex<(u64, Option<Current>)>,
    /// What a lost connection left on the server.
    left: Left,
    // A receiver lives with each worker until it gives up its files.
    reading: watch::Sender<()>,
    sending: watch::Sender<()>,
}

/// The uploads of one terminal view. It outlives a reconnect, so that a batch
/// which the lost connection broke can be sent again, but only when asked.
#[derive(Clone)]
pub struct Uploads(Arc<Shared>);

impl Uploads {
    pub fn new(kernel: &Kernel, tell: Tell) -> Self {
        Self::create(kernel, tell, None)
    }
    pub fn for_target(
        kernel: &Kernel,
        catalog: &super::Catalog,
        target: &moke_domain::EffectiveTarget,
        tell: Tell,
    ) -> Self {
        let group = target
            .network
            .as_ref()
            .map(|route| catalog.uploads.group(&route.id));
        Self::create(kernel, tell, group)
    }

    fn create(kernel: &Kernel, tell: Tell, network: Option<Arc<OnNetwork>>) -> Self {
        let shared = Arc::new(Shared {
            network,
            tell,
            pools: kernel.pools.clone(),
            lane: kernel.lane.clone(),
            runtime: kernel.handle().clone(),
            state: Mutex::default(),
            left: Left::default(),
            reading: watch::Sender::new(()),
            sending: watch::Sender::new(()),
        });
        if let Some(network) = &shared.network {
            let mut views = network.views.lock().unwrap();
            views.retain(|v| v.strong_count() > 0);
            views.push(Arc::downgrade(&shared));
        }
        Self(shared)
    }

    fn available(&self) -> Result<(), &'static str> {
        if self
            .0
            .network
            .as_ref()
            .is_some_and(|n| n.paused.load(Ordering::SeqCst))
        {
            return Err("cancelled");
        }
        Ok(())
    }

    /// Shows the files first. They can be large or the wrong ones.
    /// `read` looks them up on a worker, and is told whether anybody still
    /// waits for it.
    pub fn ask(
        &self,
        read: impl FnOnce(&dyn Fn() -> bool) -> Result<Batch, &'static str> + Send + 'static,
    ) -> Result<(), &'static str> {
        self.read(read, None)
    }

    /// Sends at once, for a picture: pasting it was the decision.
    pub fn send(
        &self,
        read: impl FnOnce(&dyn Fn() -> bool) -> Result<Batch, &'static str> + Send + 'static,
        goal: Goal,
    ) -> Result<(), &'static str> {
        self.read(read, Some(goal))
    }

    fn read(
        &self,
        read: impl FnOnce(&dyn Fn() -> bool) -> Result<Batch, &'static str> + Send + 'static,
        goal: Option<Goal>,
    ) -> Result<(), &'static str> {
        let reading = self.0.reading.subscribe();
        let token = self.reserve()?;
        let (me, waiting) = (self.clone(), self.clone());
        self.0.runtime.spawn(async move {
            let wanted = move || current(&mut waiting.0.state.lock().unwrap().1, token).is_ok();
            let mut batch = tokio::task::spawn_blocking(move || (read(&wanted), reading));
            let done = tokio::time::timeout(QUIET, &mut batch).await;
            let batch = match done {
                Ok(batch) => batch,
                Err(_) => {
                    me.reading(token);
                    batch.await
                }
            };
            match batch {
                Ok((batch, _reading)) => me.begin(token, batch, goal),
                Err(_) => me.begin(token, Err("source"), goal),
            }
        });
        Ok(())
    }

    /// A large picture or a sleeping disk takes a moment.
    fn reading(&self, token: u64) {
        let mut state = self.0.state.lock().unwrap();
        if let Ok(current) = current(&mut state.1, token) {
            (self.0.tell)(report(current, 0));
        }
    }

    fn begin(&self, token: u64, batch: Result<Batch, &'static str>, goal: Option<Goal>) {
        let owner = Owner::default();
        let (batch, sending) = {
            let mut state = self.0.state.lock().unwrap();
            let Ok(current) = current(&mut state.1, token) else {
                return;
            };
            match batch {
                Ok(batch) => current.batch = batch,
                Err(code) => {
                    state.1 = None;
                    (self.0.tell)(closed(token));
                    (self.0.tell)(Report::Refused(code));
                    return;
                }
            }
            if goal.is_none() {
                current.stage = Stage::Asking;
                (self.0.tell)(report(current, 0));
                return;
            }
            current.stage = Stage::Sending(owner.clone());
            (current.batch.clone(), self.0.sending.subscribe())
        };
        if let Some(goal) = goal {
            self.start(token, batch, goal, owner, sending);
        }
    }

    /// Sends what was shown, or once more what failed.
    pub fn confirm(&self, token: u64, goal: Goal) -> Result<(), &'static str> {
        let owner = Owner::default();
        let (batch, sending) = {
            let mut state = self.0.state.lock().unwrap();
            self.available()?;
            let current = current(&mut state.1, token)?;
            if !matches!(current.stage, Stage::Asking | Stage::Failed(_)) {
                return Err("stale");
            }
            current.stage = Stage::Sending(owner.clone());
            (current.batch.clone(), self.0.sending.subscribe())
        };
        self.start(token, batch, goal, owner, sending);
        Ok(())
    }

    /// Inserts the paths where the terminal is now, as the user asked.
    pub async fn insert(&self, token: u64, session: &Session) -> Result<(), &'static str> {
        self.available()?;
        let paths = match &current(&mut self.0.state.lock().unwrap().1, token)?.stage {
            Stage::Sent(paths) => paths.clone(),
            _ => return Err("stale"),
        };
        let text = moke_domain::attachment_insertion(&paths);
        match session.attach_at(text, None, AttachClaim::new()).await {
            InputResult::Accepted => self.0.close(token),
            InputResult::Busy => return Err("busy"),
            _ => return Err("cancelled"),
        }
        Ok(())
    }

    /// Forgets the batch. One on the way stops and removes its own files.
    pub fn close(&self, token: u64) {
        self.stop_current(Some(token));
    }

    fn stop_current(&self, expected: Option<u64>) -> bool {
        let mut state = self.0.state.lock().unwrap();
        let Some(current) = state.1.as_mut() else {
            return false;
        };
        let token = current.token;
        if expected.is_some_and(|wanted| wanted != token) {
            return false;
        }
        if let Stage::Sending(owner) = &current.stage {
            owner.revoke();
            current.stage = Stage::Stopping;
            (self.0.tell)(closed(token));
            return true;
        } else if !matches!(current.stage, Stage::Stopping) {
            state.1 = None;
            (self.0.tell)(closed(token));
        }
        false
    }

    /// Stops whatever there is.
    pub fn stop(&self) {
        self.stop_current(None);
    }

    /// [`Self::stop`] before the connections of these terminals close for
    /// good.
    pub async fn finish(all: &[Self]) {
        all.iter().for_each(Self::stop);
        Self::cleaned(all, true).await;
    }

    /// Before the connection closes while its terminal stays. A batch on the
    /// way fails, and the user can send it again.
    pub async fn interrupt(&self) {
        if let Some(Current {
            stage: Stage::Sending(owner),
            ..
        }) = &self.0.state.lock().unwrap().1
        {
            owner.revoke();
        }
        Self::cleaned(std::slice::from_ref(self), false).await;
    }

    /// A batch needs the connection to remove what it wrote. Waits as long as
    /// somebody closing a window would, however many there are.
    async fn cleaned(all: &[Self], include_reads: bool) -> bool {
        let cleaned = async {
            for uploads in all {
                // Reconnect and retirement need only the remote connection.
                // Final shutdown also waits for local reads and temporary files.
                if include_reads {
                    uploads.0.reading.closed().await;
                }
                uploads.0.sending.closed().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(1), cleaned)
            .await
            .is_ok()
    }

    /// What was sent or failed before gives way. One that still waits for an
    /// answer or is on the way does not.
    fn reserve(&self) -> Result<u64, &'static str> {
        let mut state = self.0.state.lock().unwrap();
        self.available()?;
        match &state.1 {
            Some(old) if !matches!(old.stage, Stage::Sent(_) | Stage::Failed(_)) => {
                return Err("uploading");
            }
            Some(old) => (self.0.tell)(closed(old.token)),
            None => (),
        }
        state.0 += 1;
        let token = state.0;
        state.1 = Some(Current {
            token,
            batch: Batch::default(),
            stage: Stage::Reading,
        });
        Ok(token)
    }

    fn start(
        &self,
        token: u64,
        batch: Batch,
        goal: Goal,
        owner: Owner,
        sending: watch::Receiver<()>,
    ) {
        let shared = self.0.clone();
        self.0.runtime.spawn(async move {
            let _sending = sending;
            let result = shared.run(token, batch, goal, owner).await;
            shared.settle(token, result);
        });
    }
}

enum Done {
    Inserted,
    Waiting(Vec<String>),
}

impl Shared {
    async fn run(
        &self,
        token: u64,
        batch: Batch,
        goal: Goal,
        owner: Owner,
    ) -> Result<Done, &'static str> {
        let job = Attachment {
            owner: owner.clone(),
            connector: Beside {
                session: goal.session.clone(),
            },
            local: LocalPaths {
                lane: self.lane.clone(),
            },
            lane: self.lane.clone(),
            pools: &self.pools,
            progress: watch::Sender::new(0),
            left: self.left.clone(),
        };
        let sources = batch.items.iter().map(|item| Source {
            uri: item.path.clone(),
            name: Some(item.name.clone()),
            mime: None,
            fallback: "file".into(),
        });
        let progress = job.progress.subscribe();
        let upload = job.upload(
            &goal.user,
            goal.session.server_once_ready(),
            sources.collect(),
            goal.session.stopping(),
        );
        tokio::pin!(upload);
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + QUIET, STEP);
        let uploaded = loop {
            tokio::select! {
                result = &mut upload => break result.map_err(|error| reason(error).code())?,
                _ = tick.tick() => self.progress(token, *progress.borrow()),
            }
        };
        if goal.place.is_none() {
            return Ok(Done::Waiting(uploaded.paths));
        }
        let claim = AttachClaim::new();
        let text = moke_domain::attachment_insertion(&uploaded.paths);
        let inserted = tokio::select! {
            biased;
            _ = owner.cancelled() => false,
            result = goal.session.attach_at(text, goal.place, claim.clone()) =>
                result == InputResult::Accepted,
        };
        // The writer may have taken it while the user pressed cancel.
        claim.withdraw();
        Ok(if inserted || claim.claimed() {
            Done::Inserted
        } else {
            Done::Waiting(uploaded.paths)
        })
    }

    fn progress(&self, token: u64, sent: u64) {
        let mut state = self.state.lock().unwrap();
        if let Ok(current) = current(&mut state.1, token)
            && matches!(current.stage, Stage::Sending(_))
        {
            (self.tell)(report(current, sent));
        }
    }

    fn settle(&self, token: u64, result: Result<Done, &'static str>) {
        let mut state = self.state.lock().unwrap();
        let Ok(current) = current(&mut state.1, token) else {
            return;
        };
        if matches!(current.stage, Stage::Stopping) {
            state.1 = None;
            return;
        }
        match result {
            Ok(Done::Inserted) => {
                state.1 = None;
                (self.tell)(closed(token));
            }
            Ok(Done::Waiting(paths)) => {
                // Nothing is sent again, so nothing local has to stay.
                current.batch.keep = None;
                current.stage = Stage::Sent(paths);
                (self.tell)(report(current, 0));
            }
            Err(code) => {
                current.stage = Stage::Failed(code);
                (self.tell)(report(current, 0));
            }
        }
    }

    fn close(&self, token: u64) {
        let mut state = self.state.lock().unwrap();
        if current(&mut state.1, token).is_ok() {
            state.1 = None;
            (self.tell)(closed(token));
        }
    }
}

fn current(state: &mut Option<Current>, token: u64) -> Result<&mut Current, &'static str> {
    state.as_mut().filter(|c| c.token == token).ok_or("stale")
}

fn closed(token: u64) -> Report {
    Report::State(json!({"token": token, "state": "closed"}))
}

fn report(current: &Current, sent: u64) -> Report {
    let items = &current.batch.items;
    let files: Vec<_> = items
        .iter()
        .take(5)
        .map(|item| json!({"name": display_label(&item.name), "size": item.size}))
        .collect();
    let (state, code) = match &current.stage {
        Stage::Reading => ("reading", ""),
        Stage::Asking => ("asking", ""),
        Stage::Sending(_) | Stage::Stopping => ("sending", ""),
        Stage::Sent(_) => ("sent", ""),
        Stage::Failed(code) => ("failed", *code),
    };
    Report::State(json!({
        "token": current.token, "state": state, "code": code, "files": files, "count": items.len(),
        "sent": sent, "total": items.iter().map(|item| item.size).sum::<u64>(),
    }))
}

failure_codes! { Failure, UPLOAD_FAILURES;
    Unsafe => "unsafe",
    Source => "source",
    Write => "write",
    NoSftp => "noSftp",
    Login => "login",
    Disconnected => "disconnected",
    Failed => "failed",
}

/// What the user can do something about. The rest is one failure.
fn reason(error: attach::Error) -> Failure {
    let error = match error {
        attach::Error::Unsafe(_) => return Failure::Unsafe,
        attach::Error::NoName | attach::Error::MissingUser => return Failure::Failed,
        attach::Error::File(error) => error,
    };
    match error {
        FileError::Local { .. } => Failure::Source,
        FileError::Connect { error, .. } | FileError::Operation { error } => match error {
            SshError::Sftp { .. } => Failure::Write,
            SshError::NoSftp => Failure::NoSftp,
            SshError::AuthInput => Failure::Login,
            SshError::Cancelled | SshError::Io { .. } => Failure::Disconnected,
            _ => Failure::Failed,
        },
        // The session ended. A batch the user stopped shows nothing.
        FileError::Cancelled | FileError::Gone => Failure::Disconnected,
        _ => Failure::Failed,
    }
}

#[cfg(test)]
mod tests;
