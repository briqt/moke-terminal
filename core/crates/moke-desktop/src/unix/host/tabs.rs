// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Apply a lifetime change before touching the corresponding connection.
use super::*;
use crate::layout::{self, Change};

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn change(&mut self, change: Change, folded: &Value) -> Result<Value> {
        layout::change(
            &mut self.workspace,
            &mut self.layout.selected,
            &self.sections,
            change,
            folded,
        )
    }

    /// Redirect a temporary selection without reclaiming focus from
    /// a different tab selected while the request was in flight.
    pub(super) fn redirect(&mut self, view: u64, actual: u64) {
        if self.layout.selected == Some(view)
            && let Some(tab) = self.workspace.tab(actual)
        {
            self.layout.selected = Some(tab.visible(Some(actual)));
        }
    }

    pub(super) async fn layout_command(&mut self, c: &Command) -> Result<Reply> {
        match layout::apply(&mut self.workspace, self.layout.selected, &c.args) {
            Ok(reply) => {
                self.layout.selected = reply["current"].as_u64();
                if self
                    .workspace
                    .tab(self.current.view)
                    .is_some_and(|t| t.visible(Some(self.current.view)) != self.current.view)
                {
                    self.leave_current().await;
                }
                Ok(Reply::Now(Some(reply)))
            }
            Err(error) => {
                self.shared.events.layout_error(c.id, error);
                Ok(Reply::Later)
            }
        }
    }

    /// Split admission and the initial terminal size use the same frame.
    pub(super) fn split(
        &mut self,
        view: u64,
        args: &Value,
    ) -> std::result::Result<Size, layout::Error> {
        layout::split(&mut self.workspace, &mut self.layout.selected, view, args)
    }

    pub(super) fn send_tabs(&mut self) {
        if self.high == 0 && !self.layout.loaded() {
            return;
        }
        self.shared
            .events
            .send_tabs(&self.workspace, &mut self.delivered);
    }
}

#[cfg(test)]
#[path = "tab_tests.rs"]
mod tests;
