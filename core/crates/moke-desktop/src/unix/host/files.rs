// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Supply Unix pane state and retain retiring terminals until the shared
//! file host has received every outstanding mutation receipt.
#[cfg(test)]
mod tests;

use super::{Command, Host, Pane, Reply, Result, Shared, Wake, Window};
use crate::file_panel::host::{self, Content, Observation, Sink, Source};
pub(super) use host::{Bridge, Data, Message, next, reap};
use moke_kernel::{control::OperationId, rules::Stage};
use std::path::PathBuf;
#[cfg(any(target_os = "macos", test))]
use std::{os::unix::ffi::OsStrExt, sync::Arc};

impl<W: Wake + Send + Sync + 'static> Sink for Shared<W> {
    type Wake = W;
    fn events(&self) -> &crate::protocol::Events<W> {
        &self.events
    }
}

impl Pane {
    fn observation<'a>(&'a self, home: &'a str, instance: u64, input: bool) -> Observation<'a> {
        let (source, cwd) = if let Some((login, _)) = &self.remote {
            let ready = (self.stage == Stage::Ready).then_some((
                OperationId {
                    instance,
                    serial: self.attempt,
                },
                &self.session,
            ));
            let cwd = if self.remote_name.is_empty() {
                self.status.remote_place()
            } else {
                self.row
                    .pane
                    .as_ref()
                    .and_then(|r| r.path.as_deref())
                    .unwrap_or("")
            };
            (
                Source::Remote {
                    login,
                    ready,
                    disconnected: self.stage.terminal(),
                },
                cwd,
            )
        } else {
            (Source::Local { home: Some(home) }, self.status.place())
        };
        Observation {
            source,
            view: self.view,
            cwd,
            label: &self.name,
            busy: !self.status.program().is_empty(),
            shell: input.then(|| {
                self.paste_shell
                    .clone()
                    .unwrap_or(crate::local_shell::PasteShell::Posix)
            }),
        }
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    fn file_input(&self) -> bool {
        self.input_target(self.current)
            .is_ok_and(|p| p.stage == Stage::Ready && !p.composing)
    }
    pub(super) fn sync_files(&mut self) {
        // Restore and tab changes select a pane before the renderer has a
        // binding. Never borrow a visible sibling's surface for that pane.
        let focused = self.current.view;
        let current = self
            .layout
            .selected
            .or_else(|| (focused != 0).then_some(focused));
        let input = self.file_input();
        let Some(files) = &mut self.files else { return };
        let visible = current == Some(focused)
            && !self.shared.covered()
            && !self.hidden.contains_key(&focused)
            && self.panes.get(&focused).is_some_and(|p| p.context.visible);
        for p in self.panes.values() {
            if p.view != crate::protocol::PREVIEW {
                files.observe(p.observation(
                    &self.home,
                    self.desktop.port.instance(),
                    Some(p.view) == current && visible && input,
                ));
            }
        }
        let active = self.shared.activity.lock().unwrap().window;
        files.present_window(current, visible, active, self.locale.starts_with("zh"));
    }
    pub(super) fn file_message(&mut self, message: Message) {
        let current = self.current.view;
        let input = self.file_input();
        if let Some(files) = &mut self.files {
            for view in files.handle(self.desktop, message, |pane| current == pane && input) {
                if let Some((p, command)) = self.file_endings.remove(&view) {
                    self.retire(p, command);
                }
            }
        }
    }
    pub(super) fn file_command(&mut self, c: Command) -> Result<Reply> {
        let f = self.files.as_mut().ok_or("unsupported")?;
        match f.command(c.id, c.view, c.args, c.cancel)? {
            host::Reply::Now(value) => Ok(Reply::Now(value)),
            host::Reply::Later => Ok(Reply::Later),
        }
    }
    pub(super) fn files_before_close(&mut self, c: &Command) -> Result<Option<Reply>> {
        let Some(f) = &mut self.files else {
            return Ok(None);
        };
        Ok(f.before_close(c.id, c.view)?
            .map(|value| Reply::Now(Some(value))))
    }
    pub(super) fn files_reopened(&mut self, pane: u64) {
        if let Some(f) = &mut self.files {
            f.reopen(pane);
        }
    }
    pub(super) fn files_end(&mut self, pane: Pane, command: Option<u64>) {
        if self.files.as_mut().is_some_and(|f| f.remove(pane.view)) {
            self.file_endings.insert(pane.view, (pane, command));
        } else {
            self.retire(pane, command);
        }
    }
    pub(super) async fn close_files(&mut self) {
        for (pane, cmd) in std::mem::take(&mut self.file_endings).into_values() {
            self.retire(pane, cmd);
        }
        if let Some(f) = self.files.take() {
            f.finish(self.desktop, self.shared.deadline()).await;
        }
    }
}
impl<W: Wake + Send + Sync + 'static> Host<W> {
    /// Text and image bytes remain in Rust until retrieved. A stored image
    /// or a launch token instead identifies a private read-only path.
    pub fn file_content(&self, view: u64, id: u64) -> Option<Content> {
        self.shared.files.get()?.content(view, id)
    }
    pub fn file_copy(&self, view: u64, token: u64) -> Option<PathBuf> {
        self.shared.files.get()?.copy(view, token)
    }
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn file_bytes(&self, view: u64, id: u64, copy: bool) -> Option<(Arc<[u8]>, bool)> {
        let path = |token| {
            Some((
                Arc::from(self.file_copy(view, token)?.as_os_str().as_bytes()),
                true,
            ))
        };
        if copy {
            return path(id);
        }
        match self.file_content(view, id)? {
            Content::Text { bytes, .. } | Content::Image(bytes) => Some((bytes, false)),
            Content::Info => None,
            Content::Stored(token) => path(token),
        }
    }
}
