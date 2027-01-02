// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::disk::grant::Grant;
use moke_domain::files::{Icon, Sort, display_name};
use std::ffi::OsStr;

pub(super) fn key(name: &OsStr) -> Value {
    if let Some(s) = name.to_str() {
        return Value::from(s);
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        json!(name.as_bytes())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        json!(name.encode_wide().collect::<Vec<_>>())
    }
}

pub(super) fn label(name: &OsStr) -> String {
    display_name(&name.to_string_lossy())
}

pub(super) fn retained(copy: RetainedCopy, zh: bool) -> Value {
    let mut info = message(copy.notice(), zh);
    let path = copy.path.as_os_str();
    info["path"] = key(path);
    if let Some(template) = info["text"].as_str() {
        info["text"] = template.replace("{path}", &label(path)).into();
    }
    info["persistent"] = (!copy.confirmed).into();
    info["gone"] = json!(message::text("files.copyGone", zh));
    info
}

/// Where unfinished downloads are that were not deleted. The hidden copy of
/// one that was to replace a file is no such download, and goes separately.
pub(super) fn kept<'a>(uris: impl Iterator<Item = &'a str>, zh: bool) -> Option<Value> {
    let files = uris.map(|uri| Grant::decode(uri).ok());
    let files: Vec<_> = files
        .filter(|file| !file.as_ref().is_some_and(Grant::staged))
        .collect();
    let mut reason = (!files.is_empty()).then(|| message("files.partialKept", zh))?;
    if let Some(file) = files.iter().flatten().next() {
        reason["text"] = text::partial_kept(&file.path(), files.len(), zh).into();
    }
    Some(reason)
}

fn path_value(path: &Path) -> Value {
    match path {
        Path::Roots => json!({"roots":true}),
        Path::Home => json!({"home":true}),
        Path::Local(p) => json!({"path":key(p.as_os_str()),"display":label(p.as_os_str())}),
        Path::Remote(p) => json!({"path":p,"display":display_name(p)}),
    }
}

pub(super) fn message(code: &str, zh: bool) -> Value {
    let action = recovery(code).map(|recovery| {
        let word = match recovery {
            Recovery::ShowHidden => "showHidden",
            Recovery::ShowCopy => "showCopy",
            Recovery::ClearFilter => "clearFilter",
            Recovery::Parent => "parent",
            Recovery::Home => "home",
            Recovery::Retry
                if matches!(
                    code,
                    "files.recordsUnreadable" | "files.recordsElsewhere" | "files.recordsLocked"
                ) =>
            {
                "retryStorage"
            }
            Recovery::Retry => "retry",
            Recovery::Refresh => "refresh",
            Recovery::Reconnect => "reconnect",
            Recovery::ExitAnyway => "exitAnyway",
        };
        json!({"action":word,"label":text::button(recovery,zh)})
    });
    let value = message::text(code, zh);
    json!({"code":code,"text":value,"button":action})
}

fn row(row: &Row, zh: bool, insertable: bool) -> Value {
    let kind = match row.kind {
        EntryKind::Directory => "folder",
        EntryKind::Regular => "file",
        EntryKind::Symlink => "link",
        EntryKind::Other => "other",
    };
    let icon = match row.icon {
        Icon::Folder => "folder",
        Icon::Image => "image",
        _ => "file",
    };
    let detail = row.detail.as_ref().map(|r| match r {
        Ok(d) => json!({
            "size": d.size, "sizeLabel": d.size.map(text::bytes), "modified": d.modified, "mode": d.mode,
            "offline": d.offline, "package": d.package
        }),
        Err(code) => json!({"error":message(code,zh)}),
    });
    json!({"key": key(&row.key),"name":row.display.as_ref(),"insertable":insertable,"type":kind,"icon":icon,
        "directory":row.directory(),"hidden":row.hidden,"detail":detail})
}

fn block(block: Block, window: &Window, scope: Scope) -> Value {
    let entry = |r: &Row| row(r, window.zh, window.can_insert_row(scope, &r.key));
    let keys = |names: Vec<Key>| names.iter().map(|name| key(name)).collect::<Vec<_>>();
    match block {
        Block::Insert(items) => {
            json!({"insert": items.into_iter().map(|(at,r)|(at,entry(&r))).collect::<Vec<_>>()})
        }
        Block::Update(items) => {
            json!({"update":items.iter().map(|r|entry(r)).collect::<Vec<_>>()})
        }
        Block::Remove(names) => json!({"remove":keys(names)}),
        Block::Order { start, names } => json!({"start":start,"order":keys(names)}),
        Block::Selection { selected, names } => json!({"selected":selected,"keys":keys(names)}),
    }
}

