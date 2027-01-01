// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The session registry owns connections, the workspace owns visible positions.
use super::*;

impl View {
    pub(super) fn listed(&self) -> bool {
        self.id != PREVIEW && self.phase != "new" && !self.removed && self.expires.is_none()
    }
}

impl Hub {
    pub(super) fn change(&mut self, change: Change, folded: &Value) -> Result<Value> {
        layout::change(
            &mut self.workspace.tree,
            &mut self.workspace.selected,
            &self.sections,
            change,
            folded,
        )
    }

    pub(super) fn admit(&mut self, job: &Job) -> Result<Option<usize>> {
        let view = job.view;
        self.high = view;
        let first = if let Some(split) = job.args.get("split") {
            match layout::split(
                &mut self.workspace.tree,
                &mut self.workspace.selected,
                view,
                split,
            ) {
                Ok(mut size) => {
                    size.rows = size.rows.min(512);
                    Some(size)
                }
                Err(e) => {
                    self.shared.events.layout_error(job.id, e);
                    self.abandon_open(view);
                    return Ok(None);
                }
            }
        } else {
            self.change(
                Change::Open {
                    view,
                    after: job.args["after"].as_u64(),
                },
                &Value::Null,
            )?;
            None
        };
        let i = self.ensure(view);
        self.views[i].first_grid = first;
        self.views[i].phase = "starting";
        Ok(Some(i))
    }

    /// Remote lookup and management can be cancelled before they produce a row.
    pub(super) fn place_remote(&mut self, i: usize, after: Option<u64>) -> Result<()> {
        let view = self.views[i].id;
        if self.views[i].phase == "new" {
            let selected = self.workspace.selected;
            self.change(Change::Open { view, after }, &Value::Null)?;
            if self.current != view && selected.is_some() {
                self.workspace.selected = selected;
            }
            self.views[i].phase = "starting";
        }
        Ok(())
    }

    pub(super) fn redirect(&mut self, from: u64, to: u64) {
        if (self.workspace.selected == Some(from) || self.current == from)
            && let Some(tab) = self.workspace.tree.tab(to)
        {
            self.workspace.selected = Some(tab.visible(Some(to)));
        }
    }

    pub(super) fn reopen(&mut self, kernel: &Kernel, i: usize) -> Result<()> {
        let v = &self.views[i];
        operations::undo(v.expires)?;
        if v.removed
            || v.login
                .as_ref()
                .is_some_and(|l| kernel.networks.revoked(&l.host))
        {
            return Err("expired");
        }
        self.change(Change::Reopen(v.id), &Value::Null)?;
        self.views[i].reopen();
        Ok(())
    }

    pub(super) fn abandon_open(&mut self, view: u64) {
        let i = self.ensure(view);
        self.depart(i);
    }

    /// Exit is a fact, including expiry of a hidden connection. Retire
    /// the view even when its slot has already gone.
    pub(super) fn depart(&mut self, i: usize) {
        if self.views[i].removed {
            return;
        }
        let view = self.views[i].id;
        let next = self
            .change(Change::Remove(view), &Value::Null)
            .unwrap_or_default();
        self.views[i].removed = true;
        self.shared.retired().push(view);
        self.shared.events.notify(view, "exit", next);
    }

