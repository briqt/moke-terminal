// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::operations::{self, Source};

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn copy_shell(&self, args: &mut Value) -> Result<()> {
        let id = args["duplicate"].as_u64().ok_or("invalid")?;
        let source = self.panes.get(&id).filter(|p| {
            !self.hidden.contains_key(&id)
                && args.get("sourceAttempt").is_none_or(|a| *a == p.attempt)
        });
        operations::open_from(
            args,
            source.map(|p| Source {
                remote: p.remote.is_some(),
                shell: p.shell.as_deref(),
            }),
        )?;
        args["after"] = id.into();
        Ok(())
    }

    pub(super) async fn close_tab(&mut self, c: Command) -> Result<Reply> {
        let view = c.view;
        let other = self
            .panes
            .keys()
            .any(|id| *id != view && !self.hidden.contains_key(id))
            || self.failed.keys().any(|id| *id != view);
        let undo = operations::can_defer(
            self.hidden.get(&view).copied(),
            other,
            c.args["requireUndo"] == true,
        )?;
        if let Some(p) = self.panes.get_mut(&view) {
            if let Some(l) = p.link().filter(|l| l.enabled && !l.pending()).cloned() {
                let token = c.args["closeToken"].as_str().ok_or("stale")?;
                if c.args["attempt"] != p.attempt
                    || !p.proof.take().is_some_and(|proof| proof.accepts(token, &l))
                {
                    return Err("stale");
                }
            }
            if undo
                && p.opening.is_none()
                && !self.starting.contains_key(&view)
                && !self.chosen_for(view)
            {
                let p = self.panes.get_mut(&view).unwrap();
                let events = &self.shared.events;
                p.stop_paste(events).await;
                p.close_find(self.active.binding, events).await;
                if self.active.view == view {
                    p.show(false, self.active.binding, self.size).await;
                    self.active.view = 0;
                    self.clear_screen();
                }
                self.hidden.insert(view, operations::deadline());
                events.notify(view, "hidden", Value::Null);
                return Ok(Reply::Now(Some(json!({"undo":true}))));
            }
        }
        if self.remove(view, "closed", Some(c.id)).await {
            Ok(Reply::Later)
        } else {
            Err("missing")
        }
    }

    pub(super) fn undo_close(&mut self, view: u64) -> Result<Reply> {
        operations::undo(self.hidden.get(&view).copied())?;
        let p = self.panes.get_mut(&view).ok_or("expired")?;
        self.hidden.remove(&view);
        self.shared.events.notify(view, "reopened", Value::Null);
        p.last = Value::Null;
        p.publish(&self.shared.events);
        Ok(Reply::Now(None))
    }

    pub(super) async fn expire_tabs(&mut self) {
        let now = Instant::now();
        while let Some((&id, _)) = self.hidden.iter().find(|(_, at)| **at <= now) {
            self.remove(id, "closed", None).await;
        }
    }
}