impl Window {
    pub(super) fn emit(&mut self, pane: PaneId, value: Value) {
        self.out.events.push((pane, value));
    }
    pub(super) fn kept(&mut self, pane: PaneId, uri: &str) {
        if let Some(reason) = kept([uri].into_iter(), self.zh) {
            self.emit(pane, json!({"kind":"notice","reason":reason}));
        }
    }
    pub(super) fn notice(&mut self, pane: PaneId, code: &str) {
        self.emit(
            pane,
            json!({"kind":"notice","reason":message(code,self.zh)}),
        )
    }
    pub(super) fn display(&mut self, events: Vec<Event>) {
        for event in events {
            let (scope, mut value) = match event {
                Event::Cancel(scope) => {
                    self.work(Work::CancelRead(scope));
                    continue;
                }
                Event::Read {
                    scope,
                    binding,
                    path,
                } => {
                    let previous = match self.browser.directory(scope) {
                        Some(files::Directory::Local { directory, .. }) => Some(directory.clone()),
                        _ => None,
                    };
                    self.work(Work::Read {
                        scope,
                        binding,
                        path,
                        previous,
                    });
                    continue;
                }
                Event::Location {
                    scope,
                    binding,
                    path,
                    following,
                    at_terminal,
                    writable,
                    view,
                } => {
                    let source = match binding {
                        Binding::Local(_) => "local",
                        Binding::Remote { .. } => "remote",
                        Binding::Telnet => "telnet",
                        Binding::LocalSsh => "localSsh",
                    };
                    let trail =
                        presentation::Trail::new(&path, self.home(scope.pane), binding.system());
                    let segments: Vec<_> = trail
                        .segments
                        .iter()
                        .map(presentation::Segment::value)
                        .collect();
                    let sort = match view.sort {
                        Sort::Name => "name",
                        Sort::Time => "time",
                        Sort::Size => "size",
                    };
                    (
                        scope,
                        json!({"kind":"location","source":source,"host":display_name(self.label(scope.pane)),"home":self.home(scope.pane),
                        "segments":segments,"short":trail.short,"parent":trail.parent,
                        "insertable":self.insertable(scope),"showFollow":!following && !at_terminal,
                        "location":path_value(&path),"following":following,"atTerminal":at_terminal,"writable":writable,
                        "sort":sort,"reverse":view.reverse,"hidden":view.hidden,"filter":view.filter}),
                    )
                }
                Event::Reset(scope) => (scope, json!({"kind":"reset"})),
                Event::Rows(scope, b) => {
                    (scope, json!({"kind":"rows","block":block(b,self,scope)}))
                }
                Event::End(scope, anchor) => (
                    scope,
                    json!({"kind":"end","anchor":anchor.map(|a|json!({"key":key(&a.name),"offset":a.offset}))}),
                ),
                Event::NavigationError(scope, path, code) => (
                    scope,
                    json!({"kind":"navigationError","location":path_value(&path),"reason":message(code,self.zh)}),
                ),
                Event::Status(scope, code) => (
                    scope,
                    json!({"kind":"status","reason":code.map(|c|message(c,self.zh))}),
                ),
            };
            let shown = self.browser.displayed(scope.pane).unwrap_or(scope);
            value["revision"] = shown.revision.into();
            self.emit(scope.pane, value);
        }
    }

    pub(super) fn ask(&mut self, pane: PaneId, id: u64, question: &Question) {
        let prompt = text::prompt(question, self.label(pane), self.zh);
        let buttons = prompt
            .choices
            .iter()
            .map(|&(choice, label)| presentation::choice(command::word(choice), label))
            .collect::<Vec<_>>();
        self.emit(pane,json!({"kind":"ask","request":id,"title":prompt.title,"message":prompt.message,"buttons":buttons}));
    }

    pub(super) fn field(&mut self, pane: PaneId) {
        let value = self.edits.get(&pane).map(|e| {
            json!({"text":e.draft,"selectionEnd":e.select_to,"key":e.original().map(|k|key(k)),
                "operation":if e.original().is_some(){"rename"}else if e.folder(){"createFolder"}else{"createFile"},
            "error":e.error.map(|code|message(code,self.zh))})
        });
        self.emit(pane, json!({"kind":"edit","field":value}));
    }
}
