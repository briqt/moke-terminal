// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

use moke_kernel::{
    control::Admission,
    store::StoreEdit,
    tmux::{TmuxClaim, TmuxClaimRoute},
};

pub enum Answer {
    Refreshed,
    Updated,
    Reuse(Arc<Link>),
    Staged(Arc<Link>),
}

pub struct Request {
    pub(super) id: OperationId,
    source: Arc<Link>,
    pub(super) operation: Operation,
    pub(super) writing: Mutex<Option<OperationId>>,
    can_replace: bool,
    cancel: Arc<AtomicBool>,
    staged: Mutex<Option<Arc<Link>>>,
}
impl Request {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    pub fn refreshing(&self) -> bool {
        matches!(self.operation, Operation::Refresh)
    }
    pub fn creating(&self) -> bool {
        matches!(self.operation, Operation::Create(_))
    }
    pub fn writing(&self) -> bool {
        self.writing.lock().unwrap().is_some()
    }
    pub fn source(&self) -> &Arc<Link> {
        &self.source
    }
}

impl Sessions {
    pub async fn issue(
        &self,
        serial: u64,
        source: Arc<Link>,
        operation: Operation,
        can_replace: bool,
        cancel: Arc<AtomicBool>,
    ) -> Result<Arc<Request>> {
        if !source.enabled || self.get(&source.scope).is_none() || cancel.load(Ordering::Acquire) {
            return Err("stale");
        }
        let id = OperationId {
            instance: self.port.instance(),
            serial,
        };
        let action = operation.action();
        let scope = source.scope.clone();
        let request = Arc::new(Request {
            id,
            source,
            operation,
            writing: Default::default(),
            can_replace,
            cancel,
            staged: Default::default(),
        });
        {
            let mut data = self.data.lock().unwrap();
            if data.closing {
                return Err("closed");
            }
            if data.requests.values().any(|old| {
                // A read has no authority over the next user action. The kernel
                // queues it and validates the frozen selection before acting.
                (old.source.scope == scope && (!old.refreshing() || request.refreshing()))
                    || (old.source.host.target.host.id == request.source.host.target.host.id
                        && old.operation.conflicts(&request.operation))
            }) {
                return Err("busy");
            }
            data.requests.insert(id, request.clone());
        }
        match self.port.tmux_submit(id, scope, action).await {
            Ok(Admission::Accepted) => Ok(request),
            status => {
                self.data.lock().unwrap().requests.remove(&id);
                Err(if status.is_err() { "closed" } else { "busy" })
            }
        }
    }
    pub async fn cancel(&self, request: &Request) {
        request.cancel.store(true, Ordering::Release);
        let task = *request.writing.lock().unwrap();
        if let Some(task) = task {
            let _ = self.port.tmux_cancel_approval(task).await;
        }
        // Once a write has its own authentication root, cancellation
        // withdraws this waiter only. The kernel still owns the receipt.
        let _ = self.port.tmux_retire(request.id, task.is_some()).await;
        self.data.lock().unwrap().requests.remove(&request.id);
    }
    pub async fn answer(&self, request: &Request) -> Result<Answer> {
        let result = self.port.tmux_result(request.id).await.ok().flatten();
        let _ = self.port.tmux_retire(request.id, false).await;
        let problem = request.source.state().and_then(|s| s.problem);
        {
            let mut data = self.data.lock().unwrap();
            data.requests.remove(&request.id);
            // Both a creation receipt and an unsuccessful write invalidate
            // the previous snapshot. Only schedule a read after the waiter
            // and the independent writer have both left the ledger.
            if request.writing()
                && !data.writes.contains_key(&request.id)
                && !data.closing
                && request.source.refresh_invalidated()
            {
                self.changed.send_modify(|v| *v = v.wrapping_add(1));
            }
        }
        let staged = request.staged.lock().unwrap().take();
        let valid = !request.cancelled()
            && self.get(&request.source.scope).is_some()
            && !request.source.changed();
        if let Some(link) = staged {
            if valid
                && matches!(&result,Some(TmuxOutcome::Session{connection_id:Some(id)}) if id==&link.scope.connection_id)
                && !link.changed()
            {
                return Ok(Answer::Staged(link));
            }
            self.close(&link).await;
        }
        if !valid {
            return Err(if request.cancelled() {
                "cancelled"
            } else {
                "conflict"
            });
        }
        match result {
            Some(TmuxOutcome::Success { value: true }) => Ok(Answer::Updated),
            Some(TmuxOutcome::Refreshed { .. })
                if matches!(request.operation, Operation::Refresh) =>
            {
                Ok(Answer::Refreshed)
            }
            Some(TmuxOutcome::Session {
                connection_id: Some(id),
            }) => {
                let selection = request.operation.selection().ok_or("stale")?;
                let link = self
                    .data
                    .lock()
                    .unwrap()
                    .links
                    .get(&id)
                    .cloned()
                    .ok_or("stale")?;
                if !link.matches(&selection.session) {
                    return Err("stale");
                }
                Ok(Answer::Reuse(link))
            }
            _ => Err(match problem {
                Some(TmuxProblem::NameExists) => "exists",
                Some(TmuxProblem::ResultUnknown) => "unknown",
                Some(TmuxProblem::ActionFailed) => "write",
                Some(TmuxProblem::OtherServer | TmuxProblem::TargetChanged) => "conflict",
                _ => "stale",
            }),
        }
    }
    pub async fn restart(&self, host: Host, old: &Link) -> Result<Arc<Link>> {
        if !old.enabled {
            return self.first(host).await;
        }
        if old.changed()
            || host.card["tmux"] != true
            || host.config.is_some()
            || host.target != old.host.target
        {
            return Err("conflict");
        }
        let saved = self
            .port
            .tmux_intent(old.scope.clone())
            .await
            .ok()
            .flatten()
            .ok_or("stale")?;
        let plain = old.plain.load(Ordering::Acquire);
        let intent = if old.pending() || plain {
            TmuxIntent::None
        } else {
            saved.for_reconnect()
        };
        if matches!(intent, TmuxIntent::Open { .. }) && old.server.get().is_none() {
            return Err("conflict");
        }
        let next = self
            .register(host, intent, old.server.get().cloned(), None, plain)
            .await?;
        if old.pending() && old.missing.load(Ordering::Acquire) {
            next.missing.store(true, Ordering::Release);
        }
        Ok(next)
    }
    /// Remembers the session of a link, and with `scroll` lets the wheel
    /// reach its history.
    pub async fn track(&self, link: &Link, scroll: bool) {
        if !link.attached() {
            return;
        }
        if scroll {
            link.scrolls.store(true, Ordering::Release);
        }
        let _ = self
            .port
            .tmux_fact(TmuxInput::Request {
                scope: link.scope.clone(),
                action: TmuxAction::Track { enabled: scroll },
            })
            .await;
    }

