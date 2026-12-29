// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    SESSION_TITLE_LIMIT, SessionRowInput, SessionRowText, session_row, session_row_directory,
    session_safe_text, session_user_value,
};
use moke_vt::engine::EngineEffect;

#[derive(Default)]
pub(super) struct Row {
    pub custom: String,
    pub text: SessionRowText,
    pub dirty: bool,
    title: String,
    directory: String,
    pane: Option<(String, String)>,
    reading: bool,
    version: Option<i64>,
}

impl Row {
    pub fn rename(&mut self, args: &Value) -> Result<()> {
        let title = session_user_value(args["title"].as_str()).unwrap_or_default();
        if !title.is_empty() && !session_safe_text(&title, SESSION_TITLE_LIMIT) {
            return Err("invalid");
        }
        self.custom = title;
        self.dirty = true;
        Ok(())
    }

    pub fn observe(&mut self, snap: &Snapshot) {
        if self.title != snap.title {
            self.title.clone_from(&snap.title);
            self.dirty = true;
        }
        for event in &snap.update.events {
            if let EngineEffect::Directory { uri, .. } = &event.effect
                && let Some(path) = session_row_directory(uri)
                && path != self.directory
            {
                self.directory = path;
                self.dirty = true;
            }
        }
    }

    pub fn tmux(&mut self, pane: Option<&moke_domain::TmuxWirePane>) {
        let next = pane.map(|p| (p.title.clone(), p.path.clone().unwrap_or_default()));
        if next != self.pane {
            self.pane = next;
            self.dirty = true;
        }
    }

    pub fn directory(&mut self, path: Option<String>) {
        self.reading = false;
        if let Some(path) = path
            && path != self.directory
            && session_safe_text(&path, SESSION_TITLE_LIMIT)
        {
            self.directory = path;
            self.dirty = true;
        }
    }
}

impl Pane {
    // Group bursts of PTY output into one observation. A reply is tagged
    // with its launch so it cannot update a replacement in the same pane.
    pub(super) fn inspect_directory(&mut self, tx: &mpsc::Sender<Work>, snap: &Snapshot) {
        let Some(process) = &self.process else { return };
        let row = &mut self.row;
        if row.reading
            || self.stage != Stage::Ready
            || row.version == Some(snap.update.text_version)
        {
            return;
        }
        row.version = Some(snap.update.text_version);
        row.reading = true;
        let process = process.clone();
        let tx = tx.clone();
        let (view, attempt) = (self.view, self.attempt);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let path = process
                .directory()
                .await
                .and_then(|p| p.into_os_string().into_string().ok());
            let _ = tx.send(Work::Directory(view, attempt, path)).await;
        });
    }

    fn label(&self, home: &str) -> (u64, String, SessionRowText) {
        let row = &self.row;
        let remote = self.remote.as_ref().map(|(login, _)| &login.host.card);
        let field = |key: &str| remote.and_then(|v| v[key].as_str()).unwrap_or("");
        let label = match field("name") {
            "" => &self.name,
            name => name,
        };
        let (program, directory) = match &row.pane {
            Some((title, directory)) => (title.as_str(), directory.as_str()),
            None => (row.title.as_str(), row.directory.as_str()),
        };
        let local_home = remote.is_none() && (directory == home || directory == "~");
        let mut text = session_row(SessionRowInput {
            label,
            user: field("user"),
            address: field("address"),
            custom: &row.custom,
            program_title: program,
            remote_session: &self.remote_name,
            directory: if local_home { "" } else { directory },
            ..Default::default()
        });
        if local_home && !directory.is_empty() {
            text.idle = "~".into();
        }
        (self.view, field("id").to_owned(), text)
    }
}

impl<W: Wake> Window<'_, W> {
    pub(super) fn labels(&mut self) {
        if !self.panes.values().any(|p| p.row.dirty) {
            return;
        }
        let mut rows = self
            .panes
            .values()
            .map(|p| p.label(&self.home))
            .collect::<Vec<_>>();
        self.marks.apply(&mut rows);
        for (id, _, text) in rows {
            let Some(p) = self.panes.get_mut(&id) else {
                continue;
            };
            p.row.dirty = false;
            p.row.text = text;
            p.publish(&self.shared.events);
        }
    }
}
