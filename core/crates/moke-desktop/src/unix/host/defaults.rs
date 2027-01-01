// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    open::Found,
    work::{blocking, guarded},
    *,
};

pub(super) struct DefaultTarget {
    target: Value,
    name: String,
}

pub(super) fn shell_name(id: &str) -> &str {
    id.strip_prefix("unix:")
        .and_then(|path| path.rsplit('/').next())
        .unwrap_or_default()
}

impl DefaultTarget {
    fn from_settings(data: &Value) -> Self {
        // Keep the label from the same read as the target, even when settings
        // change while the catalog is being queried.
        let target = &data["defaultShell"];
        let name = target["sshConfig"]
            .as_str()
            .or_else(|| data["defaultHostName"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| target.as_str().map(shell_name))
            .unwrap_or_default();
        Self {
            target: target.clone(),
            name: name.to_owned(),
        }
    }
}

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
        let directory = c.args["directory"].is_string();
        self.settings.push(async move {
            let mut data = blocking(move || files.settings()).await.unwrap_or(known);
            // A directory on this computer never targets a remote host.
            // Retain a local default so a missing installation is still reported.
            if directory && data["defaultShell"].is_object() {
                data["defaultShell"] = Value::Null;
            }
            let target = DefaultTarget::from_settings(&data);
            tokio::spawn(async move {
                let source = target.target.clone();
                let found = guarded(async move {
                    if crate::remote::remote_default(&source).is_some() {
                        match catalog.resolve_default(&source).await {
                            Ok(host) => return Found::remote(host, &networks, access).await,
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
        DefaultTarget { target, name }: DefaultTarget,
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
                    json!({"name":shell.name,"remote":target.is_object(),"missing":name}),
                );
            }
            Err(_) if target.is_string() => s.reference = target,
            Err(_) if target.is_object() => {
                // This is display information only. A retry must resolve the original identity.
                // An entry of the configuration goes by its alias as long as it isn't found.
                let alias = target["sshConfig"].as_str().unwrap_or_default();
                let (source, id) = match target["host"].as_str() {
                    Some(id) => ("saved", id.to_owned()),
                    None => ("config", format!("config-alias:{alias}")),
                };
                let mut card = json!({"source":source,"id":id,"name":name});
                self.shared
                    .events
                    .notify(view, "resolvedHost", card.clone());
                card["default"] = target;
                s.reference = card;
            }
            _ => (),
        }
        self.found(view, id, found).await;
    }
}
