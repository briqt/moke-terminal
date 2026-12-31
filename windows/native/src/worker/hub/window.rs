// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bind a complete desktop layout to fresh native views before launching
//! any of them. Surface detachments for settings do not change selection.
use super::*;
use moke_desktop::{
    window::{Action as Launch, Open, Pane, Recorder, Remote, Window},
    windows::storage::WindowFile,
};

#[derive(Default)]
pub(super) struct Workspace {
    pub selected: u64,
    pub enabled: bool,
    pub writer: Option<Recorder>,
}

impl View {
    pub(super) fn deferred_host(&self) -> Option<&Remote> {
        match &self.restore.as_ref()?.open {
            Open::Host(h) => Some(h),
            Open::Shell(_) => None,
        }
    }
}

impl Hub {
    pub(super) async fn restore_window(&mut self, kernel: &Kernel, job: &Job) -> Result<Value> {
        if self.high != 0 || self.workspace.writer.is_some() {
            return Err("busy");
        }
        let home = preferences::test_home();
        let (mut file, window) = tokio::time::timeout(
            Duration::from_secs(4),
            tokio::task::spawn_blocking(move || WindowFile::open(home.as_deref())),
        )
        .await
        .map_err(|_| "read")?
        .map_err(|_| "read")?
        .map_err(|_| "read")?;
        let window = if self.workspace.enabled {
            window
        } else {
            Window::default()
        };
        let active = window.active;
        let startup = window.startup(&kernel.catalog).await;
        if job.cancel.load(Ordering::Acquire) || self.shared.events.closing.load(Ordering::Acquire)
        {
            return Err("cancelled");
        }
        let mut entries = Vec::with_capacity(startup.len());
        for initial in startup {
            self.high += 1;
            let id = self.high;
            let i = self.ensure(id);
            let v = &mut self.views[i];
            let pane = initial.pane;
            v.custom.clone_from(&pane.title);
            v.status.directory.clone_from(&pane.dir);
            v.phase = "failed";
            let mut row =
                json!({"view":id,"title":pane.title,"start":initial.action==Launch::Start});
            match &pane.open {
                Open::Shell(shell) => {
                    v.item = preferences::missing_item(shell);
                    row["shell"] = shell.clone().into();
                    if initial.action == Launch::Manual {
                        v.reason = "manual";
                    }
                }
                Open::Host(h) => {
                    v.stage = "disconnected";
                    v.item = initial
                        .card
                        .unwrap_or_else(|| json!({"source":h.source,"id":h.id,"name":""}));
                    row["host"] = v.item.clone();
                }
            }
            v.restore = Some(pane);
            entries.push(row);
        }
        self.workspace.selected = active as u64 + 1;
        let shared = self.shared.clone();
        self.workspace.writer = Some(Recorder::new(
            crate::SESSION_END.clone(),
            move |data, current| file.save(data, current),
            move || shared.events.notify(0, "storage", json!("layoutWrite")),
        ));
        Ok(json!({"tabs":entries,"active":active}))
    }

    pub(super) fn remember_window(&self) {
        let Some(writer) = &self.workspace.writer else {
            return;
        };
        if !self.workspace.enabled {
            writer.record(Window::default());
            return;
        }
        if self
            .views
            .iter()
            .any(|v| !v.removed && v.expires.is_none() && v.phase == "new" && v.opening.is_some())
        {
            return;
        }
        let mut panes = Vec::new();
        for section in self.sections.last() {
            for id in section["views"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
            {
                let Some(i) = self.index(id) else {
                    return;
                };
                let v = &self.views[i];
                // An unresolved default has no witnessed route to restore.
                if v.item.get("default").is_some() && v.link.is_none() {
                    continue;
                }
                let Some(pane) = Pane::snapshot(
                    v.restore.as_ref(),
                    v.link.as_deref(),
                    v.item["id"].as_str(),
                    &v.custom,
                    &v.status.directory,
                ) else {
                    return;
                };
                panes.push((id, pane));
            }
        }
        writer.record(Window::ordered(self.workspace.selected, panes));
    }
}
