// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::remote::{
    Host, Login,
    sessions::{Link, projection::state_name},
};
use moke_domain::{
    Destination as Choice, ListedSession, ListingState, SessionGrouping, SessionListRow,
    SessionSort, session_list, tmux_catalog,
};

pub(super) struct Start {
    view: u64,
    id: u64,
    result: Result<Host>,
}

impl Hub {
    pub(super) fn request(&mut self, kernel: &Kernel, mut job: Job) -> Result<Option<Value>> {
        let catalog = kernel.catalog.clone();
        match job.op {
            Op::ClearFingerprint => {
                let login = self
                    .index(job.view)
                    .map(|i| &self.views[i])
                    .filter(|v| {
                        v.phase == "failed"
                            && v.reason == "changed"
                            && v.expires.is_none()
                            && v.opening.is_none()
                    })
                    .and_then(|v| v.login.clone())
                    .ok_or("stale")?;
                let shared = self.shared.clone();
                tokio::spawn(async move {
                    let result = login.clear_rejected(&job.args, &job.cancel).await;
                    shared.events.finish(job.id, result);
                });
            }
            Op::Hosts | Op::SaveHost | Op::DeleteHost | Op::Keys | Op::CopyPublicKey | Op::DeleteKey
            | Op::ImportPreview | Op::Import | Op::UseKey => {
                let shared = self.shared.clone();
                tokio::spawn(async move {
                    let result = match job.op {
                        Op::CopyPublicKey => copy_public_key(&catalog, &job.args, job.cancel).await,
                        Op::Hosts => recent::list(&catalog).await,
                        Op::SaveHost | Op::DeleteHost | Op::Keys | Op::DeleteKey => {
                            catalog.command(job.op, &job.args, &job.cancel).await
                        }
                        Op::ImportPreview => catalog.preview_import(&job.args).await,
                        Op::Import => catalog.import(&job.args, &job.cancel).await,
                        Op::UseKey => catalog
                            .use_key(&job.args, &job.cancel)
                            .await
                            .map(|_| json!({})),
                        _ => unreachable!(),
                    };
                    shared.events.complete(job.id, result.map(Some));
                });
            }
            Op::Open | Op::Restart => {
                let view = job.view;
                let id = job.id;
                let fallback = job.args["useSsh"] == true;
                let (i, reference) = if job.op == Op::Open {
                    if fallback {
                        return Err("invalid");
                    }
                    if view <= self.high {
                        return Err("already_open");
                    }
                    self.high = view;
                    let i = self.ensure(view);
                    let v = self.views.remove(i);
                    let at = job.args["after"]
                        .as_u64()
                        .and_then(|a| self.index(a))
                        .map_or(self.views.len(), |i| i + 1);
                    self.views.insert(at, v);
                    (at, job.args["host"].take())
                } else {
                    let i = self.index(view).ok_or("missing")?;
                    let v = &mut self.views[i];
                    if v.expires.is_some()
                        || v.opening.is_some()
                        || !matches!(v.phase, "ended" | "failed")
                    {
                        return Err("busy");
                    }
                    if fallback
                        && (!matches!(v.reason, "moshMissing" | "moshNoReply")
                            || !v.login.as_ref().is_some_and(|l| {
                                l.host.uses_mosh() && job.args["attempt"] == l.attempt
                            }))
                    {
                        return Err("stale");
                    }
                    v.save_previous();
                    (i, v.item.clone())
                };
                let v = &mut self.views[i];
                v.item = reference.clone();
                v.opening = Some((id, job.cancel));
                v.early.clear();
                let tx = self.starts.clone();
                let restored = v.deferred_host().cloned();
                let previous = v
                    .previous
                    .as_ref()
                    .and_then(|p| p.link.as_ref())
                    .map(|l| l.host.clone());
                let networks = kernel.networks.clone();
                tokio::spawn(async move {
                    let result = if let (None, Some(remote)) = (&previous, restored) {
                        remote.resolve(&catalog).await
                    } else if let (None, Some(target)) = (&previous, reference.get("default")) {
                        catalog.resolve_default(target).await
                    } else {
                        catalog.opening(&reference, previous.as_ref()).await.map(|mut next| {
                            if previous.is_some() && fallback {
                                next.card["sshFallback"] = true.into();
                            }
                            next
                        })
                    };
                    let result = match result {
                        Ok(resolved) => networks
                            .check_host(&resolved.target)
                            .await
                            .map(|()| resolved),
                        Err(code) => Err(code),
                    };
                    let _ = tx.send(Start { view, id, result });
                });
            }
            _ => unreachable!(),
        }
        Ok(None)
    }

