// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::{
    remote::{Host, Login, Retry, sessions::Link, upload::Report},
    session::list::Member,
};
use moke_domain::Destination as Choice;

pub(super) struct Start {
    view: u64,
    id: u64,
    result: Result<Host>,
    retry: Retry,
}

impl Hub {
    pub(super) async fn request(&mut self, kernel: &Kernel, mut job: Job) -> Result<Option<Value>> {
        let catalog = kernel.catalog.clone();
        match job.op {
            Op::ClearFingerprint => {
                let login = self
                    .index(job.view)
                    .map(|i| &self.views[i])
                    .filter(|v| {
                        v.login
                            .as_ref()
                            .is_some_and(|login| login.change().is_some())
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
            Op::Hosts
            | Op::SaveHost
            | Op::DuplicateHost
            | Op::DeleteHost
            | Op::Keys
            | Op::CopyPublicKey
            | Op::DeleteKey
            | Op::ImportPreview
            | Op::Import
            | Op::UseKey => {
                let shared = self.shared.clone();
                tokio::spawn(async move {
                    let result = match job.op {
                        Op::CopyPublicKey => copy_public_key(&catalog, &job.args, job.cancel).await,
                        Op::Hosts => recent::list(&catalog).await,
                        op => catalog.command(op, &job.args, &job.cancel).await,
                    };
                    shared.events.complete(job.id, result.map(Some));
                });
            }
            Op::Open | Op::Restart => {
                let view = job.view;
                let id = job.id;
                let mut retry = Retry::Usual;
                let (i, reference) = if job.op == Op::Open {
                    if job.args["useSsh"] == true || job.args["useShell"] == true {
                        return Err("invalid");
                    }
                    if view <= self.high {
                        return Err("already_open");
                    }
                    let i = if job.args.get("split").is_some() {
                        let Some(i) = self.admit(&job)? else {
                            return Ok(None);
                        };
                        i
                    } else {
                        self.high = view;
                        let i = self.ensure(view);
                        self.views[i].after = job.args["after"].as_u64();
                        i
                    };
                    (i, job.args["host"].take())
                } else {
                    let i = self.index(view).ok_or("missing")?;
                    let v = &mut self.views[i];
                    let disconnected = v.expires.is_none()
                        && v.opening.is_none()
                        && matches!(v.phase, "ended" | "failed");
                    let reference = if job.args.get("host").is_some() {
                        let login = v.login.as_ref().ok_or("invalid")?;
                        retry = Retry::edited(
                            &job.args,
                            &login.host.card,
                            login.attempt,
                            disconnected,
                        )?;
                        job.args["host"].take()
                    } else {
                        if !disconnected {
                            return Err("busy");
                        }
                        retry = Retry::requested(
                            &job.args,
                            v.login.as_deref(),
                            v.link.as_deref(),
                            v.reason,
                        )?;
                        v.item.clone()
                    };
                    v.save_previous();
                    (i, reference)
                };
                let v = &mut self.views[i];
                v.item = reference.clone();
                v.opening = Some((id, job.cancel));
                v.finish_input(End::Stop("cancelled")).await;
                let tx = self.starts.clone();
                let restored = v.deferred_host().cloned();
                let previous = v
                    .previous
                    .as_ref()
                    .and_then(|p| p.link.as_ref())
                    .map(|l| l.host.clone());
                let networks = kernel.networks.clone();
                tokio::spawn(async move {
                    let result = if previous.is_some() || retry == Retry::Edited {
                        catalog.opening(&reference, previous.as_ref(), retry).await
                    } else if let Some(remote) = restored {
                        remote.resolve(&catalog).await
                    } else if let Some(target) = reference.get("default") {
                        catalog.resolve_default(target).await
                    } else {
                        catalog.opening(&reference, None, retry).await
                    };
                    let result = match result {
                        Ok(resolved) => networks
                            .prepare_host(&resolved.target, super::network::options)
                            .await
                            .map(|()| resolved),
                        Err(code) => Err(code),
                    };
                    let _ = tx.send(Start {
                        view,
                        id,
                        result,
                        retry,
                    });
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
        // A revocation can reach the window before the lookup returns,
        // while this view has no login for the eviction pass to see.
        let result = match start.result {
            Ok(host) if kernel.networks.revoked(&host) => Err("ROUTE_CHANGED"),
            other => other,
        };
        if v.previous.is_none()
            && let Ok(host) = &result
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
            self.redirect(start.view, actual);
            self.shared
                .events
                .complete(start.id, Ok(Some(json!({"view":actual}))));
            self.depart(i);
            return;
        }
        let v = &mut self.views[i];
        let resolved = match result {
            Ok(host) => {
                let old = v.previous.as_ref().and_then(|p| p.link.as_deref());
                let link = if start.retry != Retry::Edited
                    && old.is_none()
                    && let Some(remote) = v.deferred_host()
                {
                    kernel.sessions.restore(host.clone(), remote).await
                } else {
                    kernel.sessions.open_retry(host.clone(), old, start.retry).await
                };
                link.map(|l| (host, l))
            }
            Err(e) => Err(e),
        };
        let (host, link) = match resolved {
            Ok(pair) => pair,
            Err(code) => {
                let keep = v.restore_previous() || v.item.get("default").is_some();
                let after = v.after.take();
                if keep && self.place_remote(i, after).is_ok() {
                    let v = &mut self.views[i];
                    if let Some(login) = &v.login {
                        login.forget();
                    }
                    v.stage = "disconnected";
                    v.phase = "failed";
                    v.reason = code;
                } else {
                    self.depart(i);
                }
                self.views[i].finish_open(Err(code));
                return;
            }
        };
        let after = self.views[i].after.take();
        if let Err(code) = self.place_remote(i, after) {
            kernel.sessions.close(&link).await;
            self.depart(i);
            self.views[i].finish_open(Err(code));
            return;
        }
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
        // Paths on one server mean nothing on another.
        let to = &login.host.target;
        let from = v.login.as_ref().map(|old| &old.host.target);
        if from.is_some_and(|from| !moke_domain::same_connection_target(from, to))
            && let Some(uploads) = v.uploads.take()
        {
            uploads.stop();
        }
        kernel.sessions.adopt(&link);
        v.login = Some(login.clone());
        v.link = Some(link.clone());
        if !login.host.target.host.telnet {
            v.uploads.get_or_insert_with(|| {
                let shared = self.shared.clone();
                let destination = moke_desktop::remote::upload::destination(&to.host.endpoint);
                Uploads::for_target(
                    kernel,
                    &kernel.catalog,
                    to,
                    Arc::new(move |report| match report {
                        Report::State(mut state) => {
                            if state["state"] == "asking" {
                                state["destination"] = destination.as_str().into();
                            }
                            shared.events.notify(view, "upload", state)
                        }
                        Report::Refused(code) => {
                            let code = json!(format!("upload.{code}"));
                            shared.events.notify(view, "error", code)
                        }
                    }),
                )
            });
        }
        v.stage = "connecting";
        v.phase = "starting";
        v.reason = "";
        v.look = Default::default();
        v.status.restart();
        v.status.changed = true;
        v.last = Value::Null;
        v.select(false);
        v.preedit.clear();
        v.finish_input(End::Stop("cancelled")).await;
        v.mouse = 0;
        v.motion.cancel_buttons();
        v.typed = false;
        v.cropped = 0;
        let size = v.launch_grid();
        self.publish();
        let v = &mut self.views[i];
        match Shell::connect(kernel, login, &link, size, &v.colors.table).await {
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

    fn member(&self, v: &View) -> Member {
        let alone = Member {
            view: v.id,
            ..Default::default()
        };
        let named = |id: &str| self.directory.label(id).or_else(|| self.sections.name(id));
        let Some(login) = &v.login else {
            // Its host was not looked up yet.
            let (host, name) = if v.item.get("default").is_some()
                || v.item.get("source").is_some() && v.restore.is_none()
            {
                let field = |key: &str| v.item[key].as_str().unwrap_or_default();
                (field("id"), field("name"))
            } else if let Some(host) = v.deferred_host() {
                let saved = v.item["name"].as_str().filter(|s| !s.is_empty());
                let label = saved.or_else(|| v.item["address"].as_str());
                (host.id.as_str(), label.unwrap_or("SSH"))
            } else {
                return alone;
            };
            return Member {
                host: host.to_owned(),
                name: named(host).unwrap_or(name).to_owned(),
                changed: true,
                ..alone
            };
        };
        let target = &login.host.target;
        let name = named(&target.host.id).or_else(|| v.item["name"].as_str());
        let known = |link: &Arc<Link>| {
            let ended = matches!(v.phase, "ended" | "failed");
            link.project(!ended, v.phase == "ready")
        };
        Member {
            host: target.host.id.clone(),
            name: name.unwrap_or_default().to_owned(),
            target: if login.host.config.is_some() {
                let route = login.host.card["route"].as_str();
                route.unwrap_or_default().to_owned()
            } else {
                let (jump, network) = (target.jump.as_ref(), target.network.as_ref());
                moke_domain::tmux_target_stamp(&target.host, jump, network)
            },
            epoch: login.host.epoch as i64,
            changed: self.directory.changed(&login.host),
            attempt: Some(login.attempt),
            projection: v.link.as_ref().filter(|l| l.enabled).map(known),
            ..alone
        }
    }

    pub(super) fn publish_groups(&mut self) {
        let listed = || {
            self.views
                .iter()
                .filter(|v| v.id != PREVIEW && v.phase != "new" && !v.removed)
        };
        let live = listed()
            .filter(|v| v.expires.is_none())
            .map(|v| v.id)
            .collect();
        let members: Vec<_> = layout::ordered_views(&self.workspace.tree, live)
            .into_iter()
            .map(|id| self.member(&self.views[self.index(id).unwrap()]))
            .collect();
        let hidden: Vec<_> = listed()
            .filter(|v| v.expires.is_some())
            .map(|v| self.member(v))
            .collect();
        let w = &mut self.workspace;
        #[cfg(test)]
        {
            use std::collections::BTreeSet;
            let ids = |rows: &[Member]| rows.iter().map(|r| r.view).collect::<BTreeSet<_>>();
            let tree: Vec<_> = w.tree.tabs().iter().flat_map(|t| t.panes()).collect();
            assert_eq!(tree.len(), members.len());
            assert_eq!(tree.into_iter().collect::<BTreeSet<_>>(), ids(&members));
            assert_eq!(w.tree.hidden().collect::<BTreeSet<_>>(), ids(&hidden));
        }
        let Ok((lists, sections)) = layout::arrange(
            &mut w.tree,
            &mut w.selected,
            &mut self.sections,
            &members,
            self.current,
            self.remote_management,
        ) else {
            debug_assert!(false, "inconsistent tab membership");
            return;
        };
        if self.high != 0 || w.writer.is_some() {
            self.shared.events.send_tabs(&w.tree, &mut w.delivered);
        }
        let mut rows = Vec::new();
        let visible = members.iter().zip(lists);
        for (member, list) in visible.chain(hidden.iter().map(|m| (m, Value::Null))) {
            let i = self.index(member.view).unwrap();
            let v = &mut self.views[i];
            let mut pane = None;
            v.remote_name.clear();
            if let Some(p) = &member.projection {
                v.remote_name.clone_from(&p.name);
                v.find.tmux = matches!(p.destination, Choice::Remote { .. });
                v.destination = match &p.destination {
                    Choice::Undecided => "pending",
                    Choice::Shell => "shell",
                    Choice::Remote { .. } => "remote",
                };
                v.remote_list = list;
                pane = p.pane.as_ref();
            } else if let Some(tab) = &v.restore {
                v.remote_name.push_str(tab.session_name());
            }
            // Keep the last label for this destination, even if its entry goes away.
            // The login retains the original connection and revision.
            if !member.changed && v.item["source"] == "saved" && v.item["name"] != member.name {
                v.item["name"] = member.name.clone().into();
            }
            // Use only the session projection's verified pane sample.
            if let Some(f) = self.files.as_mut() {
                if let Some(path) = pane.and_then(|p| p.path.as_ref()) {
                    f.paths.insert(v.id, path.clone());
                } else {
                    f.paths.remove(&v.id);
                }
            }
            let text = v.row_text(pane);
            if v.stage == "selecting" {
                if v.expires.is_none() {
                    v.publish(text);
                }
            } else {
                rows.push((v.id, member.host.clone(), text));
            }
        }
        self.marks.apply(&mut rows);
        for (id, _, text) in rows {
            let i = self.index(id).unwrap();
            if self.views[i].expires.is_none() {
                self.views[i].publish(text);
            }
        }
        if let Some(sections) = sections {
            self.shared.events.notify(0, "sections", sections);
        }
    }
}

#[cfg(test)]
mod tests;