    async fn remember(&self, evidence: TmuxRemember) -> TmuxAnswer {
        let Some(link) = self.get(&evidence.step.scope) else {
            return TmuxAnswer::Failed;
        };
        let mut next = self.catalog.writes.lock().await;
        let edit = StoreEdit::TmuxRemember {
            step: evidence.step,
            captured: link.host.target.host.clone(),
            persistent: link.enabled,
            session: evidence.target.name,
        };
        let result = self
            .catalog
            .submit(&mut next, edit, &AtomicBool::new(false))
            .await;
        TmuxAnswer::Stored {
            failure: result.err().map(|e| match e {
                "read" => TmuxRememberFailure::Unreadable,
                "conflict" | "invalid" | "missing" => TmuxRememberFailure::Invalid,
                _ => TmuxRememberFailure::Io,
            }),
        }
    }
    async fn claim_route(
        &self,
        id: OperationId,
        source: &Link,
        cancel: &AtomicBool,
    ) -> Option<(u64, Option<HostKeys>, Host)> {
        for _ in 0..3 {
            if cancel.load(Ordering::Acquire) || source.changed() {
                break;
            }
            let guard = self.catalog.writes.lock().await;
            let host = match self.catalog.revalidate_locked(&guard, &source.host).await {
                Ok(h) => Host {
                    lineage: h.lineage,
                    ..source.host.clone()
                },
                _ => break,
            };
            let route = TmuxClaimRoute {
                target: TmuxRoute {
                    stamp: source.scope.target_stamp.clone(),
                    epoch: source.scope.network_epoch,
                },
                lineage: host.lineage,
            };
            match self.port.tmux_claim(id, Some(route)).await.ok()? {
                TmuxClaim::Stale => continue,
                TmuxClaim::Rejected => return None,
                TmuxClaim::Claimed { execution, server } => return Some((execution, server, host)),
            }
        }
        let _ = self.port.tmux_claim(id, None).await;
        None
    }
    pub(super) async fn execute(&self, task: TmuxTask, cancel: Arc<AtomicBool>) {
        let id = task.id;
        if cancel.load(Ordering::Acquire) {
            let _ = self.port.tmux_answer(id, None, TmuxAnswer::Failed).await;
            return;
        }
        let mut execution = None;
        let mut response = TmuxAnswer::Failed;
        match task.effect {
            TmuxEffect::RememberPrepare { evidence } => {
                if let Ok(TmuxClaim::Claimed { execution: seq, .. }) =
                    self.port.tmux_claim(id, None).await
                {
                    execution = Some(seq);
                    response = self.remember(evidence).await;
                }
            }
            TmuxEffect::Operate { step, plan } => {
                if self.write(id, &step.scope, &plan.mutation, &cancel).await {
                    return;
                }
            }
            TmuxEffect::Reuse { source, .. } => {
                if let Some(link) = self.get(&source)
                    && self.claim_route(id, &link, &cancel).await.is_some()
                {
                    return; // A successful reuse claim completes in the kernel.
                }
            }
            TmuxEffect::OpenSession {
                step,
                target,
                ticket,
                take_over: false,
                ssh_fallback,
            } => {
                let plan = self
                    .data
                    .lock()
                    .unwrap()
                    .requests
                    .values()
                    .find(|r| {
                        r.source.scope == step.scope && r.can_replace && r.operation.opens(&target)
                    })
                    .cloned();
                if let Some(plan) = plan
                    && !plan.cancelled()
                    && let Some((seq, server, mut host)) =
                        self.claim_route(id, &plan.source, &cancel).await
                {
                    execution = Some(seq);
                    if ssh_fallback {
                        host.card["sshFallback"] = true.into();
                    }
                    if server.is_some()
                        && !plan.cancelled()
                        && let Ok(staged) = self
                            .register(
                                host,
                                TmuxIntent::Open {
                                    target,
                                    take_over: false,
                                },
                                server,
                                Some(ticket),
                                false,
                            )
                            .await
                    {
                        let adopted = {
                            let data = self.data.lock().unwrap();
                            if data.requests.contains_key(&plan.id) && !plan.cancelled() {
                                *plan.staged.lock().unwrap() = Some(staged.clone());
                                true
                            } else {
                                false
                            }
                        };
                        if adopted {
                            response = TmuxAnswer::Opened {
                                connection_id: Some(staged.scope.connection_id.clone()),
                            };
                        } else {
                            self.close(&staged).await;
                        }
                    }
                } else {
                    let _ = self.port.tmux_claim(id, None).await;
                }
            }
            _ => (),
        }
        let _ = self.port.tmux_answer(id, execution, response).await;
    }
}
