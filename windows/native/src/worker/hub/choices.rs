// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! A view is a proposed landing place. Only the confirmed connection may
//! become active. A concurrent switch never changes the target of a request.
use super::*;
use moke_desktop::remote::sessions::{Answer as Outcome, Link, Operation, Request};
use moke_domain::{Destination, TmuxSessionRef};

pub(super) struct Pending {
    request: Arc<Request>,
    source: u64,
    landing: u64,
    original: Option<Arc<Link>>,
    target: Option<TmuxSessionRef>,
    flag: Arc<AtomicBool>,
    is_new: bool,
    management: Option<Arc<moke_desktop::remote::Login>>,
}

impl Pending {
    fn source_live(&self, hub: &Hub) -> bool {
        hub.index(self.source).is_some_and(|i| {
            let v = &hub.views[i];
            !v.removed
                && !self.request.source().changed()
                && (v.phase == "ready" || self.request.writing() && v.phase == "ended")
                && v.expires.is_none()
                && v.link
                    .as_ref()
                    .is_some_and(|l| Arc::ptr_eq(l, self.request.source()))
        })
    }
    fn candidate_live(&self, hub: &Hub) -> bool {
        if self.is_new {
            return hub.index(self.landing).is_none_or(|i| {
                let v = &hub.views[i];
                v.phase == "new" && v.opening.is_none() && !v.removed && v.expires.is_none()
            });
        }
        hub.index(self.landing).is_some_and(|i| {
            let v = &hub.views[i];
            !v.removed
                && v.expires.is_none()
                && v.opening.is_none()
                && self
                    .original
                    .as_ref()
                    .zip(v.link.as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
        })
    }
}
pub(super) struct Finished {
    id: u64,
    outcome: Result<Outcome>,
}

impl Hub {
    pub(super) fn management_login(
        &self,
        view: u64,
        attempt: u64,
    ) -> Option<&Arc<moke_desktop::remote::Login>> {
        self.choices
            .values()
            .filter(|c| {
                c.landing == view
                    && c.source_live(self)
                    && c.candidate_live(self)
                    && !c.request.cancelled()
            })
            .filter_map(|c| c.management.as_ref())
            .find(|a| a.attempt == attempt)
    }
    pub(super) fn provisional(&self, id: u64) -> bool {
        self.choices.values().any(|c| c.is_new && c.landing == id)
    }
    pub(super) async fn choose(&mut self, kernel: &Kernel, job: Job) -> Result<Option<Value>> {
        let view = job.view;
        let source = if matches!(job.op, Op::RemoteSelect | Op::RemoteCreate) {
            job.args["sourceView"].as_u64().ok_or("invalid")?
        } else {
            view
        };
        let i = self.index(source).ok_or("stale")?;
        let v = &self.views[i];
        let login = v.login.as_ref().ok_or("stale")?;
        let link = v
            .link
            .as_ref()
            .filter(|l| l.enabled)
            .ok_or("unsupported")?
            .clone();
        if v.phase != "ready"
            || v.expires.is_some()
            || v.opening.is_some()
            || job.args["attempt"] != login.attempt
            || link.changed()
        {
            return Err("stale");
        }
        if self.choices.values().any(|c| {
            (!c.request.refreshing() || job.op == Op::RemoteRefresh)
                && (c.source == source
                    || c.landing == view
                    || c.source == view
                    || c.landing == source)
        }) {
            return Err("busy");
        }
        if job.op == Op::RemoteShell {
            let generation = job.args["generation"].as_i64().ok_or("stale")?;
            let shell = v.shell.as_ref().ok_or("stale")?;
            link.choose_shell(&kernel.port, &shell.session, generation)
                .await?;
            let v = &mut self.views[i];
            v.stage = "ready";
            v.early.clear();
            v.preedit.clear();
            v.consumed.clear();
            v.status.changed = true;
            return Ok(Some(json!({"view":view})));
        }
        if self.views.iter().any(|other| {
            other
                .answered
                .as_ref()
                .is_some_and(|(id, l)| *id == source && Arc::ptr_eq(l, &link))
        }) {
            return Err("busy");
        }
        let mut fresh = false;
        let mut can_replace = false;
        let mut original = None;
        let stamp = job.args["generation"].as_i64().unwrap_or_default();
        let identity = job.args["token"].as_str();
        let operation = match job.op {
            Op::RemoteCreate | Op::RemoteRename => {
                if crate::preferences::test_home().is_none() {
                    return Err("unsupported");
                }
                let name = job.args["name"].as_str().ok_or("invalid")?;
                let token = if job.op == Op::RemoteRename {
                    Some(identity.ok_or("invalid")?)
                } else {
                    None
                };
                link.management(stamp, name, token)?
            }
            Op::RemoteSelect => {
                Operation::Select(link.selection(stamp, identity.ok_or("invalid")?)?)
            }
            Op::RemoteRefresh => Operation::Refresh,
            _ => return Err("unsupported"),
        };
        if matches!(operation, Operation::Select(_) | Operation::Create(_)) {
            let suggested = if matches!(operation, Operation::Create(_)) {
                v.remote_list["landing"].as_u64()
            } else {
                v.remote_list["items"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|row| row["token"].as_str() == identity))
                    .and_then(|row| row["landing"].as_u64())
            }
            .ok_or("stale")?;
            fresh = suggested == 0;
            let reuse_only = job
                .args
                .get("reuseOnly")
                .map_or(Some(false), Value::as_bool)
                .ok_or("invalid")?;
            let attempt = job.args.get("targetAttempt");
            if job.op == Op::RemoteCreate && attempt.and_then(Value::as_u64).is_none() {
                return Err("stale");
            }
            if fresh {
                if reuse_only || attempt.is_some_and(|n| n != 0) {
                    return Err("stale");
                }
                if view <= self.high {
                    return Err("already_open");
                }
                self.high = view;
                can_replace = true;
            } else {
                if suggested != view {
                    return Err("stale");
                }
                let to = &self.views[self.index(view).ok_or("stale")?];
                let prior = to.link.as_ref().ok_or("stale")?;
                if attempt.is_some_and(|n| to.login.as_ref().is_none_or(|l| n != l.attempt))
                    || reuse_only && (to.phase != "ready" || prior.pending())
                    || job.op == Op::RemoteCreate && !prior.pending()
                    || to.opening.is_some()
                    || to.expires.is_some()
                    || prior.changed()
                    || prior.host.target != link.host.target
                    || !prior.enabled
                {
                    return Err("stale");
                }
                can_replace =
                    !reuse_only && (prior.pending() || matches!(to.phase, "ended" | "failed"));
                original = Some(prior.clone());
            }
        } else {
            original = Some(link.clone());
        }
        self.serial += 1;
        let target = operation.selection().map(|s| s.session.clone());
        let management = if matches!(operation, Operation::Create(_) | Operation::Rename(..)) {
            let shared = self.shared.clone();
            let owner = if fresh {
                0
            } else {
                self.index(view)
                    .and_then(|i| self.views[i].login.as_ref())
                    .ok_or("stale")?
                    .attempt
            };
            let command = job.id;
            let auth = moke_desktop::remote::Login::new(
                kernel.port.clone(),
                link.host.clone(),
                self.serial,
                kernel.catalog.clone(),
                job.cancel.clone(),
                move |event, mut body| {
                    body["ownerAttempt"] = owner.into();
                    body["command"] = command.into();
                    shared.events.notify(
                        view,
                        if event == "ask" {
                            "manageAsk"
                        } else {
                            "manageDismiss"
                        },
                        body,
                    )
                },
            );
            kernel.register(auth.clone());
            Some(auth)
        } else {
            None
        };
        let request = match kernel
            .sessions
            .issue(
                self.serial,
                link,
                operation,
                can_replace,
                job.cancel.clone(),
            )
            .await
        {
            Ok(r) => r,
            Err(e) => {
                if let Some(auth) = management {
                    kernel.unregister(auth.attempt)
                }
                return Err(e);
            }
        };
        let manager = kernel.sessions.clone();
        let tx = self.finishes.clone();
        let id = job.id;
        self.choices.insert(
            id,
            Pending {
                request: request.clone(),
                source,
                landing: view,
                original,
                target,
                flag: job.cancel,
                is_new: fresh,
                management,
            },
        );
        tokio::spawn(async move {
            let outcome = manager.answer(&request).await;
            if let Err(e) = tx.send(Finished { id, outcome })
                && let Ok(Outcome::Staged(link)) = e.0.outcome
            {
                manager.close(&link).await;
            }
        });
        Ok(None)
    }

