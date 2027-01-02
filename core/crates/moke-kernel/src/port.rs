// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One ordered writer. The ordinary inbox cannot consume completion capacity.
use crate::platform::{Child, HostAnswer, HostRequest, Pending};
use crate::{
    clock::{Clock, Sample},
    control::*,
    projection::*,
};
use std::{sync::Arc, time::Duration};
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot, watch},
};

type Dispatch = Box<dyn FnOnce(&mut Ledger, Duration) + Send>;

/// Why a request got no answer from the host.
#[derive(Debug)]
pub(crate) enum Unanswered {
    /// The table had no free slot.
    Refused,
    /// The request closed first, such as at its deadline.
    Dropped,
    /// The kernel stopped.
    Closed,
}

/// Called once per hop, with the owning operation and its route snapshot.
/// Resolve settings in memory. An obsolete snapshot must return an error.
pub type LocalSshResolver = dyn Fn(OperationId, &moke_domain::EffectiveTarget, moke_ssh::Hop)
        -> Result<Option<moke_ssh::local::LocalSsh>, moke_ssh::SshError>
    + Send
    + Sync;

/// A connection to a host, over a jump host if `target` has one. The source
/// owner must revoke this snapshot when the effective settings change.
/// `current` only reads in-memory state, without blocking, performing I/O or
/// calling back into the kernel.
pub struct ConfiguredSsh {
    pub root: OperationId,
    pub target: moke_domain::EffectiveTarget,
    pub host: ConfiguredHop,
    pub jump: Option<ConfiguredHop>,
    pub current: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// The settings of one hop. They never apply to the other one.
pub struct ConfiguredHop {
    pub alias: Option<String>,
    pub remember: bool,
    pub auth: moke_ssh::local::ConfiguredAuth,
    pub open_file: Arc<moke_ssh::local::OpenFile>,
}

/// Only the first SSH hop is reached through the selected network. The alias
/// that is configured for the hop replaces the complete lookup name, including
/// the port.
pub fn route_fingerprint_key(
    target: &moke_domain::EffectiveTarget,
    jump: bool,
    alias: Option<&str>,
) -> Option<String> {
    let hop = if jump {
        target.jump.as_ref()?
    } else {
        &target.host
    };
    let network = target
        .network
        .as_ref()
        .filter(|_| jump || target.jump.is_none())
        .map(|n| n.id.as_str());
    let endpoint = &hop.endpoint;
    Some(match alias.filter(|s| !s.is_empty()) {
        Some(name) => moke_domain::fingerprint_key(&name.to_ascii_lowercase(), 22, network),
        None => moke_domain::fingerprint_key(&endpoint.address, endpoint.port, network),
    })
}

impl ConfiguredSsh {
    pub(crate) fn hop(&self, jump: bool) -> Option<&ConfiguredHop> {
        if jump {
            self.jump.as_ref()
        } else {
            Some(&self.host)
        }
    }

