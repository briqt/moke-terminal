// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use command::Command;

impl Window {
    pub(super) fn preview(&mut self, scope: Scope, key: Key) -> Result<()> {
        let pane = scope.pane;
        if self.viewers.contains_key(&pane) {
            return Err("files.busy");
        }
        let viewer = Viewer::open(&mut self.browser, scope, &key, self.now)?;
        let effect = viewer.show();
        self.viewers.insert(pane, viewer);
        if let Some(action) = effect {
            self.preview_effect(pane, action);
        }
        Ok(())
    }
    pub(super) fn viewer_command(&mut self, pane: PaneId, cmd: Command) -> Result<()> {
        let viewer = self.viewers.get_mut(&pane).ok_or(STALE)?;
        match cmd {
            Command::Back => self.close_preview(pane),
            Command::Reload => {
                let effects = viewer.reload(&mut self.browser)?;
                self.app.clear_content(pane);
                self.pending
                    .retain(|_, (p, kind)| *p != pane || !matches!(kind, Pending::ConfirmImage));
                for effect in effects {
                    self.preview_effect(pane, effect);
                }
            }
            _ => return Err(INVALID),
        }
        Ok(())
    }
    pub(super) fn close_preview(&mut self, pane: PaneId) {
        if let Some(mut viewer) = self.viewers.remove(&pane) {
            let (effect, events) = viewer.close(&mut self.browser, self.now);
            self.app.clear_content(pane);
            self.pending
                .retain(|_, (p, kind)| *p != pane || !matches!(kind, Pending::ConfirmImage));
            if let Some(effect) = effect {
                self.preview_effect(pane, effect);
            }
            self.emit(pane, json!({"kind":"preview","closed":true}));
            self.display(events);
        }
    }
    pub(super) fn preview_effect(&mut self, pane: PaneId, effect: PreviewAction) {
        match effect {
            PreviewAction::Cancel(id) => {
                self.pending.remove(&id);
                self.work(Work::Cancel(id));
                return;
            }
            PreviewAction::Release(token) => {
                self.work(Work::Release(token));
                return;
            }
            _ => (),
        }
        let viewer = &self.viewers[&pane];
        let mut value = json!({"kind":"preview","name":events::label(&viewer.file.item.name),"size":viewer.size,
            "key":events::key(&viewer.file.item.name),"sizeLabel":viewer.size.map(text::bytes),
            "modified":viewer.file.detail.modified,"mode":viewer.file.detail.mode,"changed":viewer.changed});
        match effect {
            PreviewAction::Read {
                id,
                offset,
                limit,
                image,
                confirmed,
            } => {
                value["loading"] = true.into();
                // Show can replay the placeholder, never the read.
                if let std::collections::hash_map::Entry::Vacant(entry) = self.pending.entry(id) {
                    entry.insert((pane, Pending::Preview));
                    self.out.work.push(Work::Preview {
                        id,
                        file: Box::new(viewer.file.clone()),
                        offset,
                        limit,
                        image,
                        confirmed,
                    });
                }
            }
            PreviewAction::ConfirmImage(id) => {
                self.pending.insert(id, (pane, Pending::ConfirmImage));
                let (title, cancel, open) = text::confirm_image(viewer.size.unwrap_or(0), self.zh);
                value["confirm"] = json!({"request":id,"title":title,"buttons":[
                    presentation::choice("cancel",cancel), presentation::choice("preview",open)]});
            }
            PreviewAction::Display(content) => {
                value["note"] = json!(text::preview_note(&content, self.zh));
                value["type"] = match &content {
                    Content::Text {
                        encoding,
                        offset,
                        bytes,
                    } => {
                        let breaks = presentation::display_breaks(bytes, encoding);
                        if !breaks.is_empty() {
                            value["breaks"] = json!(breaks);
                        }
                        value["offset"] = (*offset).into();
                        value["encoding"] =
                            message::text(encoding, self.zh).unwrap_or(encoding).into();
                        "text"
                    }
                    Content::Image(_) | Content::Stored(_) => "image",
                    Content::Info => "info",
                }
                .into();
                value["content"] = self.app.present(pane, &self.browser, content).into();
            }
            PreviewAction::Changed => (),
            PreviewAction::Error(code) => value["error"] = events::message(code, self.zh),
            PreviewAction::Cancel(_) | PreviewAction::Release(_) => unreachable!(),
        }
        if viewer.changed {
            let code = if self.browser.binding(pane) != Some(&viewer.file.binding) {
                "files.disconnected"
            } else {
                "files.fileChanged"
            };
            value["change"] = events::message(code, self.zh);
        }
        value["line"] = presentation::preview_line(&value, self.zh);
        self.emit(pane, value);
    }

    pub(super) fn open_file(&mut self, scope: Scope, key: Key, handler: Option<u64>) -> Result<()> {
        let file = if let Some(viewer) = self.viewers.get(&scope.pane) {
            if viewer.file.item.name != key || !viewer.file.current(&self.browser) {
                return Err(STALE);
            }
            viewer.file.clone()
        } else {
            File::capture(&self.browser, scope, &key)?
        };
        if let Identity::Local(item) = file.item.identity {
            return self.native(scope.pane, Native::Open(item, handler), Pending::Native);
        }
        let CopyAction::ExportReadOnly { id, name } =
            self.copies.export(&mut self.browser, &file)?
        else {
            unreachable!()
        };
        self.pending
            .insert(id, (scope.pane, Pending::Export(handler)));
        self.work(Work::Export {
            id,
            file: Box::new(file),
            name,
        });
        Ok(())
    }
    pub(super) fn copy_effect(&mut self, pane: PaneId, effect: CopyAction, handler: Option<u64>) {
        match effect {
            CopyAction::Launch { request, token } => {
                let Some(binding) = self.browser.binding(pane).cloned() else {
                    for action in self.copies.launched(request, false) {
                        self.copy_effect(pane, action, None);
                    }
                    return;
                };
                let id = self.register(pane, Pending::Launch(request));
                self.work(Work::Native {
                    id,
                    pane,
                    binding,
                    action: Native::Launch(token, handler),
                });
            }
            CopyAction::Release(token) => self.work(Work::Release(token)),
            CopyAction::Cancel(id) => {
                self.pending.remove(&id);
                self.work(Work::Cancel(id));
            }
            CopyAction::Notice(code) => self.notice(pane, code),
            CopyAction::ExportReadOnly { .. } | CopyAction::CleanAbandoned => unreachable!(),
        }
    }
}
