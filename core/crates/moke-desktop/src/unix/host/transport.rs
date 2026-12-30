// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) async fn transport_event(&self, command: &Command) -> Result<Reply> {
        let sessions = self.panes.values().filter_map(|pane| {
            let (login, _) = pane.remote.as_ref()?;
            Some((login, &pane.session))
        });
        self.desktop
            .transport_event(command.args["kind"] == "resume", sessions)
            .await?;
        Ok(Reply::Now(None))
    }
}