    pub(crate) fn accepts(
        &self,
        root: OperationId,
        target: &moke_domain::EffectiveTarget,
        epoch: u64,
        jump: bool,
    ) -> bool {
        let plain = |host: &moke_domain::RouteHost| {
            host.network_id.is_empty() && !host.telnet && !host.use_mosh
        };
        let way = match (&target.jump, &self.jump) {
            (None, None) => target.host.jump_id.is_empty() && !jump,
            (Some(via), Some(_)) => {
                !via.id.is_empty()
                    && target.host.jump_id == via.id
                    && via.jump_id.is_empty()
                    && plain(via)
            }
            _ => false,
        };
        self.root == root
            && epoch == 0
            && self.target == *target
            && target.network.is_none()
            && plain(&target.host)
            && way
            && (self.current)()
    }
}

/// Hears what a connection does besides its result, on the connection's own
/// task. The kernel neither keeps nor logs it.
pub type Reports = dyn Fn(OperationId, moke_ssh::Hop, moke_ssh::hooks::Report<'_>) + Send + Sync;

#[derive(Clone)]
pub struct Port {
    pub(crate) reports: Option<Arc<Reports>>,
    pub(crate) password_retries: bool,
    pub(crate) local_ssh: Option<Arc<LocalSshResolver>>,
    pub(crate) configured_ssh: Option<Arc<ConfiguredSsh>>,
    pub(crate) handle: Handle,
    pub(crate) interactive_credential_timeout: Option<Duration>,
    // A control login has a credential form but no terminal for server questions.
    pub(crate) credential_prompt: bool,
    #[cfg(feature = "vt")]
    pub(crate) effects: Arc<tokio::sync::Semaphore>,
    #[cfg(feature = "vt")]
    pub(crate) screen_budget: moke_vt::replica::Budget,
    #[cfg(feature = "vt")]
    pub(crate) frame_budget: Arc<tokio::sync::Semaphore>,
    pub(crate) default_control: Arc<std::sync::OnceLock<String>>,
    pub(crate) store_hub: crate::tmux::Published,
    pub(crate) storage: crate::store::Storage,
    /// A live handoff also depends on the trust block, outside route lineage.
    pub(crate) handoff_changes: watch::Sender<()>,
    #[cfg(all(test, feature = "vt"))]
    pub(crate) before_handoff_check: Option<Arc<dyn Fn() -> crate::session::Io<()> + Send + Sync>>,
    pub(crate) gates: crate::store::TrustGates,
    pub(crate) lineage: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) approvals: crate::platform::Approvals,
    /// The network runtime of this kernel.
    pub(crate) network: crate::network::Network,
    id: u64,
    ordinary: mpsc::Sender<Dispatch>,
    reserved: mpsc::Sender<Dispatch>,
    changes: watch::Receiver<()>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Closed;

#[cfg(feature = "vt")]
pub(crate) const FRAME_BUDGET: usize = 128 << 20;

pub(crate) const SLOTS: usize = 128;
const QUEUE: usize = 64;
const MAX_TITLE: usize = 4096;

impl Port {
    pub(crate) fn start(handle: &Handle, id: u64, clock: Arc<dyn Clock>) -> Self {
        Self::start_supervised(handle, id, clock, || std::process::abort())
    }

    fn start_supervised(
        handle: &Handle,
        id: u64,
        clock: Arc<dyn Clock>,
        fatal: impl FnOnce() + Send + 'static,
    ) -> Self {
        let (ordinary, rx) = mpsc::channel(QUEUE);
        let (reserved, urgent) = mpsc::channel(QUEUE);
        let (changed, changes) = watch::channel(());
        let mut ledger = Ledger::new(id, SLOTS);
        let gates = crate::store::TrustGates::default();
        ledger.gates = gates.clone();
        let writer = handle.spawn(run(ledger, rx, urgent, clock.clone(), changed));
        // A panicked writer may have partially committed a transition. Normal
        // channel closure and runtime shutdown do not indicate corruption.
        handle.spawn(async move {
            if writer.await.is_err_and(|error| error.is_panic()) {
                fatal();
            }
        });
        Self {
            handle: handle.clone(),
            interactive_credential_timeout: None,
            credential_prompt: false,
            reports: None,
            password_retries: false,
            local_ssh: None,
            configured_ssh: None,
            #[cfg(feature = "vt")]
            effects: Arc::new(tokio::sync::Semaphore::new(256 << 10)),
            #[cfg(feature = "vt")]
            screen_budget: Default::default(),
            #[cfg(feature = "vt")]
            frame_budget: Arc::new(tokio::sync::Semaphore::new(FRAME_BUDGET)),
            default_control: Default::default(),
            store_hub: Default::default(),
            storage: Default::default(),
            handoff_changes: watch::channel(()).0,
            #[cfg(all(test, feature = "vt"))]
            before_handoff_check: None,
            gates,
            lineage: Default::default(),
            clock,
            approvals: Default::default(),
            network: crate::network::Network::new(),
            id,
            ordinary,
            reserved,
            changes,
        }
    }

    pub fn set_default_control(&self, value:String) -> bool {
        self.default_control.get_or_init(|| value.clone()) == &value
    }
    /// Override the credential deadline for visible sessions opened through
    /// this port. Other callers keep the normal authentication deadline.
    pub fn with_interactive_credential_timeout(mut self, timeout: Duration) -> Self {
        self.interactive_credential_timeout = Some(timeout);
        self
    }

    /// Ask for another password on the same connection while a server that
    /// refused one still takes them. Other callers see the login fail.
    pub fn with_password_retries(mut self) -> Self {
        self.password_retries = true;
        self
    }

    /// Report on the connections made through this port. Without it only their
    /// classified error is known.
    pub fn with_reports(mut self, reports: Arc<Reports>) -> Self {
        self.reports = Some(reports);
        self
    }

    /// Enable local identities and read-only host key files on this port.
    /// Clones made before this call keep their original behavior.
    pub fn with_local_ssh(mut self, resolve: Arc<LocalSshResolver>) -> Self {
        self.local_ssh = Some(resolve);
        self
    }

    /// Bind the resolver on this clone to one configuration snapshot.
    pub fn with_configured_ssh(mut self, source: ConfiguredSsh) -> Self {
        self.configured_ssh = Some(Arc::new(source));
        self
    }

    pub fn instance(&self) -> u64 {
        self.id
    }

    #[cfg(feature = "vt")]
    pub(crate) async fn launch(
        &self,
        action: impl FnOnce(&mut Ledger) -> Admission + Send + 'static,
    ) -> Result<Admission, Closed> {
        let (tx, rx) = oneshot::channel();
        match self.ordinary.try_send(Box::new(move |ledger, _| {
            let _ = tx.send(action(ledger));
        })) {
            Ok(()) => rx.await.map_err(|_| Closed),
            Err(mpsc::error::TrySendError::Full(_)) => Ok(Admission::Busy),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(Closed),
        }
    }
    pub async fn submit(
        &self,
        op: OperationId,
        kind: ReplyKind,
        source: u64,
        timeout_ms: u64,
    ) -> Result<Admission, Closed> {
        if timeout_ms == 0 || timeout_ms > 86_400_000 {
            return Ok(Admission::Invalid);
        }
        let (tx, rx) = oneshot::channel();
        // No await before this enqueue. Cancellation drops the receipt only.
        match self.ordinary.try_send(Box::new(move |ledger, now| {
            let result = ledger.submit(
                op,
                kind,
                source,
                now.saturating_add(Duration::from_millis(timeout_ms)),
            );
            let _ = tx.send(result);
        })) {
            Ok(()) => rx.await.map_err(|_| Closed),
            Err(mpsc::error::TrySendError::Full(_)) => Ok(Admission::Busy),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(Closed),
        }
    }

    pub(crate) async fn dispatch<T: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Ledger, Duration) -> T + Send + 'static,
    ) -> Result<T, Closed> {
        let (tx, rx) = oneshot::channel();
        self.reserved
            .send(Box::new(move |ledger, now| {
                let _ = tx.send(action(ledger, now));
            }))
            .await
            .map_err(|_| Closed)?;
        rx.await.map_err(|_| Closed)
    }

