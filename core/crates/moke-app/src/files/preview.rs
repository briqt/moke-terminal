// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Binding, Browser, Detail, Directory, Event, Interaction, Item, Key, SameFile, Scope};
use moke_domain::{
    EntryKind,
    files::{self, Preview},
    split::PaneId,
};
use std::{collections::HashMap, sync::Arc, time::Duration};

#[derive(Clone, Debug)]
pub struct File<D, I> {
    pub scope: Scope,
    pub binding: Binding,
    pub directory: Directory<D>,
    pub item: Item<I>,
    pub detail: Detail,
}

impl<D: Eq + Clone, I: Eq + Clone> File<D, I> {
    pub fn capture(
        browser: &Browser<D, I>,
        scope: Scope,
        name: &Key,
    ) -> Result<Self, &'static str> {
        if browser.visible() != Some(scope) {
            return Err("files.stale");
        }
        let binding = browser.binding(scope.pane).ok_or("files.stale")?;
        if let Some(code) = binding.unavailable() {
            return Err(code);
        }
        let detail = browser
            .listing(scope)
            .and_then(|l| l.get(name))
            .and_then(|e| e.row.detail.clone())
            .ok_or("files.attributesRead")??;
        let item = browser.item(scope, name)?;
        if detail.link_directory || (item.kind == EntryKind::Directory && !detail.package) {
            return Err("files.expectedFile");
        }
        Ok(Self {
            scope,
            binding: binding.clone(),
            directory: browser.directory(scope).ok_or("files.stale")?.clone(),
            item,
            detail,
        })
    }

    pub fn current(&self, browser: &Browser<D, I>) -> bool {
        let Some(scope) = browser.scope(self.scope.pane) else {
            return false;
        };
        browser.binding(scope.pane) == Some(&self.binding)
            && browser.directory(scope) == Some(&self.directory)
            && browser
                .item(scope, &self.item.name)
                .is_ok_and(|entry| entry.identity == self.item.identity)
            && browser
                .listing(scope)
                .and_then(|l| l.get(&self.item.name))
                .and_then(|e| e.row.detail.as_ref()?.as_ref().ok())
                == Some(&self.detail)
    }
    fn mode(&self, confirmed: bool) -> Preview {
        let size = self.detail.size.unwrap_or(0);
        files::preview(
            if self.item.kind == EntryKind::Symlink {
                EntryKind::Regular
            } else {
                self.item.kind
            },
            self.detail.offline,
            &self.item.name.to_string_lossy(),
            size,
            confirmed,
            &[],
        )
    }
}

