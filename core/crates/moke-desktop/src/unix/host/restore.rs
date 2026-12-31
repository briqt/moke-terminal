// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::unix::window_file::WindowFile;
use crate::window::{self, Action, Open, Recorder};
use std::collections::BTreeMap;

/// Keys are view identities, including tabs which have never connected.
#[derive(Default)]
pub(super) struct Layout {
    pub kept: BTreeMap<u64, window::Pane>,
    pub selected: u64,
    pub pending: bool,
    writer: Option<Recorder>,
}

impl Layout {
    pub(super) async fn finish(&mut self) {
        if let Some(writer) = self.writer.take() {
            writer.finish().await;
        }
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) async fn restore_window(&mut self, c: &Command) -> Result<Reply> {
        if self.high != 0 || self.layout.writer.is_some() {
            return Err("busy");
        }
        let directory = self.options.files.directory().ok_or("read")?;
        let (mut file, saved) = tokio::time::timeout(
            Duration::from_secs(3),
            work::blocking(move || WindowFile::load(directory).map_err(|_| "read")),
        )
        .await
        .map_err(|_| "read")??;
        let saved = if self.options.data["restoreWindow"] == true {
            saved
        } else {
            window::Window::default()
        };
        let active = saved.active;
        let tabs = saved.startup(&self.desktop.catalog).await;
        if c.cancel.load(Ordering::Acquire) || self.shared.events.closing.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        let mut entries = Vec::with_capacity(tabs.len());
        for tab in tabs {
            self.high += 1;
            let id = self.high;
            let mut row = json!({"view":id,"title":tab.pane.title,"start":tab.action==Action::Start,
                "label":tab.pane.label(tab.card.as_ref())});
            let reference = match &tab.pane.open {
                Open::Shell(shell) => {
                    row["shell"] = shell.clone().into();
                    row["manual"] = (tab.action == Action::Manual).into();
                    Value::Null
                }
                Open::Host(remote) => {
                    let card = tab.card.unwrap_or_else(
                        || json!({"source":remote.source,"id":remote.id,"name":""}),
                    );
                    row["host"] = card.clone();
                    card
                }
            };
            self.order.follow(id, None);
            self.failed.insert(id, reference);
            self.layout.kept.insert(id, tab.pane);
            entries.push(row);
        }
        let mut titles = self.deferred_titles();
        self.marks.apply(&mut titles);
        for (id, _, text) in titles {
            entries[id as usize - 1]["label"] = text.title.into();
        }
        self.layout.selected = active as u64 + 1;
        self.layout.pending = !entries.is_empty();
        let shared = self.shared.clone();
        self.layout.writer = Some(Recorder::new(
            shared.fence.clone(),
            move |bytes, current| file.save(bytes, current),
            move || shared.events.notify(0, "storage", json!("layoutWrite")),
        ));
        Ok(Reply::Now(Some(json!({"active":active,"tabs":entries}))))
    }

    pub(super) fn remember_window(&mut self) {
        let Some(writer) = &self.layout.writer else {
            return;
        };
        if self.options.data["restoreWindow"] != true {
            writer.record(window::Window::default());
            return;
        }
        if self.layout.pending {
            return;
        }
        let mut tabs = BTreeMap::new();
        for (&id, saved) in &self.layout.kept {
            if !self.hidden.contains_key(&id) {
                tabs.insert(id, saved.clone());
            }
        }
        for p in self.visible_panes() {
            // While a reconnect is in flight the previous session still owns this tab.
            let p = p.previous.as_deref().unwrap_or(p);
            if p.opening.is_some() {
                if let Some(old) = tabs.get_mut(&p.view) {
                    old.title.clone_from(&p.row.custom);
                }
                continue;
            }
            let old = tabs.get(&p.view);
            let dir = p
                .last_directory
                .as_deref()
                .or_else(|| old.map(|s| s.dir.as_str()))
                .unwrap_or_default();
            let Some(saved) = window::Pane::snapshot(
                old,
                p.link().map(AsRef::as_ref),
                p.shell.as_deref(),
                &p.row.custom,
                dir,
            ) else {
                return;
            };
            tabs.insert(p.view, saved);
        }
        let mut ordered = Vec::new();
        for id in self.order.listed() {
            if let Some(tab) = tabs.remove(&id) {
                ordered.push((id, tab));
            }
        }
        ordered.extend(tabs);
        writer.record(window::Window::ordered(self.layout.selected, ordered));
    }

    pub(super) fn restore_target(&self, view: u64) -> Option<&window::Remote> {
        match &self.layout.kept.get(&view)?.open {
            Open::Host(host) => Some(host),
            _ => None,
        }
    }

    pub(super) fn restart_saved(&self, c: &mut Command) {
        if !self.panes.contains_key(&c.view)
            && let Some(saved) = self.layout.kept.get(&c.view)
            && let Open::Shell(id) = &saved.open
        {
            c.args["shell"] = id.clone().into();
        }
    }
}