    pub(super) async fn edit_layout(&mut self, job: &Job) -> Result<Option<Value>> {
        let workspace = &mut self.workspace;
        match layout::apply(&mut workspace.tree, workspace.selected, &job.args) {
            Ok(reply) => {
                workspace.selected = reply["current"].as_u64();
                if workspace
                    .tree
                    .tab(self.current)
                    .is_some_and(|tab| tab.visible(Some(self.current)) != self.current)
                    && let Some(i) = self.index(self.current)
                {
                    self.current = 0;
                    self.views[i].leave().await;
                }
                Ok(Some(reply))
            }
            Err(error) => {
                self.shared.events.layout_error(job.id, error);
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
impl Hub {
    pub(super) fn fixture(&mut self, view: u64) -> usize {
        if self.workspace.tree.tab(view).is_none() {
            self.change(Change::Open { view, after: None }, &Value::Null)
                .unwrap();
        }
        self.high = self.high.max(view);
        self.ensure(view)
    }
    pub(super) fn add_fixture(&mut self, v: View) {
        let i = self.fixture(v.id);
        self.views[i] = v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::tests::{command_view_for, wait_for_line};
    fn job(view: u64, op: Op, args: Value) -> Job {
        Job {
            view,
            id: 1,
            op,
            args,
            cancel: Default::default(),
        }
    }

    #[test]
    fn a_refused_close_keeps_the_surface_and_the_shell() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let mut hub = Hub::new(Shared::new(Wake(0)));
                let mut first = command_view_for(&kernel, 1).await;
                first.shared = hub.shared.clone();
                hub.add_fixture(first);
                hub.current = 1;
                let surface = hub.views[0].surface.clone();
                let required = job(1, Op::Close, json!({"requireUndo":true}));
                assert_eq!(hub.command(&kernel, required).await.unwrap_err(), "last");
                let stale = job(1, Op::Close, json!({"closeToken":"old"}));
                assert_eq!(hub.command(&kernel, stale).await.unwrap_err(), "stale");
                assert_eq!(hub.workspace.tree.revision(), 1);
                // Force rejection by the tree after permission checks.
                hub.change(Change::Remove(1), &Value::Null).unwrap();
                hub.workspace.delivered = Some(hub.workspace.tree.revision());
                assert_eq!(
                    hub.command(&kernel, job(1, Op::Close, json!({})))
                        .await
                        .unwrap_err(),
                    "missing"
                );
                assert_eq!(hub.current, 1);
                assert_ne!(hub.views[0].window, 0);
                assert!(!surface.retired.load(Ordering::Acquire));
                hub.views[0]
                    .shell
                    .as_mut()
                    .unwrap()
                    .write(Input::Bytes(b"echo STILL-^HERE\r".to_vec()), false)
                    .await
                    .unwrap();
                wait_for_line(&mut hub.views[0], "STILL-HERE").await;
                hub.close(&kernel).await;
            })
            .await
            .unwrap();
        });
    }