    pub(super) async fn start_ssh(&mut self, kernel: &Kernel, start: Start) {
        let Some(i) = self.index(start.view) else {
            return;
        };
        let v = &self.views[i];
        let Some((id, flag)) = &v.opening else { return };
        if *id != start.id || flag.load(Ordering::Acquire) {
            return;
        }
        if v.previous.is_none()
            && let Ok(host) = &start.result
            && host.card["tmux"] == true
            && let Some(existing) = self.views.iter().find(|other| {
                other.id != start.view
                    && !other.removed
                    && other.expires.is_none()
                    && other
                        .link
                        .as_ref()
                        .is_some_and(|l| l.pending() && !l.changed() && l.host.same_route(host))
            })
        {
            let actual = existing.id;
            self.views[i].opening = None;
            self.views[i].removed = true;
            self.shared.retired().push(start.view);
            self.shared
                .events
                .complete(start.id, Ok(Some(json!({"view":actual}))));
            self.shared.events.notify(start.view, "exit", Value::Null);
            return;
        }
        let v = &mut self.views[i];
        let resolved = match start.result {
            Ok(host) => {
                let previous = v.previous.as_ref().and_then(|p| p.link.as_deref());
                let link = if let (None, Some(remote)) = (previous, v.deferred_host()) {
                    kernel.sessions.restore(host.clone(), remote).await
                } else {
                    kernel.sessions.open_link(host.clone(), previous).await
                };
                link.map(|l| (host, l))
            }
            Err(e) => Err(e),
        };
        let (host, link) = match resolved {
            Ok(pair) => pair,
            Err(code) => {
                if v.restore_previous() || v.item.get("default").is_some() {
                    v.stage = "disconnected";
                    v.phase = "failed";
                    v.reason = code;
                } else {
                    v.removed = true;
                    self.shared.retired().push(v.id);
                    self.shared.events.notify(v.id, "exit", Value::Null);
                }
                v.finish_open(Err(code));
                return;
            }
        };
        self.begin_ssh(kernel, i, host, link).await;
    }
    pub(super) async fn begin_ssh(
        &mut self,
        kernel: &Kernel,
        i: usize,
        host: Host,
        link: Arc<Link>,
    ) {
        let v = &mut self.views[i];
        let flag = v.opening.as_ref().unwrap().1.clone();
        self.serial += 1;
        let shared = self.shared.clone();
        let view = v.id;
        let login = Login::new(
            kernel.port.clone(),
            host,
            self.serial,
            kernel.catalog.clone(),
            flag.clone(),
            move |event, body| shared.events.notify(view, event, body),
        );
        if login.host.uses_mosh() {
            self.serial += 1; // The guard is admitted together with this login.
        }
        let default = v.item.get("default").cloned();
        v.item = login.host.card.clone();
        if let Some(target) = default {
            v.item["default"] = target;
        }
        if v.restore.is_some()
            && let Some(fields) = v.item.as_object_mut()
        {
            fields.remove("startupCommand");
        }
        if v.item["name"] == "" {
            v.item["name"] = v.item["address"].clone()
        }
        v.rollback_from = None;
        kernel.sessions.adopt(&link);
        v.login = Some(login.clone());
        v.link = Some(link.clone());
        v.stage = "connecting";
        v.phase = "starting";
        v.reason = "";
        v.status = Default::default();
        v.status.changed = true;
        v.last = Value::Null;
        v.select(false);
        v.title.clear();
        v.preedit.clear();
        v.early.clear();
        v.mouse = 0;
        v.motion.cancel_click();
        v.typed = false;
        v.cropped = 0;
        let size = if v.size.visible() {
            v.size.grid()
        } else {
            moke_vt::Size {
                cols: 80,
                rows: 24,
                cell_width: 8,
                cell_height: 18,
            }
        };
        self.publish();
        let v = &mut self.views[i];
        match Shell::connect(kernel, login, &link, size).await {
            Ok(mut shell) => {
                let _ = shell.visibility(v.shows_terminal()).await;
                v.updates = Some(Box::pin(session::next(Some(&shell))));
                v.shell = Some(shell);
            }
            Err(e) => {
                kernel.sessions.rejected(&link).await;
                v.phase = "failed";
                v.stage = "disconnected";
                let known = moke_desktop::message::text(e, false).is_some();
                v.reason = if known { e } else { "connect" };
                v.finish_open(Err(v.reason))
            }
        }
    }