#[derive(Debug)]
pub enum Sample {
    Binary,
    /// The opened image crossed the confirmation threshold after listing.
    ConfirmImage(u64),
    Bytes {
        bytes: Arc<[u8]>,
        offset: u64,
        size: u64,
        changed: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Info,
    Text {
        bytes: Arc<[u8]>,
        offset: u64,
        encoding: &'static str,
    },
    Image(Arc<[u8]>),
    /// A read-only private image held until the viewer closes.
    Stored(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewAction {
    Read {
        id: u64,
        offset: u64,
        limit: usize,
        image: bool,
        confirmed: bool,
    },
    ConfirmImage(u64),
    Display(Content),
    Changed,
    Error(&'static str),
    Release(u64),
    Cancel(u64),
}

/// The viewport retains the old content on a change. Only an explicit reload
/// takes a new file from the browser and starts another read.
pub struct Viewer<D, I> {
    pub file: File<D, I>,
    pub changed: bool,
    pub size: Option<u64>,
    error: Option<&'static str>,
    content: Option<Content>,
    pending: Option<PreviewAction>,
    closed: bool,
}

impl<D: Clone + Eq, I: Clone + Eq + SameFile> Viewer<D, I> {
    pub fn open(
        browser: &mut Browser<D, I>,
        scope: Scope,
        name: &Key,
        now: Duration,
    ) -> Result<Self, &'static str> {
        let file = File::capture(browser, scope, name)?;
        browser.interaction(scope.pane, Interaction::Preview, true, now);
        let mut viewer = Self {
            size: file.detail.size,
            file,
            error: None,
            changed: false,
            content: None,
            pending: None,
            closed: false,
        };
        viewer.plan(browser, false);
        Ok(viewer)
    }
    fn plan(&mut self, browser: &mut Browser<D, I>, confirmed: bool) {
        let size = self.file.detail.size.unwrap_or_default();
        // Decide the range from the listing. Probe the bytes in that range,
        // including on servers where reading a prefix would fetch a whole file.
        let mode = self.file.mode(confirmed);
        let limit = match mode {
            Preview::Info => {
                self.content = Some(Content::Info);
                return;
            }
            Preview::ConfirmImage => {
                self.pending = Some(PreviewAction::ConfirmImage(browser.request()));
                return;
            }
            Preview::Tail(limit) => limit,
            Preview::Text => {
                if size == 0 {
                    1_000_000
                } else {
                    size as usize
                }
            }
            Preview::Image => size as usize,
        };
        self.pending = Some(PreviewAction::Read {
            id: browser.request(),
            offset: size.saturating_sub(limit as u64),
            limit,
            image: mode == Preview::Image,
            confirmed,
        });
    }

    pub fn show(&self) -> Option<PreviewAction> {
        self.pending
            .clone()
            .or_else(|| self.content.clone().map(PreviewAction::Display))
            .or_else(|| self.error.map(PreviewAction::Error))
            .or_else(|| self.changed.then_some(PreviewAction::Changed))
    }
    pub fn confirm(
        &mut self,
        browser: &mut Browser<D, I>,
        id: u64,
        accept: bool,
    ) -> Option<PreviewAction> {
        if self.pending != Some(PreviewAction::ConfirmImage(id)) {
            return None;
        }
        self.pending = None;
        if !self.file.current(browser)
            || browser.visible().map(|s| s.pane) != Some(self.file.scope.pane)
        {
            self.changed = true;
            return Some(PreviewAction::Changed);
        }
        if accept {
            self.plan(browser, true);
        } else {
            self.content = Some(Content::Info);
        }
        self.show()
    }

    pub fn observe(&mut self, browser: &Browser<D, I>) -> Option<PreviewAction> {
        if self.closed || self.changed || self.file.current(browser) {
            return None;
        }
        self.changed = true;
        Some(PreviewAction::Changed)
    }
    fn same_file(&self, browser: &Browser<D, I>) -> bool {
        let Some(scope) = browser.scope(self.file.scope.pane) else {
            return false;
        };
        browser.binding(scope.pane) == Some(&self.file.binding)
            && browser.directory(scope) == Some(&self.file.directory)
            && browser
                .item(scope, &self.file.item.name)
                .is_ok_and(|item| item.same_file(&self.file.item))
    }

    pub fn receive(
        &mut self,
        browser: &Browser<D, I>,
        id: u64,
        read: Result<Sample, &'static str>,
    ) -> Option<PreviewAction> {
        let Some(PreviewAction::Read {
            id: pending, image, ..
        }) = self.pending
        else {
            return None;
        };
        if pending != id {
            return None;
        }
        self.pending = None;
        if !self.same_file(browser) || matches!(read, Err("files.fileChanged")) {
            self.changed = true;
            return self.show();
        }
        self.changed |= !self.file.current(browser);
        let content = match read {
            Err(code) => {
                self.error = Some(code);
                return self.show();
            }
            Ok(Sample::Binary) => Content::Info,
            Ok(Sample::ConfirmImage(size)) => {
                self.size = Some(size);
                self.changed |= self.file.detail.size.is_some_and(|s| s != size);
                self.pending = Some(PreviewAction::ConfirmImage(browser.request()));
                return self.show();
            }
            Ok(Sample::Bytes {
                bytes,
                offset,
                size,
                changed,
            }) => {
                self.size = Some(size);
                self.changed |= changed
                    || self.file.detail.size.is_some_and(|s| s != size)
                    || offset.saturating_add(bytes.len() as u64) != size;
                let name = self.file.item.name.to_string_lossy();
                let mode = files::preview(EntryKind::Regular, false, &name, size, true, &bytes);
                let bound = match mode {
                    Preview::Tail(n) => n,
                    Preview::Image if image => {
                        moke_domain::plan_preview(&name, 0, true, None).hard_bytes as usize
                    }
                    _ => 1_000_000,
                };
                if bytes.len() > bound || offset.checked_add(bytes.len() as u64).is_none() {
                    self.error = Some("files.localRead");
                    return self.show();
                }
                if image && mode == Preview::Image {
                    Content::Image(bytes)
                } else if mode == Preview::Info {
                    Content::Info
                } else {
                    let start = files::tail_start(&bytes, offset);
                    let encoding = if offset == 0 && bytes.starts_with(&[0xff, 0xfe]) {
                        "UTF-16LE"
                    } else if offset == 0 && bytes.starts_with(&[0xfe, 0xff]) {
                        "UTF-16BE"
                    } else if std::str::from_utf8(&bytes[start..]).is_ok() {
                        "UTF-8"
                    } else {
                        "files.unknownEncoding"
                    };
                    let bytes = if start == 0 {
                        bytes
                    } else {
                        Arc::from(&bytes[start..])
                    };
                    Content::Text {
                        bytes,
                        offset: offset + start as u64,
                        encoding,
                    }
                }
            }
        };
        self.content = Some(content);
        self.show()
    }
    pub fn stored(&mut self, browser: &Browser<D, I>, id: u64, token: u64) -> Vec<PreviewAction> {
        if !matches!(self.pending,Some(PreviewAction::Read{id:pending,image:true,..}) if id==pending)
        {
            return vec![PreviewAction::Release(token)];
        }
        self.pending = None;
        if !self.file.current(browser) {
            self.changed = true;
            return vec![PreviewAction::Release(token), PreviewAction::Changed];
        }
        self.content = Some(Content::Stored(token));
        vec![PreviewAction::Display(Content::Stored(token))]
    }
    pub fn disconnect(&mut self) -> Option<PreviewAction> {
        self.changed = true;
        self.error = Some("files.disconnected");
        if let Some(PreviewAction::Read { id, .. }) = self.pending.take() {
            Some(PreviewAction::Cancel(id))
        } else {
            None
        }
    }
    fn retire(&mut self) -> Option<PreviewAction> {
        if let Some(PreviewAction::Read { id, .. }) = self.pending.take() {
            return Some(PreviewAction::Cancel(id));
        }
        if let Some(Content::Stored(token)) = self.content.take() {
            return Some(PreviewAction::Release(token));
        }
        None
    }
    pub fn reload(
        &mut self,
        browser: &mut Browser<D, I>,
    ) -> Result<Vec<PreviewAction>, &'static str> {
        if self.closed {
            return Err("files.stale");
        }
        let next = browser.scope(self.file.scope.pane).ok_or("files.stale")?;
        let file = File::capture(browser, next, &self.file.item.name)?;
        if file.binding != self.file.binding || file.directory != self.file.directory {
            return Err("files.stale");
        }
        let mut effects: Vec<_> = self.retire().into_iter().collect();
        self.size = file.detail.size;
        self.file = file;
        self.changed = false;
        self.error = None;
        self.plan(browser, false);
        effects.extend(self.show());
        Ok(effects)
    }
    pub fn close(
        &mut self,
        browser: &mut Browser<D, I>,
        now: Duration,
    ) -> (Option<PreviewAction>, Vec<Event>) {
        if self.closed {
            return (None, vec![]);
        }
        self.closed = true;
        let effect = self.retire();
        (
            effect,
            browser.interaction(self.file.scope.pane, Interaction::Preview, false, now),
        )
    }
}

#[derive(Debug)]
pub enum CopyAction {
    /// Clean only abandoned files in the app's private temporary directory.
    CleanAbandoned,
    ExportReadOnly {
        id: u64,
        name: String,
    },
    Launch {
        request: u64,
        token: u64,
    },
    Release(u64),
    Cancel(u64),
    Notice(&'static str),
}

/// The native host creates a private, non-executable copy and never writes it
/// back. An open request outlives the preview but not its originating session.
pub struct Copies<D, I> {
    pending: HashMap<u64, File<D, I>>,
    launching: HashMap<u64, (PaneId, u64)>,
    opened: HashMap<u64, PaneId>,
}
impl<D: Clone + Eq, I: Clone + Eq> Copies<D, I> {
    pub fn start() -> (Self, CopyAction) {
        (
            Self {
                pending: HashMap::new(),
                launching: HashMap::new(),
                opened: HashMap::new(),
            },
            CopyAction::CleanAbandoned,
        )
    }
    pub fn export(
        &mut self,
        browser: &mut Browser<D, I>,
        file: &File<D, I>,
    ) -> Result<CopyAction, &'static str> {
        if !file.current(browser)
            || browser.visible().map(|s| s.pane) != Some(file.scope.pane)
            || !matches!(file.directory, Directory::Remote { .. })
        {
            return Err("files.stale");
        }
        let id = browser.request();
        self.pending.insert(id, file.clone());
        Ok(CopyAction::ExportReadOnly {
            id,
            name: files::download_name(files::local_system(), &file.item.name.to_string_lossy()),
        })
    }
    /// Late delivery may repeat a token which is already in use by a viewer.
    pub fn owns(&self, token: u64) -> bool {
        self.opened.contains_key(&token) || self.launching.values().any(|&(_, t)| t == token)
    }
    pub fn received(
        &mut self,
        browser: &Browser<D, I>,
        id: u64,
        token: Result<u64, &'static str>,
    ) -> Option<CopyAction> {
        let scope = self
            .pending
            .remove(&id)
            .filter(|file| browser.binding(file.scope.pane) == Some(&file.binding));
        match (scope.map(|file| file.scope.pane), token) {
            (Some(pane), Ok(token)) => {
                self.launching.insert(id, (pane, token));
                Some(CopyAction::Launch { request: id, token })
            }
            (Some(_), Err(code)) => Some(CopyAction::Notice(code)),
            (None, Ok(token)) if !self.owns(token) => Some(CopyAction::Release(token)),
            _ => None,
        }
    }
    pub fn launched(&mut self, id: u64, ok: bool) -> Vec<CopyAction> {
        let Some((pane, token)) = self.launching.remove(&id) else {
            return vec![];
        };
        if !ok {
            return vec![
                CopyAction::Release(token),
                CopyAction::Notice("files.openFailed"),
            ];
        }
        self.opened.insert(token, pane);
        vec![CopyAction::Notice("files.openedCopy")]
    }
    /// The originating connection ended. A launched application's copy
    /// lives until its pane closes, independently of the next connection.
    pub fn disconnect(&mut self, pane: PaneId) -> Vec<CopyAction> {
        let mut out = vec![];
        self.pending.retain(|&id, file| {
            if file.scope.pane != pane {
                return true;
            }
            out.push(CopyAction::Cancel(id));
            out.push(CopyAction::Notice("files.disconnected"));
            false
        });
        out
    }
    pub fn close(&mut self, pane: Option<PaneId>) -> Vec<CopyAction> {
        let mut out = vec![];
        self.pending.retain(|&id, p| {
            if pane.is_none_or(|v| v == p.scope.pane) {
                out.push(CopyAction::Cancel(id));
                false
            } else {
                true
            }
        });
        self.launching.retain(|_, (p, token)| {
            if pane.is_none_or(|v| v == *p) {
                out.push(CopyAction::Release(*token));
                false
            } else {
                true
            }
        });
        self.opened.retain(|&token, p| {
            if pane.is_none_or(|v| v == *p) {
                out.push(CopyAction::Release(token));
                false
            } else {
                true
            }
        });
        out
    }
}
