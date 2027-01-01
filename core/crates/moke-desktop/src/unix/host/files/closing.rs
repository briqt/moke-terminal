// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use files::{Close, CloseState};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

struct Question {
    views: HashSet<u64>,
    exit: bool,
    confirmed: bool,
    exit_anyway: bool,
    close: Close,
}
#[derive(Default)]
pub(super) struct Closing {
    requests: HashMap<u64, Question>,
    ending: HashMap<u64, (Pane, Option<u64>)>,
}
impl Bridge {
    fn question(&mut self, c: &Command, views: HashSet<u64>, exit: bool) -> Result<Value> {
        let close = self.app.prepare_close(views.clone(), exit)?;
        let note = crate::message::files::closing(&close, self.zh);
        let count = close.count();
        self.closing
            .requests
            .retain(|_, q| q.confirmed || q.exit != exit || q.views != views);
        self.closing.requests.insert(
            c.id,
            Question {
                views,
                exit,
                confirmed: false,
                exit_anyway: false,
                close,
            },
        );
        Ok(json!({"request":c.id,"count":count,"note":note}))
    }
    pub(super) fn file_close_command(&mut self, c: &Command, action: &str) -> Result<CommandReply> {
        if action == "prepareClose" {
            let exit = c.args["exit"].as_bool().ok_or("invalid")?;
            let mut views = match c.args.get("views") {
                Some(v) => {
                    serde_json::from_value::<HashSet<u64>>(v.clone()).map_err(|_| "invalid")?
                }
                None => [c.view].into(),
            };
            views.retain(|p| self.seen.contains_key(p));
            return self
                .question(c, views, exit)
                .map(|q| CommandReply::Now(Some(q)));
        }
        let id = c.args["request"].as_u64().ok_or("invalid")?;
        if action == "reopen" {
            let q = self.closing.requests.remove(&id).ok_or("files.stale")?;
            if q.confirmed {
                self.app.reopen(&q.close);
            }
            return Ok(CommandReply::Now(None));
        }
        let q = self.closing.requests.get_mut(&id).ok_or("files.stale")?;
        if !q.confirmed {
            if action != "confirmClose" {
                return Err("files.stale");
            }
            self.app.confirm_close(&q.close)?;
            q.confirmed = true;
        }
        let state = self.app.close_state(&q.close)?;
        let result = match state {
            CloseState::Waiting => json!({"waiting":true}),
            CloseState::Ready => json!({"ready":true}),
            CloseState::UnsavedDownloads if q.exit_anyway || c.args["exitAnyway"] == true => {
                q.exit_anyway = true;
                json!({"ready":true})
            }
            CloseState::UnsavedDownloads => {
                json!({"unsaved":true,"note":crate::message::text("files.unsavedExit",self.zh),
                "button":crate::message::files::button(files::Recovery::ExitAnyway,self.zh)})
            }
        };
        Ok(CommandReply::Now(Some(result)))
    }
    fn reopen(&mut self, pane: u64) {
        self.closing.requests.retain(|_, q| {
            if !q.exit && q.views.contains(&pane) {
                if q.confirmed {
                    self.app.reopen(&q.close);
                }
                false
            } else {
                true
            }
        });
    }
    pub(super) fn remove(&mut self, pane: u64) {
        self.provider.ready.lock().unwrap().remove(&pane);
        self.seen.remove(&pane);
        self.provider.release_page(Some(pane));
        self.native.retain(|_, (owner, _, _)| *owner != pane);
        let _ = self.panel.submit(panel::Input::Remove(pane));
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(in crate::unix::host) fn files_before_close(
        &mut self,
        c: &Command,
    ) -> Result<Option<CommandReply>> {
        let Some(f) = &mut self.files else {
            return Ok(None);
        };
        if f.unavailable {
            return Ok(None);
        }
        if let Some(q) = f
            .closing
            .requests
            .values()
            .find(|q| q.confirmed && (q.exit || q.views.contains(&c.view)))
        {
            return match f.app.close_state(&q.close)? {
                CloseState::Waiting => Err("files.stopping"),
                CloseState::UnsavedDownloads if !q.exit_anyway => Err("files.unsavedExit"),
                _ => Ok(None),
            };
        }
        let views: HashSet<_> = [c.view].into();
        let close = f.app.prepare_close(views.clone(), false)?;
        if close.count() != 0 {
            return Ok(Some(CommandReply::Now(Some(
                json!({"files":f.question(c,views,false)?}),
            ))));
        }
        f.app.confirm_close(&close)?;
        f.closing.requests.insert(
            c.id,
            Question {
                close,
                views,
                exit: false,
                confirmed: true,
                exit_anyway: false,
            },
        );
        Ok(None)
    }
    pub(in crate::unix::host) fn files_reopened(&mut self, pane: u64) {
        if let Some(f) = &mut self.files {
            f.reopen(pane);
        }
    }
    pub(in crate::unix::host) fn files_retired(&mut self, pane: u64) {
        let Some(f) = &mut self.files else { return };
        if let Some((p, command)) = f.closing.ending.remove(&pane) {
            f.closing
                .requests
                .retain(|_, q| q.exit || q.views.iter().any(|v| f.seen.contains_key(v)));
            self.retire(p, command);
        }
    }
    pub(in crate::unix::host) fn files_end(&mut self, pane: Pane, command: Option<u64>) {
        if let Some(f) = &mut self.files
            && !f.unavailable
            && f.seen.contains_key(&pane.view)
        {
            let id = pane.view;
            f.closing.ending.insert(id, (pane, command));
            f.remove(id);
            return;
        }
        self.retire(pane, command);
    }

    pub(in crate::unix::host) async fn close_files(&mut self) {
        let Some(mut f) = self.files.take() else {
            return;
        };
        for pane in f.seen.keys().copied().collect::<Vec<_>>() {
            f.remove(pane);
        }
        for (pane, cmd) in std::mem::take(&mut f.closing.ending).into_values() {
            self.retire(pane, cmd);
        }
        f.provider.copies.close();
        drop(f);
        // Leave time for the catalog seal, even when the key store is blocked.
        let now = Instant::now();
        let budget = self.shared.deadline().saturating_duration_since(now) / 2;
        let until = now + budget.min(Duration::from_secs(2));
        let _ = tokio::time::timeout_at(until, self.desktop.finish_files()).await;
    }
}
