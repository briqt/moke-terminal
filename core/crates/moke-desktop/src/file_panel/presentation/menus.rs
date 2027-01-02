// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Menu {
    More,
    Rows,
    Preview,
    Transfers,
}

#[derive(Clone, Copy, Default, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    #[default]
    Unknown,
    Local,
    Remote,
    Telnet,
    LocalSsh,
}

/// Facts about the items still on screen. No operation takes its file
/// identity or authority from this description.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Selection {
    pub source: Source,
    pub disconnected: bool,
    pub writable: bool,
    pub editing: bool,
    pub has_path: bool,
    pub count: usize,
    pub folders: usize,
    pub insertable: bool,
    pub sort: String,
    pub reverse: bool,
    pub hidden: bool,
    pub text: bool,
    pub wrapped: bool,
    pub changed: bool,
    pub retry_storage: bool,
}

#[derive(Serialize, Debug)]
pub struct Item {
    pub id: &'static str,
    pub title: &'static str,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
}

fn reveal(zh: bool) -> &'static str {
    let id = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "finder"
    } else {
        "manager"
    };
    label(id, zh)
}

impl Item {
    fn new(id: &'static str, enabled: bool, zh: bool) -> Self {
        let title = match id {
            "separator" => "",
            "reveal" => reveal(zh),
            _ => label(id, zh),
        };
        Self {
            id,
            title,
            enabled,
            checked: None,
            direction: None,
            items: Vec::new(),
        }
    }
}

pub fn menu(kind: Menu, s: &Selection, zh: bool) -> Vec<Item> {
    let item = |id, enabled| Item::new(id, enabled, zh);
    let line = || item("separator", false);
    let available = !s.editing && !s.disconnected;
    let write = available && s.writable;
    let mut out = vec![];
    match kind {
        Menu::More => {
            out.extend([item("newFolder", write), item("newFile", write)]);
            if s.source == Source::Remote {
                out.extend([item("upload", write), item("uploadFolder", write)]);
            }
            out.push(line());
            let mut sort = item("sort", available);
            for key in ["name", "time", "size"] {
                let mut option = item(key, available);
                if s.sort == key {
                    option.checked = Some(true);
                    option.direction = Some(if s.reverse { "down" } else { "up" });
                }
                sort.items.push(option);
            }
            let mut hidden = item("hidden", available);
            hidden.checked = Some(s.hidden);
            out.extend([
                sort,
                hidden,
                line(),
                item("copyFolder", available && s.has_path),
            ]);
            if s.source == Source::Local {
                out.push(item("reveal", available && s.has_path));
            }
            let mut jobs = item("transfers", true);
            jobs.items = menu(Menu::Transfers, s, zh);
            out.extend([line(), jobs]);
        }
        Menu::Rows => {
            if s.count == 0 || s.folders > s.count {
                return out;
            }
            if s.count == 1 {
                if s.folders > 0 {
                    out.push(item("open", available));
                } else {
                    out.extend([item("preview", available), item("external", available)]);
                }
                if s.source == Source::Local {
                    out.push(item("reveal", available));
                }
                out.push(line());
            }
            if s.source == Source::Remote {
                out.extend([item("download", available), item("save", available)]);
                out.push(line());
            }
            out.extend([
                item("copy", true),
                item("insert", available && s.insertable),
                line(),
            ]);
            if s.count == 1 {
                out.push(item("rename", write));
            }
            out.push(item(
                if s.source == Source::Remote {
                    "deleteRemote"
                } else {
                    "delete"
                },
                write,
            ));
        }
        Menu::Preview => {
            if s.text {
                let mut wrap = item("wrap", true);
                wrap.checked = Some(s.wrapped);
                out.extend([wrap, item("find", true), line()]);
            }
            out.push(item("reload", !s.disconnected));
            if s.source == Source::Remote {
                let usable = !s.disconnected && !s.changed;
                out.extend([item("download", usable), item("save", usable)]);
            }
        }
        Menu::Transfers => {
            if s.retry_storage {
                out.push(item("retry", true));
            }
            out.push(item("clear", true));
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct TransferButton {
    pub action: &'static str,
    pub title: &'static str,
    pub enabled: bool,
}

pub(crate) fn transfer_buttons(
    task: &Task,
    current: bool,
    path: bool,
    zh: bool,
) -> Vec<TransferButton> {
    use moke_domain::CheckpointState as State;
    let button = |action, title, enabled| TransferButton {
        action,
        title,
        enabled: enabled && !task.draining,
    };
    match task.state {
        State::Running | State::Queued => vec![button("cancel", label("stop", zh), true)],
        _ => {
            let mut actions = Vec::new();
            if task
                .folder
                .as_ref()
                .is_some_and(|p| p.failed + p.skipped > 0)
            {
                actions.push(button("issues", label("issues", zh), true));
            }
            if task.state == State::Done {
                if path {
                    actions.push(button("reveal", reveal(zh), true));
                }
            } else {
                let key = if (task.done > 0 || task.folder.is_some() && task.state == State::Failed)
                    && task.restart.is_none()
                {
                    "resume"
                } else {
                    "retry"
                };
                actions.push(button(key, label(key, zh), current));
            }
            actions.push(button("remove", label("remove", zh), true));
            actions
        }
    }
}
