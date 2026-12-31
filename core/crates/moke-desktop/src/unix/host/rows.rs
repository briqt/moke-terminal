// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::session::status::{Foreground, Names};
use moke_domain::{SESSION_TITLE_LIMIT, SessionRowText, session_safe_text, session_user_value};

#[derive(Default)]
pub(super) struct Row {
    pub custom: String,
    pub text: SessionRowText,
    /// What the remote session shows, if that is known.
    pub pane: Option<moke_domain::TmuxWirePane>,
    /// A look at the processes is on its way, and whether another is due after it.
    looking: Option<bool>,
}

impl Pane {
    pub(super) fn rename(&mut self, args: &Value) -> Result<()> {
        let title = session_user_value(args["title"].as_str()).unwrap_or_default();
        if !title.is_empty() && !session_safe_text(&title, SESSION_TITLE_LIMIT) {
            return Err("title");
        }
        self.row.custom = title;
        self.status.changed = true;
        Ok(())
    }

    // Group bursts of PTY output into one observation. A reply is tagged
    // with its launch so it cannot update a replacement in the same pane.
    pub(super) fn inspect(&mut self, tx: &mpsc::Sender<Work>) {
        let Some(process) = self.process.clone().filter(|_| self.stage == Stage::Ready) else {
            return;
        };
        if let Some(again) = &mut self.row.looking {
            *again = true;
            return;
        }
        self.row.looking = Some(false);
        let tx = tx.clone();
        let (view, attempt) = (self.view, self.attempt);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let (program, path) = tokio::join!(process.program(), process.directory());
            let path = path.and_then(|p| p.into_os_string().into_string().ok());
            let found = Foreground {
                unknown: program.is_none(),
                program: program.unwrap_or_default(),
                directory: path.filter(|p| session_safe_text(p, SESSION_TITLE_LIMIT)),
            };
            let _ = tx.send(Work::Sampled(view, attempt, found)).await;
        });
    }

    pub(super) fn sampled(&mut self, tx: &mpsc::Sender<Work>, found: Foreground) {
        // One that has just started may still turn into another, and tells nobody when it does.
        let started = !found.program.is_empty() && found.program != self.status.program();
        self.status.sample(found, self.seen());
        if self.row.looking.take() == Some(true) || started {
            self.inspect(tx);
        }
    }

    /// Whether the user looks at it: it is on show in the window in front.
    pub(super) fn seen(&self) -> bool {
        self.context.visible && self.window_epoch != Some(0)
    }

    /// The words of a row, and the section it is numbered in. One that still asks for the remote
    /// session has no title of its own yet.
    fn label(
        &mut self,
        home: &str,
        directory: &crate::remote::Directory,
    ) -> (SessionRowText, Option<String>) {
        let host = self.remote.as_ref().map(|(login, _)| &login.host);
        let id = host.map_or("", |h| h.target.host.id.as_str());
        // Keep the last label that described this connection. A new address
        // may itself be the label of an unnamed host.
        if let Some(host) = host
            && !directory.changed(host)
            && let Some(label) = directory.label(id)
            && label != self.name
        {
            label.clone_into(&mut self.name);
        }
        let text = self.status.text(&Names {
            custom: &self.row.custom,
            label: &self.name,
            host: host.map(|h| &h.target.host),
            mosh: host.is_some_and(|h| h.uses_mosh()),
            remote_session: &self.remote_name,
            pane: self.row.pane.as_ref(),
            home,
            computer: None,
        });
        let asks = self.phase_stage().1 == "selecting";
        (text, (!asks).then(|| id.to_owned()))
    }
}

impl<W: Wake> Window<'_, W> {
    // Deferred hosts already own their rows. Keep their marks while other
    // tabs connect, without ever copying a display number to the saved title.
    pub(super) fn deferred_titles(&self) -> Vec<(u64, String, SessionRowText)> {
        self.layout
            .kept
            .iter()
            .filter_map(|(&id, saved)| {
                let crate::window::Open::Host(remote) = &saved.open else {
                    return None;
                };
                let card = self.failed.get(&id)?;
                if self.hidden.contains_key(&id) || self.panes.contains_key(&id) {
                    return None;
                }
                let title = saved.label(Some(card));
                (!title.is_empty()).then(|| {
                    (
                        id,
                        remote.id.clone(),
                        SessionRowText {
                            title,
                            ..Default::default()
                        },
                    )
                })
            })
            .collect()
    }

    pub(super) fn labels(&mut self) {
        for p in self.panes.values_mut() {
            let seen = p.seen();
            if std::mem::replace(&mut p.noticed, seen) != seen {
                p.status.changed = true;
                if seen {
                    p.status.seen();
                }
            }
        }
        if !self.panes.values().any(|p| p.status.changed) {
            return;
        }
        let mut rows = self.deferred_titles();
        {
            let directory = self.desktop.catalog.directory();
            let directory = directory.borrow();
            // A tab waiting for undo still has a current title and group.
            for p in self.panes.values_mut() {
                let (text, section) = p.label(&self.home, &directory);
                p.status.changed = false;
                if let Some(section) = section {
                    rows.push((p.view, section, text));
                } else {
                    p.row.text = text;
                }
            }
        }
        self.marks.apply(&mut rows);
        for (id, _, text) in rows {
            if let Some(p) = self.panes.get_mut(&id) {
                p.row.text = text;
            }
        }
        for p in self
            .panes
            .values_mut()
            .filter(|p| !self.hidden.contains_key(&p.view))
        {
            p.publish(&self.shared.events);
        }
    }
}