    #[test]
    fn a_shell_exits_into_its_sibling_and_the_last_pane_closes_the_tab() {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(20), async {
                let mut hub = Hub::new(Shared::new(Wake(0)));
                let first = hub.fixture(1);
                hub.views[first].phase = "ready";
                let args = json!({"split":{
                    "revision":1,"target":1,"side":"right","bounds":[0,0,1600,900],
                    "scale":1,"cell":[8,16],"chrome":[0,4]
                }});
                let i = hub.admit(&job(2, Op::Open, args)).unwrap().unwrap();
                assert_eq!(hub.views[i].launch_grid().cols, 99);
                let mut second = command_view_for(&kernel, 2).await;
                second.shared = hub.shared.clone();
                second.typed = true;
                hub.views[i] = second;
                hub.current = 2;
                hub.publish();
                hub.views[i]
                    .shell
                    .as_mut()
                    .unwrap()
                    .write(Input::Bytes(b"exit\r".to_vec()), false)
                    .await
                    .unwrap();
                loop {
                    let snap = session::next(hub.views[i].shell.as_ref()).await.unwrap();
                    if hub.snapshot_ready(&kernel, i, snap).await {
                        break;
                    }
                }
                hub.settle(&kernel, true).await;
                assert_eq!(hub.workspace.selected, Some(1));
                assert_eq!(hub.workspace.tree.tabs()[0].panes(), [1]);
                assert_eq!(hub.views.len(), 1);
                let exits: Vec<_> = crate::tests::drain(&hub.shared.events)
                    .into_iter()
                    .filter(|e| e["event"] == "exit")
                    .collect();
                assert_eq!(exits.len(), 1);
                assert_eq!(
                    exits[0]["value"],
                    json!({"current":1,"recipients":[1],"tabClosed":false})
                );
                let reply = hub
                    .command(&kernel, job(1, Op::Close, json!({})))
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(reply["tabClosed"], true);
                assert_eq!(reply["undo"], false);
                assert!(hub.workspace.tree.tabs().is_empty());
                hub.close(&kernel).await;
            })
            .await
            .unwrap();
        });
    }

    #[test]
    #[cfg(debug_assertions)]
    #[ignore = "requires an isolated MOKE_TEST_HOME"]
    fn restore_preserves_siblings_while_another_connection_is_being_resolved() {
        use moke_desktop::{
            layout::{Layout, Side, Workspace},
            window::{Source, Window},
            windows::storage::WindowFile,
        };
        let home = preferences::test_home().unwrap();
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), async {
                let tree = Workspace::restored(vec![
                    Layout::single(18).split(18, Side::Right, 24),
                    Layout::single(31),
                ])
                .unwrap();
                let initial = Window::capture(Some(&tree), Some(24), |id| Source::Session {
                    previous: None,
                    link: None,
                    shell: Some(if id == 31 { "manual:later" } else { "cmd" }),
                    title: "",
                    directory: Some(r"C:\work"),
                })
                .unwrap()
                .unwrap();
                let (mut file, _) = WindowFile::open(Some(&home)).unwrap();
                file.save(&initial.encode().unwrap(), &|| true).unwrap();
                drop(file);
                let mut hub = Hub::new(Shared::new(Wake(0)));
                hub.workspace.enabled = true;
                let restore = || job(0, Op::RestoreWindow, json!({}));
                let cancelled = restore();
                cancelled.cancel.store(true, Ordering::Release);
                assert_eq!(
                    hub.command(&kernel, cancelled).await.unwrap_err(),
                    "cancelled"
                );
                assert!(hub.views.is_empty() && hub.workspace.writer.is_none());
                let reply = hub.command(&kernel, restore()).await.unwrap().unwrap();
                assert_eq!(reply["active"], 1);
                assert_eq!(reply["tabs"][2]["manual"], true);
                assert_eq!(reply["tabs"][2]["start"], false);
                assert_eq!(hub.high, 3);
                assert_eq!(hub.workspace.selected, Some(2));
                hub.publish();
                // A pending retry with no new directory still owns the old one.
                hub.views[1].status.directory.clear();
                hub.views[1].save_previous();
                hub.views[1].opening = Some((0, Default::default()));
                hub.views[1].item = Value::Null;
                let i = hub
                    .admit(&job(4, Op::Open, json!({"after":1})))
                    .unwrap()
                    .unwrap();
                hub.views[i].opening = Some((0, Default::default()));
                hub.publish();
                let saved = hub.snapshot().unwrap();
                assert_eq!(saved.tabs.len(), 3);
                assert_eq!(saved.tabs[1].dir, r"C:\work");
                assert_eq!(hub.workspace.tree.tabs()[0].panes(), [1, 2]);
                hub.depart(i);
                hub.settle(&kernel, true).await;
                let edit =
                    |args: Value| job(args["view"].as_u64().unwrap_or_default(), Op::Layout, args);
                let place = edit(json!({
                    "kind":"move","revision":2,"view":3,"target":1,"side":"bottom",
                    "cell":[8,18],"scale":1,"bounds":[0,0,1400,920],"chrome":[28,20]
                }));
                let moved = hub.command(&kernel, place).await.unwrap().unwrap();
                assert_eq!(moved["current"], 3);
                let zoom = edit(json!({
                    "kind":"zoom","view":1,"revision":3,"enabled":true
                }));
                hub.command(&kernel, zoom).await.unwrap();
                let v = &mut hub.views[1];
                v.window = 1;
                let route = Route {
                    view: 2,
                    binding: v.surface.binding,
                    destination: None,
                };
                hub.routed(&kernel, route, Message::Current(Default::default()))
                    .await;
                assert_eq!(hub.workspace.selected, Some(1));
                assert_eq!(hub.current, 0);
                let undo = edit(json!({"kind":"undo","revision":4}));
                hub.command(&kernel, undo).await.unwrap();
                assert_eq!(hub.workspace.selected, Some(3));
                hub.publish();
                let events = crate::tests::drain(&hub.shared.events);
                let snapshots: Vec<_> = events.iter().filter(|e| e["event"] == "tabs").collect();
                assert_eq!(snapshots.len(), 1);
                assert_eq!(snapshots[0]["value"]["revision"], 5);
                hub.close(&kernel).await;
                let (_, again) = WindowFile::open(Some(&home)).unwrap();
                assert_eq!(again.tabs.len(), 3);
            })
            .await
            .unwrap();
        });
    }
}
