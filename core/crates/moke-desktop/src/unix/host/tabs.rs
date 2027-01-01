// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Apply a lifetime change before touching the corresponding connection.
use super::*;
use crate::{
    layout::{self, Change},
    session::list::Place,
};

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn change(&mut self, change: Change, folded: &Value) -> Result<Value> {
        let removing = matches!(change, Change::Close { .. } | Change::Remove(_));
        let places = if removing {
            self.sections
                .last()
                .iter()
                .flat_map(|s| {
                    let host = s["host"].as_str().unwrap_or("");
                    let folded = folded
                        .as_array()
                        .is_some_and(|v| v.iter().any(|h| h == host));
                    s["views"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64)
                        .map(move |view| Place { view, host, folded })
                })
                .collect()
        } else {
            Vec::new()
        };
        let rev = self.workspace.revision();
        let out = self
            .workspace
            .apply(rev, self.layout.selected, change, &places)
            .map_err(|e| match e {
                layout::Error::Last => "last",
                layout::Error::Missing => "missing",
                layout::Error::Expired => "expired",
                layout::Error::Duplicate => "already_open",
                _ => "invalid",
            })?;
        self.layout.selected = out.current;
        // Exit and hidden precede the next coalesced snapshot. Only a
        // surviving sibling takes precedence over the UI's folded order.
        Ok(if removing {
            json!({"tabClosed":out.tab_closed,"current":out.current,"recipients":out.recipients})
        } else {
            Value::Null
        })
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
        let (revision, change) = layout::split_request(args, view)?;
        let Change::Split { frame, .. } = change else {
            unreachable!()
        };
        let cell = layout::size(&args["cell"])?;
        let chrome = layout::size(&args["chrome"])?;
        let cell_width = u16::try_from(cell.width).map_err(|_| layout::Error::Invalid)?;
        let cell_height = u16::try_from(cell.height).map_err(|_| layout::Error::Invalid)?;
        let out = self
            .workspace
            .apply(revision, self.layout.selected, change, &[])?;
        self.layout.selected = out.current;
        let tab = self.workspace.tab(view).ok_or(layout::Error::Missing)?;
        let geometry = frame.view(tab);
        let (_, rect) = geometry
            .panes()
            .iter()
            .find(|(id, _)| *id == view)
            .ok_or(layout::Error::Missing)?;
        Ok(Size {
            cols: (rect.width().saturating_sub(chrome.width) / cell.width).clamp(2, 1024) as u16,
            rows: (rect.height().saturating_sub(chrome.height) / cell.height).clamp(2, 1024) as u16,
            cell_width,
            cell_height,
        })
    }

    pub(super) fn send_tabs(&mut self) {
        if self.high == 0 && !self.layout.loaded() {
            return;
        }
        if let Some(snapshot) = self.workspace.event_since(self.delivered)
            && self.shared.events.enqueue(0, "tabs", snapshot)
        {
            self.delivered = Some(self.workspace.revision());
        }
    }
}

#[cfg(test)]
#[path = "tab_tests.rs"]
mod tests;
