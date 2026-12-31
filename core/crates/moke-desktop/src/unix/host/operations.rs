// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::operations::{self, Source};

impl<W> Window<'_, W> {
    /// Keep live sessions in the transport order until expiry, but never offer
    /// one that the user has closed as a destination or as a source.
    pub(super) fn visible_panes(&self) -> impl Iterator<Item = &Pane> {
        self.panes
            .values()
            .filter(|p| !self.hidden.contains_key(&p.view))
    }

    pub(super) fn visible_pane(&self, view: u64) -> Option<&Pane> {
        self.panes
            .get(&view)
            .filter(|_| !self.hidden.contains_key(&view))
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn copy_shell(&self, args: &mut Value) -> Result<()> {
        let id = args["duplicate"].as_u64().ok_or("invalid")?;
        let source = self
            .visible_pane(id)
            .filter(|p| args.get("sourceAttempt").is_none_or(|a| *a == p.attempt));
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
        let reversible = self.visible_pane(view).is_some_and(|p| p.opening.is_none())
            && !self.starting.contains_key(&view)
            && !self.chosen_for(view);
        let other = self
            .visible_panes()
            .any(|p| p.view != view && p.opening.is_none())
            || self.failed.keys().any(|id| *id != view);
        let undo = operations::can_defer(
            self.hidden.get(&view).copied(),
            other,
            c.args["requireUndo"] == true && reversible,
        )? && reversible;
        if let Some(p) = self.panes.get_mut(&view) {
            if let Some(l) = p.link().filter(|l| l.enabled && !l.pending()).cloned() {
                let token = c.args["closeToken"].as_str().ok_or("stale")?;
                if c.args["attempt"] != p.attempt
                    || !p.proof.take().is_some_and(|proof| proof.accepts(token, &l))
                {
                    return Err("stale");
                }
            }
            if undo {
                if let Some(l) = p.link() {
                    l.visibility(&self.desktop.port, false, false).await;
                }
                let events = &self.shared.events;
                // Complete the cancellation while the row can still receive its reply.
                // This also covers a spawned login that has not registered its prompt yet.
                if let Some((id, weak)) = p.control_request.take()
                    && let Some(cancel) = weak.upgrade()
                    && let Some((login, _)) = &p.remote
                {
                    cancel.store(true, Ordering::Release);
                    login.cancel_control();
                    events.finish(id, Err("cancelled"));
                }
                self.finish_input(view, paste::End::Stop).await;
                let p = self.panes.get_mut(&view).ok_or("missing")?;
                p.close_find(self.active.binding, events).await;
                if self.active.view == view {
                    p.session.moved_on();
                    p.show(false, self.active.binding, self.size).await;
                    self.active.view = 0;
                    self.clear_screen();
                }
                self.hidden.insert(view, operations::deadline());
                self.cancel_choices(false).await;
                for other in self.panes.values_mut() {
                    other.status.changed = true;
                }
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
        if p.remote
            .as_ref()
            .is_some_and(|(login, _)| self.desktop.networks.revoked(&login.host))
        {
            return Err("expired");
        }
        self.hidden.remove(&view);
        self.shared.events.notify(view, "reopened", Value::Null);
        p.status.changed = true;
        p.last = Value::Null;
        p.publish(&self.shared.events);
        if let Some((login, _)) = &p.remote
            && !p.stage.terminal()
        {
            login.repeat_control_notice();
        }
        Ok(Reply::Now(None))
    }

    pub(super) async fn expire_tabs(&mut self) {
        let now = Instant::now();
        while let Some((&id, _)) = self.hidden.iter().find(|(_, at)| **at <= now) {
            self.remove(id, "closed", None).await;
        }
    }
}
