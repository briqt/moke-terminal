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
}
impl<S: Sink> Bridge<S> {
    fn question(&mut self, id: u64, views: HashSet<u64>, exit: bool) -> Result<Value> {
        let close = self.app.prepare_close(views.clone(), exit)?;
        let note = crate::message::files::closing(&close, self.zh);
        let count = close.count();
        self.closing
            .requests
            .retain(|_, q| q.confirmed || q.exit != exit || q.views != views);
        self.closing.requests.insert(
            id,
            Question {
                views,
                exit,
                confirmed: false,
                exit_anyway: false,
                close,
            },
        );
        Ok(json!({"request":id,"count":count,"note":note}))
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
                .question(c.id, views, exit)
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
    pub fn reopen(&mut self, pane: u64) {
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
    /// True means the caller must retain this terminal until Retired.
    pub fn remove(&mut self, pane: u64) -> bool {
        if self.unavailable || !self.seen.contains_key(&pane) {
            return false;
        }
        self.provider.ready.lock().unwrap().remove(&pane);
        self.seen.remove(&pane);
        self.provider.release_page(Some(pane));
        self.native.retain(|_, (owner, _, _)| *owner != pane);
        self.panel.submit(panel::Input::Remove(pane)).is_ok()
    }
    pub fn before_close(&mut self, id: u64, view: u64) -> Result<Option<Value>> {
        if self.unavailable {
            return Ok(None);
        }
        if let Some(q) = self
            .closing
            .requests
            .values()
            .find(|q| q.confirmed && (q.exit || q.views.contains(&view)))
        {
            return match self.app.close_state(&q.close)? {
                CloseState::Waiting => Err("files.stopping"),
                CloseState::UnsavedDownloads if !q.exit_anyway => Err("files.unsavedExit"),
                _ => Ok(None),
            };
        }
        let views: HashSet<_> = [view].into();
        let close = self.app.prepare_close(views.clone(), false)?;
        if close.count() != 0 {
            return Ok(Some(json!({"files":self.question(id,views,false)?})));
        }
        self.app.confirm_close(&close)?;
        self.closing.requests.insert(
            id,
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
    pub(super) fn retired(&mut self) {
        self.closing
            .requests
            .retain(|_, q| q.exit || q.views.iter().any(|v| self.seen.contains_key(v)));
    }

    pub async fn finish(mut self: Box<Self>, desktop: &Desktop, deadline: Instant) {
        for pane in self.seen.keys().copied().collect::<Vec<_>>() {
            self.remove(pane);
        }
        self.provider.copies.close();
        drop(self);
        let now = Instant::now();
        let budget = deadline.saturating_duration_since(now) / 2;
        let until = now + budget.min(Duration::from_secs(2));
        let _ = tokio::time::timeout_at(until, desktop.finish_files()).await;
    }
}
