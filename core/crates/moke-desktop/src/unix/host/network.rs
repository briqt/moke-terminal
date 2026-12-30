// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::network::{self, Networks};

/// A restored session can be the first user of a network. Only the owner
/// that wins the open acquires the profile lock.
pub(super) async fn ensure(networks: &Networks, data: Access) -> Result<()> {
    match networks.active() {
        Ok(_) => Ok(()),
        Err("NOT_INITIALIZED") => match networks.open(move || data.options()).await {
            Err("busy") => networks.active().map(drop),
            Err("read") => Err("networkRead"),
            result => result,
        },
        Err(code) => Err(code),
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn network(&self, c: Command) {
        let shared = self.shared.clone();
        let data = self.data.clone();
        let catalog = self.desktop.catalog.clone();
        let networks = self.desktop.networks.clone();
        // In particular watch(false) cannot overtake watch(true) on a slow unlock.
        self.directory.push(async move {
            let id = c.id;
            let deadline = shared.deadline();
            let result = work::guarded(async move {
                if c.cancel.load(Ordering::Acquire) {
                    return Err("cancelled");
                }
                if matches!(
                    c.op,
                    Op::NetworkSave | Op::NetworkDelete | Op::NetworkLogout | Op::NetworkDevices
                ) || c.op == Op::NetworkWatch && c.args["on"] == true
                {
                    ensure(&networks, data.clone()).await?;
                }
                let command = network::Command {
                    op: c.op,
                    args: &c.args,
                    secret: c.password,
                    cancelled: &c.cancel,
                };
                networks
                    .command(&catalog, command, deadline, move || data.options())
                    .await
                    .map(Some)
            })
            .await;
            shared.events.complete(id, result);
        });
    }

    pub(super) async fn evict_networks(&mut self) {
        let views = self
            .panes
            .values()
            .filter(|p| {
                p.remote
                    .as_ref()
                    .is_some_and(|(login, _)| self.desktop.networks.revoked(&login.host))
            })
            .map(|p| p.view)
            .collect::<Vec<_>>();
        for view in views {
            self.remove(view, "ROUTE_CHANGED", None).await;
        }
    }
}
