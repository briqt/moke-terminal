// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bind a complete desktop layout to fresh native views before launching
//! any of them. Surface detachments for settings do not change selection.
use super::*;
use moke_desktop::{
    layout,
    window::{Open, Recorder, Remote, Source, Window},
    windows::storage::WindowFile,
};

#[derive(Default)]
pub(super) struct Workspace {
    pub selected: Option<u64>,
    pub tree: layout::Workspace,
    pub delivered: Option<u64>,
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
        let plan = window.prepare(&kernel.catalog).await.map_err(|_| "read")?;
        if job.cancel.load(Ordering::Acquire) || self.shared.events.closing.load(Ordering::Acquire)
        {
            return Err("cancelled");
        }
        let reply = plan.reply();
        self.high = plan.rows.len() as u64;
        self.workspace.selected = plan.current;
        self.workspace.tree = plan.workspace;
        for (id, initial) in plan.rows {
            let i = self.ensure(id);
            let v = &mut self.views[i];
            let row = &reply["tabs"][id as usize - 1];
            let pane = initial.pane;
            v.custom.clone_from(&pane.title);
            v.status.directory.clone_from(&pane.dir);
            v.phase = "failed";
            if let Open::Shell(shell) = &pane.open {
                v.item = preferences::missing_item(shell);
                if row["manual"] == true {
                    v.reason = "manual";
                }
            } else {
                v.stage = "disconnected";
                v.item = row["host"].clone();
            }
            v.restore = Some(pane);
        }
        let shared = self.shared.clone();
        self.workspace.writer = Some(Recorder::new(
            crate::SESSION_END.clone(),
            move |data, current| file.save(data, current),
            move || shared.events.notify(0, "storage", json!("layoutWrite")),
        ));
        Ok(reply)
    }

    pub(super) fn remember_window(&self) {
        let Some(writer) = &self.workspace.writer else {
            return;
        };
        if !self.workspace.enabled {
            writer.record(Window::default());
            return;
        }
        match self.snapshot() {
            Ok(window) => writer.record(window),
            Err(_) => self
                .shared
                .events
                .notify(0, "storage", json!("layoutWrite")),
        }
    }

    pub(super) fn snapshot(&self) -> std::result::Result<Window, moke_desktop::window::Invalid> {
        Window::capture_listed(
            &self.workspace.tree,
            &self.sections,
            self.workspace.selected,
            |id| {
                self.index(id)
                    .map_or(Source::Unwitnessed, |i| self.views[i].source())
            },
        )
    }
}

impl View {
    fn source(&self) -> Source<'_> {
        let previous = self.restore.as_ref();
        // Keep the witnessed destination until a replacement actually opens.
        let (item, link, directory) = if let Some(old) = &self.previous {
            (
                &old.item,
                old.link.as_deref(),
                old.status.directory.as_str(),
            )
        } else if self.opening.is_some() && self.link.is_none() {
            return previous.map_or(Source::Unwitnessed, |previous| Source::Opening {
                previous,
                title: &self.custom,
            });
        } else {
            (
                &self.item,
                self.link.as_deref(),
                self.status.directory.as_str(),
            )
        };
        let local = item.get("source").is_none() && item.get("default").is_none();
        Source::Session {
            previous,
            link,
            shell: item["id"].as_str().filter(|_| local),
            title: &self.custom,
            directory: (!directory.is_empty()).then_some(directory),
        }
    }
}