    /// Queues `action` without waiting; fails when the queue is full or the
    /// kernel stopped.
    pub(crate) fn try_dispatch(
        &self,
        action: impl FnOnce(&mut Ledger, Duration) + Send + 'static,
    ) -> Result<(), Closed> {
        self.reserved
            .try_send(Box::new(action))
            .map_err(|_| Closed)
    }

    pub(crate) async fn ask(
        &self,
        root: OperationId,
        request: HostRequest,
    ) -> Result<(HostAnswer, Child), moke_ssh::SshError> {
        self.ask_noting(root, request, |_| {}).await
    }
    /// As [Self::ask]; `admitted` learns the request's operation as soon as
    /// the ledger admitted it, before any answer.
    pub(crate) async fn ask_noting(
        &self,
        root: OperationId,
        request: HostRequest,
        admitted: impl FnOnce(OperationId),
    ) -> Result<(HostAnswer, Child), moke_ssh::SshError> {
        self.ask_noting_with_timeout(root, request, None, admitted)
            .await
    }
    pub(crate) async fn ask_noting_with_timeout(
        &self,
        root: OperationId,
        request: HostRequest,
        timeout: Option<Duration>,
        admitted: impl FnOnce(OperationId),
    ) -> Result<(HostAnswer, Child), moke_ssh::SshError> {
        use moke_ssh::SshError;
        let route = matches!(request, HostRequest::Route { .. });
        let (answer, owner) = self
            .ask_with_proof(root, request, None, timeout, admitted)
            .await
            .map_err(|e| match e {
                Unanswered::Refused if route => SshError::Dial { code: "BUSY".into() },
                Unanswered::Refused => SshError::Callback,
                Unanswered::Dropped | Unanswered::Closed => SshError::Cancelled,
            })?;
        if matches!(answer, HostAnswer::Failed) {
            return Err(SshError::Callback);
        }
        Ok((answer, owner))
    }
    /// The host's answer, or why there was none.
    pub(crate) async fn try_ask(
        &self,
        root: OperationId,
        request: HostRequest,
    ) -> Result<(HostAnswer, Child), Unanswered> {
        self.ask_with_proof(root, request, None, None, |_| {}).await
    }
    pub(crate) async fn ask_with_proof(
        &self,
        root: OperationId,
        request: HostRequest,
        target: Option<(Arc<moke_domain::EffectiveTarget>, u64)>,
        timeout: Option<Duration>,
        admitted: impl FnOnce(OperationId),
    ) -> Result<(HostAnswer, Child), Unanswered> {
        let (sink, rx) = oneshot::channel();
        let port = self.clone();
        let deadline = timeout.unwrap_or_else(|| request.timeout());
        let configured = match (&self.configured_ssh, &request) {
            (Some(source), HostRequest::Verify { jump, legacy, .. }) => {
                let Some((target, epoch)) = &target else {
                    return Err(Unanswered::Refused);
                };
                if !source.accepts(root, target, *epoch, *jump) {
                    return Err(Unanswered::Refused);
                }
                Some((source.clone(), legacy.clone()))
            }
            _ => None,
        };
        let proof = match (&request, target) {
            (
                HostRequest::Verify {
                    jump, fingerprint, ..
                },
                Some((target, epoch)),
            ) => Some(crate::store::Proof {
                target,
                epoch,
                jump: *jump,
                fingerprint: fingerprint.clone(),
                deadline,
            }),
            _ => None,
        };
        let owner = self
            .dispatch(move |l, now| {
                let op = l.request_with_timeout(
                    root,
                    Pending {
                        request,
                        sink: Some(sink),
                        settle: None,
                    },
                    deadline,
                    now,
                )?;
                if let Some(mut proof) = proof {
                    proof.deadline = now.saturating_add(proof.deadline);
                    match configured {
                        Some((source, legacy)) => {
                            port.gates.register_configured(op, proof, source, legacy)
                        }
                        None => port.gates.register(op, proof),
                    }
                }
                Some(Child {
                    op,
                    handle: port.handle.clone(),
                    port,
                    armed: true,
                })
            })
            .await
            .map_err(|_| Unanswered::Closed)?
            .ok_or(Unanswered::Refused)?;
        admitted(owner.op);
        let answer = rx.await.map_err(|_| Unanswered::Dropped)?;
        Ok((answer, owner))
    }
    pub async fn host_request(&self, id: RequestId) -> Result<Option<(HostRequest, u64)>, Closed> {
        self.dispatch(move |l, _| l.body(id)).await
    }
    /// Check the absolute millisecond deadline returned by `host_request`
    /// when claiming a delayed operation at the host.
    pub fn before_deadline(&self, deadline_millis: u64) -> bool {
        self.clock.sample().elapsed < Duration::from_millis(deadline_millis)
    }
    pub async fn host_answer(&self, id: RequestId, value: HostAnswer) -> Result<Decision, Closed> {
        self.dispatch(move |l, _| l.answer(id, value)).await
    }
    /// Adopts the descriptor of `handoff`. The ledger action that converts
    /// the offer naming its resource also takes ownership, so a waiter that
    /// is gone by then leaves the close to the dropped descriptor, which keeps
    /// `reservation` until it is closed. `None` when that offer is closed or
    /// names another resource: its Release follows and the host keeps the
    /// descriptor.
    pub(crate) async fn adopt(
        &self,
        handoff: crate::files::local::Handoff,
        reservation: crate::files::local::Reservation,
        lane: crate::files::local::Lane,
    ) -> Result<Option<crate::files::local::Descriptor>, Closed> {
        self.dispatch(move |l, _| handoff.adopt(l, reservation, lane))
            .await
    }
    /// Dispatch samples the suspend-aware clock and expires requests before each job.
    pub async fn resume(&self) -> Result<(), Closed> {
        self.dispatch(|_, _| ()).await
    }

