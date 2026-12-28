// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::remote::{Host, Login};
use moke_domain::{
    Destination as Choice, ListedSession, SessionGrouping, SessionListRow, SessionSort,
    session_list,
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
            Op::Hosts | Op::SaveHost | Op::DeleteHost => {
                let shared = self.shared.clone();
                tokio::spawn(async move {
                    let result = match job.op {
                        Op::Hosts => catalog.list().await,
                        Op::SaveHost => catalog.save(&job.args, &job.cancel).await,
                        Op::DeleteHost => catalog
                            .delete(&job.args, &job.cancel)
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
                let (i, reference) = if job.op == Op::Open {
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
                    v.save_previous();
                    (i, v.item.clone())
                };
                let v = &mut self.views[i];
                v.item = reference.clone();
                v.opening = Some((id, job.cancel));
                v.early.clear();
                let tx = self.starts.clone();
                tokio::spawn(async move {
                    let result = catalog.resolve(&reference).await;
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
        let v = &mut self.views[i];
        let Some((id, flag)) = &v.opening else { return };
        if *id != start.id || flag.load(Ordering::Acquire) {
            return;
        }
        let host = match start.result {
            Ok(host) => host,
            Err(code) => {
                if v.restore_previous() {
                    v.phase = "failed";
                    v.reason = code;
                } else {
                    v.removed = true;
                    self.shared.retired.lock().unwrap().push(v.id);
                    self.shared.events.notify(v.id, "exit", Value::Null);
                }
                v.finish_open(Err(code));
                return;
            }
        };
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
        v.item = login.host.card.clone();
        if v.item["name"] == "" {
            v.item["name"] = v.item["address"].clone()
        }
        v.login = Some(login.clone());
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
        match Shell::connect(kernel, login, size).await {
            Ok(mut shell) => {
                let _ = shell.visibility(v.on_show).await;
                v.updates = Some(Box::pin(session::next(Some(&shell))));
                v.shell = Some(shell);
            }
            Err(e) => {
                v.phase = "failed";
                v.stage = "disconnected";
                v.reason = if e == "conflict" { e } else { "connect" };
                v.finish_open(Err(e))
            }
        }
    }

    pub(super) async fn withdraw_changed(&mut self, kernel: &Kernel) {
        for v in &mut self.views {
            if v.phase != "starting"
                || v.opening.is_none()
                || !v.login.as_ref().is_some_and(|l| l.invalidated())
            {
                continue;
            }
            if let Some(old) = &v.previous {
                v.frame = old.frame.clone();
                v.paint()
            }
            v.phase = "failed";
            v.reason = "conflict";
            v.stage = "disconnected";
            v.status.changed = true;
            v.finish_open(Err("conflict"));
            v.close(kernel).await;
        }
    }

    pub(super) fn publish_groups(&mut self) {
        let mut views = vec![];
        let mut all = vec![];
        let mut titles =
            std::collections::HashMap::<String, moke_domain::desktop_session::Titles>::new();
        for v in self
            .views
            .iter_mut()
            .filter(|v| v.id != PREVIEW && v.phase != "new" && v.expires.is_none() && !v.removed)
        {
            let (host, name, target_key, changed) = match &v.login {
                Some(login) => {
                    let target = &login.host.target;
                    let (label, changed) = self.directory.group(&target.host);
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
                None => Default::default(),
            };
            v.publish(titles.entry(host.clone()).or_default());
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
                    started_at: 0,
                    last_activity_at: 0,
                },
                epoch: 0,
                changed,
                destination: Choice::Shell,
                catalog: None,
            });
        }
        let groups = session_list(
            &all,
            SessionGrouping::Host,
            SessionSort::Manual,
            &[],
            &self.group_order,
        );
        self.group_order = groups.list.sections.iter().map(|g| g.key.clone()).collect();
        let sections:Vec<_>=groups.list.sections.into_iter().map(|g|json!({"host":g.key,"name":g.label,"views":g.rows.into_iter().map(|i|views[i as usize]).collect::<Vec<_>>() })).collect();
        if self.sections != sections {
            self.sections = sections.clone();
            self.shared
                .events
                .notify(0, "sections", Value::Array(sections));
        }
    }
}
