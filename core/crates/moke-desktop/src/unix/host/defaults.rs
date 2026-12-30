// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    open::Found,
    work::{blocking, guarded},
    *,
};

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    /// Read after any queued preference writes. A slow keyring or configuration lookup
    /// must not keep the settings queue or another explicit shell waiting.
    pub(super) fn open_default(&self, c: &Command) {
        let files = self.options.files.clone();
        let known = self.options.data.clone();
        let (view, id, tx) = (c.view, c.id, self.tx.clone());
        let catalog = self.desktop.catalog.clone();
        let networks = self.desktop.networks.clone();
        let access = self.data.clone();
        let launch = self.prepare_shell(&c.args);
        self.settings.push(async move {
            let data = blocking(move || files.settings()).await.unwrap_or(known);
            let target = data["defaultShell"].clone();
            tokio::spawn(async move {
                let source = target.clone();
                let found = guarded(async move {
                    if crate::remote::remote_default(&source).is_some() {
                        match catalog.resolve_default(&source).await {
                            Ok(host) => {
                                if host.target.network.is_some() {
                                    network::ensure(&networks, access).await?;
                                    networks.check_host(&host.target).await?;
                                }
                                return Ok(Found::Host(Box::new(host)));
                            }
                            Err("missing") => (),
                            Err(code) => return Err(code),
                        }
                    }
                    launch(data).await.map(Found::Shell)
                })
                .await;
                let _ = tx.send(Work::Default(view, id, target, found)).await;
            });
        });
    }

    pub(super) async fn default_ready(
        &mut self,
        view: u64,
        id: u64,
        target: Value,
        found: Result<Found>,
    ) {
        let Some(s) = self
            .starting
            .get_mut(&view)
            .filter(|s| s.id == id && !s.cancel.load(Ordering::Acquire))
        else {
            return;
        };
        match &found {
            Ok(Found::Host(host)) => s.reference = host.card.clone(),
            Ok(Found::Shell(shell)) if !target.is_null() && target != shell.shell => {
                self.shared.events.notify(
                    view,
                    "fallback",
                    json!({"name":shell.name,"remote":target.is_object()}),
                );
            }
            Err(_) if target.is_object() => s.reference = json!({"default":target}),
            _ => (),
        }
        self.found(view, id, found).await;
    }
}