    pub async fn operation(&self, op: OperationId) -> Result<Option<OperationState>, Closed> {
        self.dispatch(move |l, _| l.state(op)).await
    }
    /// Revoke the owner. An already resolved outcome stays final, but its
    /// resources must still be released through the reliable stream.
    pub async fn cancel(&self, op: OperationId) -> Result<Option<OperationState>, Closed> {
        self.dispatch(move |l, _| l.cancel(op)).await
    }
    pub async fn dispose(&self, op: OperationId) -> Result<bool, Closed> {
        self.dispatch(move |l, _| l.dispose(op)).await
    }
    pub async fn reply(&self, id: RequestId, value: PlatformReply) -> Result<Decision, Closed> {
        self.dispatch(move |l, _| l.reply(id, value)).await
    }
    pub async fn offer_status(
        &self,
        id: RequestId,
        resource: u64,
    ) -> Result<Option<Decision>, Closed> {
        self.dispatch(move |l, _| l.offer_status(id, resource))
            .await
    }
    /// A single application reader must deduplicate requests and resource
    /// releases by ID before acknowledging the batch. Views never call this.
    pub async fn next_control(&self) -> Result<ControlBatch, Closed> {
        let mut changes = self.changes.clone();
        loop {
            changes.borrow_and_update();
            if let Some(batch) = self.dispatch(|l, _| l.next()).await? {
                return Ok(batch);
            }
            changes.changed().await.map_err(|_| Closed)?;
        }
    }
    pub async fn ack(&self, instance: u64, sequence: u64) -> Result<bool, Closed> {
        self.dispatch(move |l, _| l.ack(instance, sequence)).await
    }
    pub async fn bind(&self, op: OperationId, view: u64) -> Result<Option<ViewSnapshot>, Closed> {
        self.dispatch(move |l, _| l.views.bind(op, view)).await
    }
    pub async fn unbind(&self, b: Binding) -> Result<bool, Closed> {
        self.dispatch(move |l, _| l.views.unbind(b)).await
    }
    pub async fn snapshot(&self, b: Binding) -> Result<Option<ViewSnapshot>, Closed> {
        self.dispatch(move |l, _| l.views.snapshot(b)).await
    }
    pub async fn read(&self, b: Binding, after: u64) -> Result<Option<ViewBatch>, Closed> {
        self.dispatch(move |l, now| l.views.read(b, after, now.as_millis() as u64))
            .await
    }
    /// Native publishers never wait for a view. Only bounded state may be retained.
    pub async fn title(&self, op: OperationId, title: String) -> Result<bool, Closed> {
        if title.len() > MAX_TITLE {
            return Ok(false);
        }
        self.dispatch(move |l, _| {
            if l.state(op)
                .is_none_or(|s| s.phase != crate::executor::Phase::Open)
            {
                return false;
            }
            l.views.publish(op, Change::Title { title });
            true
        })
        .await
    }
}