    pub(super) fn publish_groups(&mut self) {
        let mut views = vec![];
        let mut projections = vec![];
        let mut all = vec![];
        let mut titles = Vec::new();
        for v in self
            .views
            .iter_mut()
            .filter(|v| v.id != PREVIEW && v.phase != "new" && v.expires.is_none() && !v.removed)
        {
            let (host, name, target_key, changed) = match &v.login {
                Some(login) => {
                    let target = &login.host.target;
                    let (label, _) = self.directory.group(&target.host);
                    let changed = self.directory.changed(&login.host);
                    let name = label
                        .or_else(|| v.item["name"].as_str())
                        .unwrap_or_default();
                    let key = if login.host.config.is_some() {
                        login.host.card["route"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned()
                    } else {
                        moke_domain::tmux_target_stamp(
                            &target.host,
                            target.jump.as_ref(),
                            target.network.as_ref(),
                        )
                    };
                    (target.host.id.clone(), name.to_owned(), key, changed)
                }
                None if v.item.get("default").is_some() => (
                    v.item["id"].as_str().unwrap_or_default().to_owned(),
                    v.item["name"].as_str().unwrap_or_default().to_owned(),
                    String::new(),
                    true,
                ),
                None if v.deferred_host().is_some() => {
                    let h = v.deferred_host().unwrap();
                    let label = v.item["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| v.item["address"].as_str())
                        .unwrap_or("SSH");
                    (h.id.clone(), label.to_owned(), String::new(), true)
                }
                None => Default::default(),
            };
            let projection = v.link.as_ref().filter(|l| l.enabled).map(|link| {
                link.project(!matches!(v.phase, "ended" | "failed"), v.phase == "ready")
            });
            let destination = projection
                .as_ref()
                .map_or(Choice::Shell, |p| p.destination.clone());
            let catalog = projection.as_ref().map(|p| tmux_catalog(&p.connection));
            let changed = changed
                || projection
                    .as_ref()
                    .is_some_and(|p| p.connection.target_changed);
            projections.push(projection);
            views.push(v.id);
            all.push(ListedSession {
                host,
                row: SessionListRow {
                    display_name: name,
                    group: String::new(),
                    target_key,
                    path: None,
                    directory_key: None,
                    directory_label: None,
                    started_at: v.id as i64,
                    last_activity_at: 0,
                },
                epoch: v.login.as_ref().map_or(0, |login| login.host.epoch as i64),
                changed,
                destination,
                catalog,
            });
        }
        let groups = session_list(
            &all,
            SessionGrouping::Host,
            SessionSort::Manual,
            &[],
            &self.group_order,
        );
        let mut lists = moke_desktop::remote::sessions::desktop::lists(
            &views,
            &all,
            &projections,
            self.active,
            self.remote_management,
        );
        for (n, id) in views.iter().enumerate() {
            let i = self.index(*id).unwrap();
            let v = &mut self.views[i];
            if let Some(p) = &projections[n] {
                v.remote_name.clone_from(&p.name);
                v.find.tmux = matches!(p.destination, Choice::Remote { .. });
                v.destination = match &p.destination {
                    Choice::Undecided => "pending",
                    Choice::Shell => "shell",
                    Choice::Remote { .. } => "remote",
                };
                v.remote_list = lists[n].take();
            } else {
                v.remote_name.clear();
            }
            let pane = projections[n].as_ref().and_then(|p| p.pane.as_ref());
            let label = v.row_text(pane);
            let key = &all[n].row.target_key;
            let target = if key.is_empty() {
                v.item["id"].as_str().unwrap_or_default()
            } else {
                key
            };
            titles.push((v.id, target.to_owned(), label));
        }
        self.marks.apply(&mut titles);
        for (id, _, text) in titles {
            let i = self.index(id).unwrap();
            self.views[i].publish(text);
        }
        self.group_order = groups.list.sections.iter().map(|g| g.key.clone()).collect();
        let mut sections:Vec<_>=groups.list.sections.into_iter().map(|g|json!({"host":g.key,"name":g.label,"views":g.rows.into_iter().map(|i|views[i as usize]).collect::<Vec<_>>() })).collect();
        for line in groups.remotes {
            if let Some(section) = line.section {
                let index = line.source.unwrap_or(line.anchor) as usize;
                let v = &self.views[self.index(views[index]).unwrap()];
                sections[section as usize]["remote"] = json!({"view":v.id,
                    "attempt":v.login.as_ref().map(|l|l.attempt),"generation":v.remote_list["generation"],
                    "state":state_name(line.state),"count":if line.state==ListingState::Known{Some(line.others.len())}else{None}});
            }
        }
        if self.sections != sections {
            self.sections = sections.clone();
            self.shared
                .events
                .notify(0, "sections", Value::Array(sections));
        }
    }
}
