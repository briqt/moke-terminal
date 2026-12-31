// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Public fields of a host form. The password stays in the native editor.
//! The returned values fill controls, never a write: saving still needs the
//! latest reference and the normal validation of keys, jumps and revisions.
use serde_json::{Value, json};

const FIELDS: &[&str] = &[
    "name",
    "group",
    "protocol",
    "user",
    "address",
    "port",
    "auth",
    "keyId",
    "jumpHostId",
    "networkId",
    "tmux",
    "startupCommand",
    "forwardPorts",
    "telnetCharset",
    "telnetBackspace",
    "loginCommand",
];

pub fn field(row: &Value, key: &str) -> Value {
    let v = &row[key];
    match key {
        "tmux" => (v == true).into(),
        "port" if v.is_number() => v.to_string().into(),
        "auth" if v == "none" => "password".into(),
        _ => v
            .as_str()
            .unwrap_or(match key {
                "protocol" => "ssh",
                "auth" => "password",
                "port" => "22",
                "telnetCharset" => "UTF_8",
                "telnetBackspace" => "DEL",
                _ => "",
            })
            .into(),
    }
}

// The selected hop can be unrelated to the original host, or belong to
// an unsaved draft. A rename alone does not redirect a connection.
fn jump_changed(old: &Value, new: &Value) -> bool {
    old.is_object() != new.is_object()
        || [
            "user",
            "address",
            "port",
            "networkId",
            "jumpHostId",
            "protocol",
        ]
        .iter()
        .any(|key| field(old, key) != field(new, key))
}

/// A missing latest card is only appropriate after a successful list read.
/// Compare by stable IDs, including when a referenced item no longer exists.
pub fn review(base: &Value, draft: &Value, latest: &Value, cancel: bool) -> Value {
    let mut merged = json!({});
    let mut differences = Vec::new();
    let secret = draft["passwordEdited"] == true;
    let mut dirty = secret;
    let mut route_changed = false;
    let via = field(draft, "jumpHostId");
    let changed_jump = via != ""
        && match draft.get("refreshedJump") {
            Some(next) => jump_changed(&draft["jump"], next),
            None => {
                !latest.is_null()
                    && base["jumpHostId"] == via
                    && latest["jumpHostId"] == via
                    && jump_changed(&base["jump"], &latest["jump"])
            }
        };
    for &key in FIELDS {
        let before = field(base, key);
        let current = field(draft, key);
        let saved = field(latest, key);
        let inactive = key == "keyId" && field(draft, "auth") != "key";
        let edited = before != current && !inactive;
        dirty |= edited;
        if (key == "jumpHostId" && changed_jump)
            || (!latest.is_null() && current != saved && (!inactive || latest["auth"] == "key"))
        {
            differences.push(key);
        }
        let value = if edited || latest.is_null() {
            current.clone()
        } else {
            saved
        };
        if matches!(
            key,
            "protocol" | "address" | "port" | "user" | "jumpHostId" | "auth"
        ) || (key == "networkId" && via == "")
        {
            route_changed |= value != current;
        }
        merged[key] = value;
    }
    route_changed |= changed_jump && merged["jumpHostId"] == via;
    if !latest.is_null()
        && (secret || (base["passwordSaved"] == true) != (latest["passwordSaved"] == true))
    {
        differences.push("passwordSaved");
    }
    let password_mode = merged["protocol"] != "telnet" && merged["auth"] == "password";
    let reset = secret && (route_changed || !password_mode);
    json!({
        "dirty": dirty, "ask": dirty && !cancel, "merged": merged, "differences": differences,
        "resetPassword": reset,
        "promptPassword": reset && password_mode && draft["passwordCleared"] != true
    })
}
