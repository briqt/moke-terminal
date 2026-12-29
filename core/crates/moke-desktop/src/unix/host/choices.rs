// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! A remote choice can need a management login while a second pane is
//! still interactive. A staged link is adopted only by its original target.
use super::*;
use crate::remote::{
    Login,
    sessions::{
        Answer, Link, Operation, Request,
        desktop::{self, Attachment},
    },
};
use moke_domain::{Destination, ListedSession, SessionListRow, TmuxSessionRef, tmux_catalog};
use tokio::time::Instant;

fn management_event(event: &'static str) -> &'static str {
    match event {
        "ask" => "manageAsk",
        "dismiss" => "manageDismiss",
        other => other,
    }
}

#[test]
fn management_keeps_independent_login_notices() {
    assert_eq!(management_event("ask"), "manageAsk");
    assert_eq!(management_event("dismiss"), "manageDismiss");
    assert_eq!(management_event("trustNotSaved"), "trustNotSaved");
}

pub(super) struct Choice {
    request: Arc<Request>,
    command: Command,
    source: u64,
    original: Option<u64>,
    target: Option<TmuxSessionRef>,
    login: Option<Arc<Login>>,
}

impl Choice {
    fn current(&self, panes: &HashMap<u64, Pane>) -> bool {
        let source = panes.get(&self.source);
        !self.request.cancelled()
            && !self.request.source().changed()
            && source.is_some_and(|p| {
                p.link()
                    .is_some_and(|l| Arc::ptr_eq(l, self.request.source()))
                    && (p.stage == Stage::Ready
                        || self.request.writing() && p.stage == Stage::Ended)
            })
            && self.original == panes.get(&self.command.view).map(|p| p.attempt)
    }
}

impl Pane {
    pub fn link(&self) -> Option<&Arc<Link>> {
        self.remote.as_ref().map(|r| &r.1)
    }
    pub fn selectable(&self) -> bool {
        self.stage == Stage::Ready
            && self.opening.is_none()
            && self.link().is_some_and(|l| l.enabled && !l.changed())
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn management(&self, view: u64, attempt: u64) -> Option<&Arc<Login>> {
        self.choices
            .values()
            .filter(|c| c.command.view == view && c.current(&self.panes))
            .filter_map(|c| c.login.as_ref())
            .find(|login| login.attempt == attempt)
    }

    pub(super) async fn choose(&mut self, c: Command) -> Result<Option<Value>> {
        let source = if matches!(c.op, Op::RemoteSelect | Op::RemoteCreate) {
            c.args["sourceView"].as_u64().ok_or("invalid")?
        } else {
            c.view
        };
        let p = self
            .panes
            .get(&source)
            .filter(|p| p.selectable() && c.args["attempt"] == p.attempt)
            .ok_or("stale")?;
        let link = p.link().ok_or("stale")?.clone();
        if self.choices.values().any(|other| {
            (!other.request.refreshing() || c.op == Op::RemoteRefresh)
                && [source, c.view]
                    .iter()
                    .any(|&v| v == other.source || v == other.command.view)
        }) {
            return Err("busy");
        }
        if c.op == Op::RemoteShell {
            link.choose_shell(
                &self.desktop.port,
                &p.session,
                c.args["generation"].as_i64().ok_or("invalid")?,
            )
            .await?;
            return Ok(Some(json!({"view":source})));
        }
        let operation = link.operation(c.op, &c.args)?;
        let mut replace = false;
        let mut original = Some(p.attempt);
        if matches!(operation, Operation::Select(_) | Operation::Create(_)) {
            let (suggested, reuse) = operation.landing(&p.list, &c.args)?;
            let expected = c.args["targetAttempt"].as_u64().ok_or("stale")?;
            if suggested == 0 {
                if reuse || expected != 0 || c.view <= self.high || c.view >= 1 << 62 {
                    return Err("stale");
                }
                self.high = c.view;
                replace = true;
                original = None;
            } else {
                let prior = self
                    .panes
                    .get(&suggested)
                    .filter(|p| p.view == c.view && p.attempt == expected && p.opening.is_none())
                    .ok_or("stale")?;
                let old = prior
                    .link()
                    .filter(|l| l.enabled && !l.changed() && l.host.target == link.host.target)
                    .ok_or("stale")?;
                if reuse && (prior.stage != Stage::Ready || old.pending())
                    || c.op == Op::RemoteCreate && !old.pending()
                {
                    return Err("stale");
                }
                replace = !reuse && (old.pending() || prior.stage.terminal());
                original = Some(prior.attempt);
            }
        }
        self.attempt += 1;
        let id = c.id;
        let view = c.view;
        let target = operation.selection().map(|s| s.session.clone());
        let login = if matches!(operation, Operation::Create(_) | Operation::Rename(..)) {
            let shared = self.shared.clone();
            let login = Login::new(
                self.desktop.port.clone(),
                link.host.clone(),
                self.attempt,
                self.desktop.catalog.clone(),
                c.cancel.clone(),
                move |event, mut body| {
                    body["ownerAttempt"] = original.unwrap_or_default().into();
                    body["command"] = id.into();
                    shared.events.notify(view, management_event(event), body)
                },
            );
            self.desktop.register(login.clone());
            Some(login)
        } else {
            None
        };
        let manager = self.desktop.sessions.clone();
        let request = match manager
            .issue(self.attempt, link, operation, replace, c.cancel.clone())
            .await
        {
            Ok(r) => r,
            Err(e) => {
                if let Some(l) = login {
                    self.desktop.unregister(l.attempt)
                }
                return Err(e);
            }
        };
        self.choices.insert(
            id,
            Choice {
                request: request.clone(),
                command: c,
                source,
                original,
                target,
                login,
            },
        );
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let outcome = manager.answer(&request).await;
            if let Err(e) = tx.send(Work::Chosen(id, outcome)).await
                && let Work::Chosen(_, Ok(Answer::Staged(l))) = e.0
            {
                manager.close(&l).await
            }
        });
        Ok(None)
    }

    pub(super) async fn cancel_choices(&mut self, all: bool) {
        let stale = self
            .choices
            .iter()
            .filter(|(_, c)| all || !c.current(&self.panes))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in stale {
            let c = self.choices.remove(&id).unwrap();
            self.desktop.sessions.cancel(&c.request).await;
            if let Some(login) = c.login {
                self.desktop.unregister(login.attempt)
            }
            self.shared
                .events
                .finish(id, Err(if all { "closed" } else { "cancelled" }));
            if c.original.is_none() {
                self.shared
                    .events
                    .notify(c.command.view, "exit", Value::Null);
            }
        }
    }

    pub(super) async fn chosen(&mut self, id: u64, result: Result<Answer>) {
        let Some(c) = self.choices.remove(&id) else {
            if let Ok(Answer::Staged(l)) = result {
                self.desktop.sessions.close(&l).await
            }
            return;
        };
        if let Some(login) = &c.login {
            self.desktop.unregister(login.attempt)
        }
        let view = c.command.view;
        let valid = c.current(&self.panes);
        let reply = match result {
            Ok(Answer::Staged(link)) => {
                let compatible = self.panes.get(&view).is_none_or(|pane| {
                    let Some(old) = pane.link() else { return false };
                    if pane.opening.is_some() || old.changed() {
                        return false;
                    }
                    if old.pending() {
                        return true;
                    }
                    if !pane.stage.terminal() {
                        return false;
                    }
                    let Destination::Remote { key } = old.project(false, false).destination else {
                        return false;
                    };
                    c.target
                        .as_ref()
                        .is_some_and(|t| key == crate::remote::sessions::projection::key(t))
                });
                if valid && compatible && !link.changed() {
                    self.attempt += 1;
                    match Pane::open(self, &c.command, None, None, Some(link.clone())).await {
                        Ok(mut pane) => {
                            if c.source != view
                                && c.target.is_some()
                                && c.request.source().pending()
                            {
                                pane.picker = Some((c.source, c.request.source().clone()));
                            }
                            self.install(pane).await;
                            return;
                        }
                        Err(e) => {
                            self.desktop.sessions.close(&link).await;
                            Err(e)
                        }
                    }
                } else {
                    self.desktop.sessions.close(&link).await;
                    Err("stale")
                }
            }
            Ok(Answer::Reuse(link)) if valid => {
                let reuse = self
                    .panes
                    .values()
                    .find(|p| p.selectable() && p.link().is_some_and(|l| Arc::ptr_eq(l, &link)))
                    .map(|p| p.view);
                match (reuse, c.target.as_ref()) {
                    (Some(actual), Some(t)) if link.reuse(t).is_ok() => {
                        self.desktop
                            .sessions
                            .track(&link, self.options.data["tmuxScroll"] == true)
                            .await;
                        Ok(actual)
                    }
                    _ => Err("stale"),
                }
            }
            Ok(Answer::Refreshed | Answer::Updated) if valid => Ok(c.source),
            Err(code) => Err(code),
            _ => Err("stale"),
        };
        self.shared
            .events
            .complete(id, reply.map(|view| Some(json!({"view":view}))));
        if c.original.is_none() {
            self.shared.events.notify(view, "exit", Value::Null)
        }
        if reply.is_ok_and(|actual| actual != c.source) && c.target.is_some() {
            self.retire_picker(c.source, c.request.source()).await;
        }
    }

    async fn retire_picker(&mut self, view: u64, link: &Arc<Link>) {
        if self.panes.get(&view).is_some_and(|p| {
            p.selectable() && link.pending() && p.link().is_some_and(|l| Arc::ptr_eq(l, link))
        }) {
            let _ = self.remove(view, "closed").await;
        }
    }

    pub(super) async fn sync_remote(&mut self) {
        self.cancel_choices(false).await;
        let mut views = self.panes.keys().copied().collect::<Vec<_>>();
        views.sort_unstable();
        let mut projections = Vec::new();
        let mut all = Vec::new();
        let mut ids = Vec::new();
        let mut remote = Vec::new();
        let mut completed = Vec::new();
        let mut retire = Vec::new();
        let directory = self.desktop.catalog.directory().borrow().clone();
        for id in views {
            let p = self.panes.get_mut(&id).unwrap();
            let Some(link) = p.link().cloned() else {
                continue;
            };
            ids.push(link.scope.connection_id.clone());
            if !link.enabled {
                continue;
            }
            let sample = link.pane_sample();
            if p.context.sample != sample {
                let mut context = p.context;
                context.sample = sample;
                if p.session
                    .turn(move |d| d.context(context, context.epoch as u64))
                    .await
                    .is_ok_and(|r| r.is_ok())
                {
                    p.context = context;
                }
            }
            let attaching = p.stage == Stage::Ready && link.ready_stage() == "opening";
            link.visibility(
                &self.desktop.port,
                p.context.visible || attaching,
                link.pending(),
            )
            .await;
            let mut refresh = link.take_refresh();
            if p.stage == Stage::Ready && p.opening.is_some() {
                link.remember_server(&p.session).await;
                let state = if attaching {
                    link.attachment()
                } else {
                    Ok(true)
                };
                let state = if state == Ok(false) {
                    let now = Instant::now();
                    p.wait
                        .get_or_insert_with(|| Attachment::new(now))
                        .due(now)
                        .map(|read| {
                            refresh |= read;
                            false
                        })
                } else {
                    state
                };
                if state != Ok(false) {
                    p.wait = None;
                    let (command, _) = p.opening.take().unwrap();
                    if let Err(code) = state {
                        p.stage = Stage::Failed;
                        p.session.stop();
                        completed.push((id, command, Err(code)));
                    } else {
                        self.desktop
                            .sessions
                            .track(&link, self.options.data["tmuxScroll"] == true)
                            .await;
                        completed.push((id, command, Ok(Some(json!({"view":id})))));
                        if link.ready_stage() == "ready"
                            && let Some(old) = p.picker.take()
                        {
                            retire.push(old)
                        }
                    }
                }
            }
            if refresh && p.stage == Stage::Ready && !link.changed() {
                self.attempt += 1;
                self.desktop
                    .sessions
                    .refresh_open(self.attempt, link.clone())
                    .await;
            }
            let projection = link.project(!p.stage.terminal(), p.stage == Stage::Ready);
            let target = &link.host.target;
            let (label, _) = directory.group(&target.host);
            let name = label
                .filter(|s| !s.is_empty())
                .unwrap_or(&target.host.endpoint.address);
            all.push(ListedSession {
                host: target.host.id.clone(),
                row: SessionListRow {
                    display_name: name.to_owned(),
                    group: String::new(),
                    target_key: link.scope.target_stamp.clone(),
                    path: None,
                    directory_key: None,
                    directory_label: None,
                    started_at: id as i64,
                    last_activity_at: 0,
                },
                epoch: 0,
                changed: directory.changed(&link.host) || projection.connection.target_changed,
                destination: projection.destination.clone(),
                catalog: Some(tmux_catalog(&projection.connection)),
            });
            remote.push(id);
            projections.push(Some(projection));
        }
        self.desktop.sessions.order(ids).await;
        let lists = desktop::lists(&remote, &all, &projections, self.active.view, true);
        for ((id, list), projection) in remote.into_iter().zip(lists).zip(projections) {
            let p = self.panes.get_mut(&id).unwrap();
            let projection = projection.unwrap();
            p.destination = match projection.destination {
                Destination::Undecided => "pending",
                Destination::Shell => "shell",
                Destination::Remote { .. } => "remote",
            };
            if p.remote_name != projection.name {
                p.remote_name = projection.name;
                p.row.dirty = true;
            }
            let state = p.link().and_then(|l| l.state());
            p.row.tmux(
                state
                    .as_ref()
                    .filter(|_| projection.connection.verified)
                    .and_then(|s| s.pane.as_ref())
                    .map(|sample| &sample.pane),
            );
            p.list = list;
            p.publish(&self.shared.events);
        }
        for (id, command, result) in completed {
            self.shared.events.complete_open(id, command, result);
        }
        for (view, link) in retire {
            self.retire_picker(view, &link).await;
        }
    }
}
