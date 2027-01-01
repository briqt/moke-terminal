// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::unix::window_file::WindowFile;
use crate::window::{self, Open, Recorder, Source};
use std::collections::BTreeMap;

/// Keys are view identities, including tabs which have never connected.
#[derive(Default)]
pub(super) struct Layout {
    pub kept: BTreeMap<u64, window::Pane>,
    pub selected: Option<u64>,
    writer: Option<Recorder>,
}

impl Layout {
    pub(super) fn loaded(&self) -> bool {
        self.writer.is_some()
    }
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
        let plan = saved
            .prepare(&self.desktop.catalog)
            .await
            .map_err(|_| "read")?;
        if c.cancel.load(Ordering::Acquire) || self.shared.events.closing.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        // There is no suspension between the cancellation check and the
        // complete installation of the workspace, its rows and the writer.
        let mut reply = plan.reply();
        self.high = plan.rows.len() as u64;
        self.layout.selected = plan.current;
        self.workspace = plan.workspace;
        for (id, initial) in plan.rows {
            self.failed
                .insert(id, reply["tabs"][id as usize - 1]["host"].clone());
            self.layout.kept.insert(id, initial.pane);
        }
        let mut titles = self.deferred_titles();
        self.marks.apply(&mut titles);
        for (id, _, text) in titles {
            reply["tabs"][id as usize - 1]["label"] = text.title.into();
        }
        let shared = self.shared.clone();
        self.layout.writer = Some(Recorder::new(
            shared.fence.clone(),
            move |bytes, current| file.save(bytes, current),
            move || shared.events.notify(0, "storage", json!("layoutWrite")),
        ));
        Ok(Reply::Now(Some(reply)))
    }

    pub(super) fn remember_window(&mut self) {
        let Some(writer) = &self.layout.writer else {
            return;
        };
        if self.options.data["restoreWindow"] != true {
            writer.record(window::Window::default());
            return;
        }
        match self.snapshot() {
            Ok(snapshot) => writer.record(snapshot),
            Err(_) => self
                .shared
                .events
                .notify(0, "storage", json!("layoutWrite")),
        }
    }

    pub(super) fn snapshot(&self) -> std::result::Result<window::Window, window::Invalid> {
        // The file follows sidebar order, which can differ from insertion
        // order when hosts are interleaved. Reorder whole tabs only.
        let listed = self
            .sections
            .last()
            .iter()
            .flat_map(|s| s["views"].as_array().into_iter().flatten())
            .filter_map(Value::as_u64);
        let tabs = self.workspace.tabs();
        let source = |view| self.source(view);
        let positions: BTreeMap<_, _> = listed.enumerate().map(|(i, id)| (id, i)).collect();
        let mut order: Vec<_> = tabs.iter().collect();
        order.sort_by_cached_key(|tab| {
            positions
                .get(&tab.panes()[0])
                .copied()
                .unwrap_or(usize::MAX)
        });
        window::Window::capture_ordered(order, self.layout.selected, source)
    }

    fn source(&self, view: u64) -> Source<'_> {
        let previous = self.layout.kept.get(&view);
        let Some(pane) = self.panes.get(&view) else {
            return previous.map_or(Source::Unwitnessed, Source::Saved);
        };
        // A reconnect must not replace a witnessed destination until it succeeds.
        let pane = pane.previous.as_deref().unwrap_or(pane);
        if pane.opening.is_some() {
            return previous.map_or(Source::Unwitnessed, |previous| Source::Opening {
                previous,
                title: &pane.row.custom,
            });
        }
        Source::Session {
            previous,
            link: pane.link().map(AsRef::as_ref),
            shell: pane.shell.as_deref(),
            title: &pane.row.custom,
            directory: pane.last_directory.as_deref().filter(|s| !s.is_empty()),
        }
    }

    pub(super) fn restore_target(&self, view: u64) -> Option<&window::Remote> {
        match &self.layout.kept.get(&view)?.open {
            Open::Host(host) => Some(host),
            _ => None,
        }
    }

    pub(super) fn deferred_shell(&self, view: u64) -> Option<&str> {
        let reference = self.failed.get(&view)?;
        match self.layout.kept.get(&view).map(|p| &p.open) {
            Some(Open::Shell(id)) => Some(id),
            Some(Open::Host(_)) => None,
            None => reference.as_str(),
        }
    }
}
