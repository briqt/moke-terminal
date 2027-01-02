// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What to show in a pane header and in the corresponding sidebar rows.
//! Return text alternatives in preference order. The native font determines
//! which one fits, including in toolbars with reserved window controls.
use super::*;

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}

fn captions(row: &Value, include_user: bool) -> Vec<String> {
    let title = text(row, "title");
    let host = text(row, "host");
    if host.is_empty() {
        return vec![title.to_owned()];
    }
    let user = text(row, "user");
    let mut choices = Vec::new();
    let prefix = if title.is_empty() || title == host {
        String::new()
    } else {
        format!("{title} · ")
    };
    if include_user && !user.is_empty() {
        choices.push(format!("{prefix}{user}@{host}"));
    }
    if !prefix.is_empty() {
        choices.push(format!("{prefix}{host}"));
    }
    choices.push(host.to_owned());
    choices
}

/// Which visible titles should reveal their transient controls.
/// The caller keeps the last pointer target during a drag. Persistent
/// controls (a single pane or the restore action) are handled by header.
#[derive(Default, serde::Deserialize)]
pub struct PaneButtons {
    pub foreground: bool,
    pub current: u64,
    pub menu: Option<u64>,
    pub pointer: Option<u64>,
    #[serde(default)]
    pub touch: bool,
    pub keyboard: Option<u64>,
    #[serde(default)]
    pub reader: bool,
}

impl PaneButtons {
    pub fn shows(&self, view: u64) -> bool {
        if !self.foreground {
            return false;
        }
        if let Some(menu) = self.menu {
            return menu == view;
        }
        let target = if self.touch {
            Some(self.current)
        } else {
            self.pointer
        };
        self.reader || self.keyboard == Some(view) || target == Some(view)
    }
}

pub(super) fn buttons(v: &Value) -> Result<Value> {
    let state: PaneButtons = serde_json::from_value(v.clone()).map_err(|_| Error::Invalid)?;
    let mut shown = Vec::new();
    for entry in v["views"].as_array().ok_or(Error::Invalid)? {
        let view = id(entry)?;
        if state.shows(view) {
            shown.push(view);
        }
    }
    Ok(json!({"views":shown}))
}

/// Widths here are logical UI units. Slot and available width may differ
/// where the system lays out controls within the top toolbar.
pub(super) fn header(v: &Value) -> Result<Value> {
    let width = v["width"].as_f64().ok_or(Error::Invalid)?;
    let room = v["available"].as_f64().unwrap_or(width);
    let zoom = v["zoom"] == true;
    let multiple = v["multiple"] == true;
    let show = v["showButtons"] == true || (!multiple && v["active"] == true);
    let full = show && width >= 320.0 && room >= 236.0;
    let mut buttons = Vec::new();
    if full {
        buttons.push("split");
    }
    if zoom || (full && multiple) {
        buttons.push("zoom");
    }
    if show && width >= 200.0 && room >= 104.0 {
        buttons.push("more");
    }
    if full {
        buttons.push("close");
    }
    // Reserve the same text width before and after hover.
    let pinned: &[&str] = if !multiple {
        &buttons
    } else if zoom {
        &["zoom"]
    } else {
        &[]
    };
    let dir = text(v, "directory");
    let directory = if width >= 400.0 && dir != text(v, "title") {
        dir
    } else {
        ""
    };
    Ok(
        json!({"buttons":buttons, "pinned":pinned, "captions":captions(v, true), "directory":directory}),
    )
}

/// Rows are supplied in the tab's member order, with the host identity
/// separate from its display label. Never use a label for grouping.
pub(super) fn rows(v: &Value) -> Result<Value> {
    let rows = v["rows"].as_array().ok_or(Error::Invalid)?;
    let first = rows.first().ok_or(Error::Invalid)?;
    let folded = rows.len() > 1 && v["folded"] == true;
    let front = [&v["current"], &v["zoom"]]
        .into_iter()
        .find_map(|id| rows.iter().find(|r| r["view"] == *id))
        .unwrap_or(first);
    let attention = folded && rows.iter().any(|r| r["mark"] == "attention");
    let mut result = Vec::new();
    for row in rows {
        let view = id(&row["view"])?;
        if folded && row["view"] != front["view"] {
            continue;
        }
        let cross = text(row, "hostId") != text(first, "hostId");
        let mut names = if folded || cross {
            captions(row, folded)
        } else {
            vec![text(row, "title").to_owned()]
        };
        if folded {
            for name in &mut names {
                *name = format!("{name}  ·  {}", rows.len());
            }
        }
        let mark = if attention {
            "attention"
        } else {
            text(row, "mark")
        };
        result.push(json!({"view":view, "captions":names, "crossHost":cross, "mark":mark}));
    }
    Ok(json!({"rows":result}))
}