async fn run(
    mut ledger: Ledger,
    mut ordinary: mpsc::Receiver<Dispatch>,
    mut reserved: mpsc::Receiver<Dispatch>,
    clock: Arc<dyn Clock>,
    changed: watch::Sender<()>,
) {
    loop {
        let next = ledger.deadline();
        let timer = async {
            if let Some(deadline) = next {
                // The timer clock may exclude suspend. Bound the lag on wake even
                // when the application has no active view to report a resume.
                tokio::time::sleep(
                    deadline
                        .saturating_sub(clock.sample().elapsed)
                        .min(Duration::from_secs(2)),
                )
                .await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        let (job, urgent) = tokio::select! {
            biased;
            msg=reserved.recv()=>(msg,true),
            msg=ordinary.recv()=>(msg,false),
            _=timer=>{
                ledger.expire(clock.sample().elapsed);
                changed.send_replace(());
                continue;
            }
        };
        let Some(job) = job else { break };
        // Snapshot the backlog. A flood of later producers cannot postpone cancellation.
        if urgent {
            for _ in 0..ordinary.len() {
                let Ok(prior) = ordinary.try_recv() else {
                    break;
                };
                let now = clock.sample().elapsed;
                ledger.expire(now);
                prior(&mut ledger, now);
            }
        }
        let now = clock.sample().elapsed;
        ledger.expire(now);
        job(&mut ledger, now);
        if ledger.has_delivery() {
            changed.send_replace(());
        }
    }
}

pub(crate) struct SystemClock(pub tokio::time::Instant);

/// Time since the system started, without what it slept.
#[cfg(windows)]
fn awake() -> Duration {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryUnbiasedInterruptTime(time: *mut u64) -> i32;
    }
    let mut ticks = 0;
    // SAFETY: a valid place for the count of 100 ns, which always succeeds.
    unsafe { QueryUnbiasedInterruptTime(&mut ticks) };
    Duration::from_nanos(ticks.saturating_mul(100))
}

impl Clock for SystemClock {
    fn sample(&self) -> Sample {
        let runnable = self.0.elapsed();
        #[cfg(any(target_os = "android", target_os = "linux", target_os = "macos"))]
        let elapsed = {
            // The monotonic clock includes suspend on Darwin, but not on Linux.
            #[cfg(target_os = "macos")]
            let id = libc::CLOCK_MONOTONIC;
            #[cfg(any(target_os = "android", target_os = "linux"))]
            let id = libc::CLOCK_BOOTTIME;
            let mut t = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: t is a valid writable timespec for this call.
            let status = unsafe { libc::clock_gettime(id, &mut t) };
            assert_eq!(status, 0);
            Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
        };
        #[cfg(not(any(target_os = "android", target_os = "linux", target_os = "macos")))]
        let elapsed = runnable;
        // The performance counter behind `elapsed` also counts sleep.
        #[cfg(windows)]
        let runnable = awake();
        Sample { elapsed, runnable }
    }
}

/// For tests that explicitly advance paused runtime time.
#[cfg(test)]
pub(crate) struct TestClock(pub tokio::time::Instant);
#[cfg(test)]
impl Clock for TestClock {
    fn sample(&self) -> Sample {
        let elapsed = self.0.elapsed();
        Sample { elapsed, runnable: elapsed }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::Future,
        task::{Context, Poll, Waker},
    };
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn deadlines_use_the_suspend_inclusive_clock() {
        #[cfg(target_os = "macos")]
        let id = libc::CLOCK_MONOTONIC;
        #[cfg(target_os = "linux")]
        let id = libc::CLOCK_BOOTTIME;
        let now = || {
            let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            // SAFETY: t is writable for the duration of the call.
            assert_eq!(unsafe { libc::clock_gettime(id, &mut t) }, 0);
            Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
        };
        let clock = SystemClock(tokio::time::Instant::now());
        let before = now();
        let sample = clock.sample();
        assert!((before..=now()).contains(&sample.elapsed));
    }

    #[tokio::test(start_paused = true)]
    async fn a_panicked_dispatch_reaches_the_fatal_handler() {
        let (report, fatal) = oneshot::channel();
        let port = Port::start_supervised(
            &Handle::current(),
            1,
            Arc::new(TestClock(tokio::time::Instant::now())),
            move || report.send(()).unwrap(),
        );
        let result: Result<(), Closed> = port.dispatch(|_, _| panic!("injected failure")).await;
        assert_eq!(result, Err(Closed));
        tokio::time::timeout(Duration::from_secs(1), fatal)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_receipt_does_not_lose_admission_or_change_deadline() {
        let p = Port::start(
            &Handle::current(),
            3,
            Arc::new(TestClock(tokio::time::Instant::now())),
        );
        let op = OperationId {
            instance: 3,
            serial: 1,
        };
        {
            let mut submission = Box::pin(p.submit(op, ReplyKind::Handle, 1, 100));
            assert_eq!(
                submission
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop())),
                Poll::Pending
            );
        }
        assert_eq!(
            p.operation(op).await.unwrap().unwrap().outcome,
            Outcome::Pending
        );
        let batch = p.next_control().await.unwrap();
        let Notice::Request { id, .. } = batch.items[0] else {
            unreachable!()
        };
        assert!(p.ack(3, batch.sequence).await.unwrap());
        tokio::time::advance(Duration::from_millis(100)).await;
        assert_eq!(
            p.reply(id, PlatformReply::Offer { resource: 2 })
                .await
                .unwrap(),
            Decision::Rejected
        );
        assert_eq!(
            p.operation(op).await.unwrap().unwrap().outcome,
            Outcome::TimedOut
        );
        let delivery = p.next_control().await.unwrap();
        assert!(p.ack(3, delivery.sequence).await.unwrap());
        assert!(p.dispose(op).await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn resumed_clock_expires_delivered_requests_without_advancing_runnable_time() {
        use std::sync::atomic::{AtomicU64, Ordering};
        #[derive(Default)]
        struct Manual(AtomicU64);
        impl Clock for Manual {
            fn sample(&self) -> Sample {
                Sample {
                    elapsed: Duration::from_secs(self.0.load(Ordering::Acquire)),
                    runnable: Duration::ZERO,
                }
            }
        }
        for report in [true, false] {
            let clock = Arc::new(Manual::default());
            let port = Port::start(&Handle::current(), 4, clock.clone());
            let op = OperationId {
                instance: 4,
                serial: 1,
            };
            port.submit(op, ReplyKind::Permission, 0, 90000)
                .await
                .unwrap();
            let batch = port.next_control().await.unwrap();
            port.ack(4, batch.sequence).await.unwrap();
            let before = tokio::time::Instant::now();
            clock.0.store(100, Ordering::Release);
            if report {
                port.resume().await.unwrap();
            }
            tokio::task::yield_now().await;
            let mut changes = port.changes.clone();
            if !report {
                changes.borrow_and_update();
                tokio::time::advance(Duration::from_secs(2)).await;
                changes.changed().await.unwrap();
            }
            let batch = port.next_control().await.unwrap();
            assert!(before.elapsed() <= Duration::from_secs(if report { 0 } else { 2 }));
            assert!(batch.items.iter().any(|n| matches!(
                n,
                Notice::Terminal {
                    outcome: Outcome::TimedOut,
                    ..
                }
            )));
        }
    }
}

#[cfg(test)]
mod bridge_tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_dismissed_prompt_reaches_only_the_dial_that_showed_it() {
        use crate::platform::{DialApproval, Platform};
        use moke_ssh::hooks::AsyncHooks;
        let port = Port::start(
            &Handle::current(),
            10,
            Arc::new(TestClock(tokio::time::Instant::now())),
        );
        let root = OperationId {
            instance: 10,
            serial: 1,
        };
        let dial = DialApproval::new(&port);
        let (notices, mut progress) = mpsc::channel(4);
        let platform = Platform {
            port: port.clone(),
            root,
            target: Arc::new(moke_domain::EffectiveTarget {
                host: moke_domain::RouteHost {
                    id: "s".into(),
                    telnet: false,
                    use_mosh: true,
                    auth: moke_domain::RouteAuth::Password,
                    network_id: String::new(),
                    jump_id: String::new(),
                    endpoint: moke_domain::RouteEndpoint {
                        address: "h".into(),
                        port: 22,
                        username: "u".into(),
                    },
                },
                jump: None,
                network: None,
            }),
            epoch: crate::identity::SessionNetworkEpoch(0),
            notices,
            approval: dial.clone(),
            dial: crate::platform::NetworkDial::session(&port, root, root),
            terminal_input: None,
        };
        let asking = tokio::spawn(async move {
            platform
                .credentials(moke_ssh::Hop::Target, Box::new(|| false))
                .await
                .map(|_| ())
        });
        let _ = progress.recv().await;
        let batch = port.next_control().await.unwrap();
        let Notice::Request { id, .. } = batch.items[0] else {
            panic!()
        };
        assert!(port.ack(10, batch.sequence).await.unwrap());
        assert!(!port.dismiss_approval(id.owner));
        assert_eq!(
            port.host_answer(id, HostAnswer::Approval).await.unwrap(),
            Decision::Accepted
        );
        asking.await.unwrap().unwrap();
        assert!(dial.shown() && !*dial.dismissed().borrow());
        assert!(port.dismiss_approval(id.owner));
        assert!(*dial.dismissed().borrow());
        drop(dial);
        // A late dismissal cannot reach a later dial.
        assert!(!port.dismiss_approval(id.owner));
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_is_a_resource_held_until_its_release_is_confirmed() {
        let port = Port::start(
            &Handle::current(),
            9,
            Arc::new(TestClock(tokio::time::Instant::now())),
        );
        let root = OperationId {
            instance: 9,
            serial: 1,
        };
        let caller = port.clone();
        let task = tokio::spawn(async move {
            caller
                .ask(
                    root,
                    HostRequest::FileOpen {
                        uri: "content://a".into(),
                        mode: crate::files::local::OpenMode::Read,
                    },
                )
                .await
        });
        let batch = port.next_control().await.unwrap();
        let Notice::Request { id, .. } = batch.items[0] else {
            panic!()
        };
        assert_eq!(id.expected, ReplyKind::Handle);
        assert!(port.ack(9, batch.sequence).await.unwrap());
        assert_eq!(
            port.host_answer(id, HostAnswer::file(0, 1))
                .await
                .unwrap(),
            Decision::Invalid
        );
        assert_eq!(
            port.host_answer(id, HostAnswer::file(5, 40000))
                .await
                .unwrap(),
            Decision::Accepted
        );
        let (answer, child) = task.await.unwrap().unwrap();
        assert!(matches!(answer, HostAnswer::File { token: 40000, .. }));
        let handoff = port.next_control().await.unwrap();
        assert!(handoff.items.iter().any(|n| matches!(
            n,
            Notice::Handoff {
                resource: 5,
                accepted: true,
                ..
            }
        )));
        assert!(port.ack(9, handoff.sequence).await.unwrap());
        drop(child);
        let release = port.next_control().await.unwrap();
        assert!(release.items.contains(&Notice::Release { id, resource: 5 }));
        // Until the host confirms closing it, the file keeps its slot.
        assert_eq!(
            port.operation(id.owner).await.unwrap().unwrap().phase,
            crate::executor::Phase::WorkersExited
        );
        assert!(!port.dispose(id.owner).await.unwrap());
        assert!(port.ack(9, release.sequence).await.unwrap());
        assert!(port.dispose(id.owner).await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn credentials_are_delivered_once_and_children_do_not_retire_the_next_root() {
        let port = Port::start(
            &Handle::current(),
            8,
            Arc::new(TestClock(tokio::time::Instant::now())),
        );
        let root = OperationId {
            instance: 8,
            serial: 1,
        };
        let caller = port.clone();
        let task = tokio::spawn(async move {
            caller
                .ask(root, HostRequest::Authenticate { jump: true })
                .await
        });
        let batch = port.next_control().await.unwrap();
        let Notice::Request { id, source } = batch.items[0] else {
            panic!()
        };
        assert_eq!(source, root.serial);
        assert!(matches!(
            port.host_request(id).await.unwrap(),
            Some((HostRequest::Authenticate { jump: true }, _))
        ));
        assert_eq!(
            port.host_answer(id, HostAnswer::Done).await.unwrap(),
            Decision::Invalid
        );
        assert!(port.ack(8, batch.sequence).await.unwrap());
        assert_eq!(
            port.host_answer(id, HostAnswer::Approval).await.unwrap(),
            Decision::Accepted
        );
        assert!(matches!(task.await.unwrap(), Ok((HostAnswer::Approval, _))));
        assert!(port.host_request(id).await.unwrap().is_none());
        assert_eq!(
            port.submit(
                OperationId { serial: 2, ..root },
                ReplyKind::Permission,
                1,
                1000
            )
            .await
            .unwrap(),
            Admission::Accepted
        );
    }

    #[cfg(feature = "vt")]
    #[tokio::test(start_paused = true)]
    async fn local_identities_are_opt_in_and_recheck_the_route_after_trust() {
        use crate::identity::SessionNetworkEpoch;
        use crate::platform::{DialApproval, NetworkDial, Platform};
        use moke_ssh::{Hop, SshError, hooks::AsyncHooks, local::LocalSsh};

        let port = Port::start(&Handle::current(), 16, Arc::new(TestClock(tokio::time::Instant::now())));
        let root = OperationId { instance: 16, serial: 1 };
        let target = Arc::new(crate::session::fake::seed().target);
        let (notices, _rx) = tokio::sync::mpsc::channel(4);
        let mut platform = Platform {
            port: port.clone(),
            root,
            target: target.clone(),
            epoch: SessionNetworkEpoch(1),
            notices,
            approval: DialApproval::new(&port),
            dial: NetworkDial::session(&port, root, root),
            terminal_input: None,
        };
        assert!(platform.local_ssh(Hop::Target).unwrap().is_none());
        platform.port = port.clone().with_local_ssh(Arc::new(move |op, _, hop| {
            assert_eq!(op, root);
            Ok((hop == Hop::Target).then(|| LocalSsh {
                known_hosts: Default::default(),
                identities: Some(Default::default()),
                report: Arc::new(|_| {}),
            }))
        }));
        assert!(platform.local_ssh(Hop::Target).unwrap().is_some());
        assert!(platform.local_ssh(Hop::Jump).unwrap().is_none());
        assert!(port.local_ssh.is_none());

        tokio::time::timeout(Duration::from_secs(2), async {
            let check = tokio::spawn(platform.before_local_auth(Hop::Target));
            let batch = port.next_control().await.unwrap();
            let id = batch.items.iter().find_map(|item| match item {
                Notice::Request { id, .. } => Some(*id),
                _ => None,
            }).unwrap();
            assert!(port.ack(16, batch.sequence).await.unwrap());
            assert!(matches!(port.host_request(id).await.unwrap(), Some((HostRequest::Route { jump: false, .. }, _))));
            let changed = HostAnswer::Route { target: (*target).clone(), epoch: 2, lineage: 0 };
            assert_eq!(port.host_answer(id, changed).await.unwrap(), Decision::Accepted);
            assert!(matches!(check.await.unwrap(), Err(SshError::Dial { .. })));
        }).await.unwrap();
    }

    #[cfg(feature = "vt")]
    #[tokio::test(start_paused = true)]
    async fn visible_sessions_and_control_forms_use_the_optional_credential_timeout() {
        use crate::identity::SessionNetworkEpoch;
        use crate::platform::{DialApproval, NetworkDial, Platform};
        use moke_ssh::{Hop, hooks::AsyncHooks};
        use std::sync::atomic::AtomicBool;

        let port = Port::start(
            &Handle::current(),
            15,
            Arc::new(TestClock(tokio::time::Instant::now())),
        );
        let measure = |port: Port, serial: u64, visible: bool| {
            let target = Arc::new(crate::session::fake::seed().target);
            async move {
                let root = OperationId {
                    instance: 15,
                    serial,
                };
                let (notices, _rx) = tokio::sync::mpsc::channel(4);
                let platform = Platform {
                    port: port.clone(),
                    root,
                    target,
                    epoch: SessionNetworkEpoch(0),
                    notices,
                    approval: DialApproval::new(&port),
                    dial: NetworkDial::session(&port, root, root),
                    terminal_input: Some(Arc::new(AtomicBool::new(visible))),
                };
                let retries = platform.retries();
                let task = tokio::spawn(async move {
                    platform.credentials(Hop::Target, Box::new(|| false)).await
                });
                let id = loop {
                    let batch = port.next_control().await.unwrap();
                    assert!(port.ack(15, batch.sequence).await.unwrap());
                    if let Some(id) = batch.items.iter().find_map(|n| match n {
                        Notice::Request { id, .. } => Some(*id),
                        _ => None,
                    }) {
                        break id;
                    }
                };
                let (_, deadline_ms) = port.host_request(id).await.unwrap().unwrap();
                assert_eq!(
                    port.host_answer(id, HostAnswer::Approval).await.unwrap(),
                    Decision::Accepted
                );
                assert!(task.await.unwrap().is_ok());
                (deadline_ms, retries)
            }
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            assert_eq!(measure(port.clone(), 1, true).await, (30_000, false));
            let port = port.with_interactive_credential_timeout(Duration::from_secs(150));
            assert_eq!(measure(port.clone(), 2, false).await, (30_000, false));
            assert_eq!(measure(port.clone(), 3, true).await, (150_000, false));
            let mut login = port
                .with_interactive_credential_timeout(Duration::from_secs(100))
                .with_password_retries();
            login.credential_prompt = true;
            assert_eq!(measure(login, 4, false).await, (100_000, true));
        })
        .await
        .unwrap();
    }
}