    pub(super) async fn cancel_choices(&mut self, kernel: &Kernel, all: bool) {
        let ids = self
            .choices
            .iter()
            .filter(|(_, c)| {
                all || c.request.cancelled() || !c.source_live(self) || !c.candidate_live(self)
            })
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in ids {
            let choice = self.choices.remove(&id).unwrap();
            kernel.sessions.cancel(&choice.request).await;
            if let Some(auth) = choice.management {
                kernel.unregister(auth.attempt)
            }
            self.shared
                .events
                .finish(id, Err(if all { "closed" } else { "cancelled" }));
            if choice.is_new {
                self.drop_provisional(choice.landing)
            }
        }
    }
    pub(super) fn drop_provisional(&mut self, id: u64) {
        if let Some(i) = self.index(id)
            && self.views[i].phase == "new"
        {
            self.views[i].removed = true;
            self.shared.retired.lock().unwrap().push(id);
        }
    }
    pub(super) async fn chosen(&mut self, kernel: &Kernel, finished: Finished) {
        let id = finished.id;
        let Some(choice) = self.choices.remove(&id) else {
            if let Ok(Outcome::Staged(link)) = finished.outcome {
                kernel.sessions.close(&link).await;
            }
            return;
        };
        if let Some(auth) = &choice.management {
            kernel.unregister(auth.attempt)
        }
        let valid = choice.source_live(self)
            && !choice.request.cancelled()
            && !choice.request.source().changed();
        let result = match finished.outcome {
            Ok(Outcome::Staged(link)) => {
                if valid
                    && choice.candidate_live(self)
                    && !link.changed()
                    && self.may_replace(&choice)
                {
                    let i = self.ensure(choice.landing);
                    let v = &mut self.views[i];
                    if !choice.is_new {
                        v.save_previous();
                        if let Some(old) = &mut v.previous
                            && old.phase == "ready"
                        {
                            old.phase = "ended";
                            old.stage = "disconnected";
                        }
                        v.close(kernel).await;
                    }
                    if choice.source != choice.landing
                        && choice.target.is_some()
                        && choice.request.source().pending()
                    {
                        v.answered = Some((choice.source, choice.request.source().clone()));
                    }
                    v.created_opening = choice.request.creating();
                    v.opening = Some((id, choice.flag));
                    self.begin_ssh(kernel, i, link.host.clone(), link).await;
                    return;
                }
                kernel.sessions.close(&link).await;
                Err("stale")
            }
            Ok(Outcome::Reuse(link)) if valid => self.reused(kernel, &choice, &link).await,
            Ok(Outcome::Refreshed | Outcome::Updated) if valid => Ok(choice.source),
            Err(code) => Err(code),
            _ => Err("stale"),
        };
        self.shared
            .events
            .complete(id, result.map(|view| Some(json!({"view":view}))));
        if choice.is_new {
            self.drop_provisional(choice.landing);
        }
        if let Ok(actual) = result
            && actual != choice.source
            && choice.target.is_some()
            && choice.request.source().pending()
        {
            self.retire_picker(kernel, choice.source, choice.request.source())
                .await;
        }
    }
    pub(super) async fn retire_picker(&mut self, kernel: &Kernel, view: u64, link: &Arc<Link>) {
        let Some(i) = self.index(view) else { return };
        let old = &mut self.views[i];
        if old.removed
            || old.expires.is_some()
            || old.opening.is_some()
            || old.stage != "selecting"
            || !link.pending()
            || old.link.as_ref().is_none_or(|l| !Arc::ptr_eq(l, link))
        {
            return;
        }
        old.close(kernel).await;
        old.removed = true;
        self.shared.retired.lock().unwrap().push(view);
        self.shared.events.notify(view, "exit", Value::Null);
    }
    fn may_replace(&self, c: &Pending) -> bool {
        if c.is_new {
            return true;
        }
        let Some(i) = self.index(c.landing) else {
            return false;
        };
        let v = &self.views[i];
        let Some(old) = &v.link else { return false };
        if old.changed() {
            return false;
        }
        if old.pending() {
            return v.stage == "selecting" || matches!(v.phase, "ended" | "failed");
        }
        if !matches!(v.phase, "ended" | "failed") {
            return false;
        }
        matches!(old.project(false,false).destination,Destination::Remote{key} if c.target.as_ref().is_some_and(|t|key==moke_desktop::remote::sessions::projection::key(t)))
    }
    async fn reused(&mut self, kernel: &Kernel, c: &Pending, link: &Link) -> Result<u64> {
        let v = self
            .views
            .iter_mut()
            .find(|v| {
                v.link.as_ref().is_some_and(|l| l.scope == link.scope)
                    && !v.removed
                    && v.phase == "ready"
                    && v.expires.is_none()
                    && v.opening.is_none()
            })
            .ok_or("stale")?;
        link.reuse(c.target.as_ref().ok_or("stale")?)?;
        v.stage = "ready";
        v.status.changed = true;
        kernel.sessions.track(link).await;
        Ok(v.id)
    }
}
