// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Presentation rules shared by desktop inspectors. The native controls
//! measure text, supply the live selection, and perform the chosen actions.
use super::*;
use serde_json::{Value, json};

pub mod closing;
mod document;
mod menus;
mod paths;
pub(super) use document::display_breaks;
pub use document::preview_text;
pub(super) use menus::transfer_buttons;
pub use menus::{Item, Menu, Selection, Source, TransferButton, menu};
pub use paths::{Place, Segment, Trail, drop_label, places};

fn label(id: &str, zh: bool) -> &'static str {
    message::text(&format!("files.ui.{id}"), zh).expect("file control label")
}

pub(super) fn choice(choice: &str, title: &str) -> Value {
    json!({"choice":choice,"label":title,"default":choice=="cancel",
           "destructive":matches!(choice,"delete"|"overwrite"|"restartUpload")})
}

/// The shell localizes the date and uses the supplied order and separator.
pub(super) fn preview_line(value: &Value, zh: bool) -> Value {
    let mut parts = vec![];
    let info = value["type"] == "info";
    let tail = if info { &Value::Null } else { &value["note"] };
    for v in [&value["change"]["text"], tail, &value["sizeLabel"]] {
        if let Some(text) = v.as_str().filter(|s| !s.is_empty()) {
            parts.push(json!({"text":text}));
        }
    }
    if let Some(date) = value["modified"].as_i64() {
        parts.push(json!({"date":date}));
    }
    if let Some(enc) = value["encoding"].as_str() {
        parts.push(json!({"text":enc}));
    }
    if info && let Some(mode) = value["mode"].as_u64() {
        parts.push(json!({"text":format!("{} {:04o}",label("permissions",zh),mode & 0o7777)}));
    }
    json!({"parts":parts,"separator":" · "})
}

pub(crate) fn query(q: &Value) -> Option<Value> {
    let zh = q["zh"] == true;
    let word = |key: &str| q[key].as_str().unwrap_or_default();
    match q["kind"].as_str()? {
        "places" => paths::locations(q, zh),
        "menu" => {
            let kind = serde_json::from_value(q.get("menu")?.clone()).ok()?;
            let selection = serde_json::from_value(q.clone()).ok()?;
            Some(json!({"items":menu(kind,&selection,zh)}))
        }
        "drop" => Some(
            json!({"title":drop_label(q["remote"]==true,word("host"),word("short"),q["folder"].as_str(),zh)}),
        ),
        "close" => closing::query(q),
        #[cfg(any(test, debug_assertions))]
        "fixture" => serde_json::from_str(LISTING_FIXTURE).ok(),
        _ => None,
    }
}

#[cfg(any(test, debug_assertions))]
pub const LISTING_FIXTURE: &str = include_str!("listing.json");

#[cfg(test)]
mod tests;
