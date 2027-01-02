// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Supply terminal state and a wake channel to the desktop file host. Keep
//! a closing view alive until its outstanding work releases the session.
use super::{Hub, Job, Kernel, PREVIEW, Result, Shared, View};
use moke_desktop::{
    file_panel::host::{self, Bridge, Content, Observation, Source},
    protocol::Events,
};
use moke_domain::local_shell::PasteShell;
use serde_json::Value;
use std::{
    collections::HashMap,
    os::windows::ffi::OsStrExt,
    sync::{Arc, atomic::Ordering},
};
use tokio::time::Instant;

#[cfg(all(test, debug_assertions))]
mod tests;

impl host::Sink for Shared {
    type Wake = crate::Wake;
    fn events(&self) -> &Events<Self::Wake> {
        &self.events
    }
}

pub(crate) struct Data(host::Data);
impl Data {
    pub(crate) fn content(&self, view: u64, id: u64, launch: bool) -> Option<(Arc<[u8]>, bool)> {
        let path = |token| {
            let path = self.0.copy(view, token)?;
            let bytes: Vec<_> = path
                .as_os_str()
                .encode_wide()
                .flat_map(u16::to_le_bytes)
                .collect();
            Some((Arc::from(bytes), true))
        };
        if launch {
            return path(id);
        }
        match self.0.content(view, id)? {
            Content::Image(bytes) | Content::Text { bytes, .. } => Some((bytes, false)),
            Content::Stored(token) => path(token),
            Content::Info => None,
        }
    }
}

pub(super) struct Files {
    pub(super) bridge: Option<Box<Bridge<Shared>>>,
    pub(super) zh: bool,
    pub(super) paths: HashMap<u64, String>,
    retiring: Vec<View>,
}

impl View {
    fn can_insert(&self) -> bool {
        self.can_paste()
            && self.in_sight
            && self.phase == "ready"
            && !self.pasting()
            && self.preedit.is_empty()
            && !self.window_lease.load(Ordering::Acquire)
            && self
                .login
                .as_ref()
                .is_none_or(|l| self.stage == "ready" && !l.invalidated())
            && self
                .link
                .as_ref()
                .is_none_or(|link| !link.enabled || link.pane_sample() == self.pane_sample())
    }
    fn observe_files<'a>(
        &'a self,
        paths: &'a HashMap<u64, String>,
        current: bool,
    ) -> Observation<'a> {
        let remote = self.login.as_ref();
        let (source, cwd) = if let Some(login) = remote {
            let disconnected = matches!(self.phase, "ended" | "failed") || login.invalidated();
            let ready = self
                .shell
                .as_ref()
                .filter(|_| !disconnected && self.phase == "ready" && self.stage == "ready")
                .map(|shell| (shell.op, &shell.session));
            let cwd = if self.destination == "remote" {
                paths.get(&self.id).map(String::as_str).unwrap_or_default()
            } else {
                self.status.remote_place()
            };
            (
                Source::Remote {
                    login,
                    disconnected,
                    ready,
                },
                cwd,
            )
        } else if let Some(host) = self.deferred_host() {
            (Source::Disconnected(&host.id), "")
        } else if self.item.get("source").is_some() || self.item.get("default").is_some() {
            (
                Source::Disconnected(self.item["id"].as_str().unwrap_or_default()),
                "",
            )
        } else {
            let home = (!self.home.is_empty()).then_some(self.home.as_str());
            (Source::Local { home }, self.status.place())
        };
        let shell = (current && self.can_insert()).then(|| {
            self.shell
                .as_ref()
                .and_then(|s| s.local.clone())
                .unwrap_or(PasteShell::Posix)
        });
        let label = self.item["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .or_else(|| self.item["address"].as_str())
            .unwrap_or("Shell");
        Observation {
            view: self.id,
            label,
            cwd,
            busy: !self.status.program().is_empty(),
            shell,
            source,
        }
    }
}

pub(super) async fn next(files: &Option<Box<Files>>) -> host::Message {
    match files {
        Some(f) => host::next(&f.bridge).await,
        None => std::future::pending().await,
    }
}

impl Hub {
    pub(in crate::worker) fn start_files(&mut self, k: &mut Kernel) {
        let Some(bridge) = Bridge::start(
            &mut k.0,
            &self.shared,
            crate::preferences::test_home(),
            false,
            || moke_desktop::windows::downloads().unwrap_or_default(),
            || {
                use moke_desktop::windows::storage::Storage;
                match crate::preferences::test_home() {
                    Some(profile) => Storage::open_profile(&profile),
                    None => Storage::open(),
                }
                .ok()
                .map(std::sync::Arc::new)
            },
        ) else {
            return;
        };
        let _ = self.shared.files.set(Data(bridge.data()));
        self.files = Some(Box::new(Files {
            bridge: Some(bridge),
            zh: false,
            paths: Default::default(),
            retiring: vec![],
        }));
    }

    pub(super) fn file_bridge(&mut self) -> Option<&mut Bridge<Shared>> {
        self.files.as_mut()?.bridge.as_deref_mut()
    }
    pub(super) fn sync_files(&mut self) {
        let Some(f) = self.files.as_mut() else { return };
        let Some(bridge) = f.bridge.as_mut().filter(|b| b.available()) else {
            return;
        };
        let selected = (self.current != 0 && self.current != PREVIEW).then_some(self.current);
        let mut visible = false;
        for v in &self.views {
            if v.id == PREVIEW || v.removed || v.phase == "new" {
                continue;
            }
            let current = selected == Some(v.id)
                && v.visible()
                && v.in_sight
                && !v.departed.load(Ordering::Acquire);
            visible |= current;
            bridge.observe(v.observe_files(&f.paths, current));
        }
        bridge.present(
            selected,
            visible,
            !self.shared.window_lease().load(Ordering::Acquire),
            f.zh,
        );
    }
    pub(super) fn files_command(&mut self, c: Job) -> Result<Option<Value>> {
        let bridge = self.file_bridge().ok_or("unsupported")?;
        match bridge.command(c.id, c.view, c.args, c.cancel)? {
            host::Reply::Now(data) => Ok(Some(data.unwrap_or_default())),
            host::Reply::Later => Ok(None),
        }
    }
    pub(super) async fn files_update(&mut self, k: &Kernel, message: host::Message) {
        let Some(f) = self.files.as_mut() else { return };
        let Some(bridge) = f.bridge.as_mut() else {
            return;
        };
        let retired = bridge.handle(&k.0, message, |pane| {
            pane == self.current && self.views.iter().any(|v| v.id == pane && v.can_insert())
        });
        for pane in retired {
            if let Some(i) = f.retiring.iter().position(|v| v.id == pane) {
                f.retiring.swap_remove(i).discard(k).await;
            }
        }
    }
    pub(super) async fn finish_files(&mut self, k: &Kernel, deadline: Instant) {
        if let Some(mut f) = self.files.take() {
            if let Some(bridge) = f.bridge.take() {
                bridge.finish(&k.0, deadline).await;
            }
            self.views.append(&mut f.retiring);
        }
    }
}

impl Files {
    pub(super) async fn retire(&mut self, k: &Kernel, mut view: View) {
        self.paths.remove(&view.id);
        if self.bridge.as_mut().is_some_and(|b| b.remove(view.id)) {
            self.retiring.push(view);
        } else {
            view.discard(k).await;
        }
    }
}
