// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn telnet_coding(&mut self, command: &Command) -> Result<Reply> {
        let pane = self.panes.get_mut(&command.view).ok_or("missing")?;
        if pane.stage.terminal() {
            return Err("closed");
        }
        let (login, _) = pane.remote.as_ref().ok_or("unsupported")?;
        login.configure_telnet(&pane.session, &command.args)?;
        pane.publish(&self.shared.events);
        Ok(Reply::Now(None))
    }

    pub(super) fn login_control(&self, command: Command) -> Result<Reply> {
        let pane = self
            .panes
            .get(&command.view)
            .filter(|p| p.stage == Stage::Ready && command.args["attempt"] == p.attempt)
            .ok_or("stale")?;
        let (login, _) = pane
            .remote
            .as_ref()
            .filter(|(l, _)| l.host.uses_mosh())
            .ok_or("stale")?;
        let login = login.clone();
        let session = pane.session.clone();
        let shared = self.shared.clone();
        tokio::spawn(async move {
            let result = login
                .login_control(&session, command.id, command.cancel)
                .await;
            shared.events.finish(command.id, result);
        });
        Ok(Reply::Later)
    }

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
