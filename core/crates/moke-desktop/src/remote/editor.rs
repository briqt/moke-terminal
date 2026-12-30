// Copyright (C) 2026 briqt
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

fn field(row: &Value, key: &str) -> Value {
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

/// A missing latest card is only appropriate after a successful list read.
/// Compare by stable IDs, including when a referenced item no longer exists.
pub fn review(base: &Value, draft: &Value, latest: &Value, cancel: bool) -> Value {
    let mut merged = json!({});
    let mut differences = Vec::new();
    let secret = draft["passwordEdited"] == true;
    let mut dirty = secret;
    let mut route_changed = false;
    for &key in FIELDS {
        let before = field(base, key);
        let current = field(draft, key);
        let saved = field(latest, key);
        let edited = before != current;
        dirty |= edited;
        if !latest.is_null()
            && (current != saved
                || key == "jumpHostId"
                    && current != ""
                    && current == before
                    && base["jump"] != latest["jump"])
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
            "protocol" | "address" | "port" | "user" | "networkId" | "jumpHostId" | "auth"
        ) {
            route_changed |= value != current;
        }
        merged[key] = value;
    }
    if !latest.is_null() {
        route_changed |= merged["jumpHostId"] != ""
            && base["jumpHostId"] == merged["jumpHostId"]
            && base["jump"] != latest["jump"];
        if secret || (base["passwordSaved"] == true) != (latest["passwordSaved"] == true) {
            differences.push("passwordSaved");
        }
    }
    // Don't carry an entered password to a different destination after refresh.
    json!({"dirty":dirty,"ask":dirty && !cancel,"merged":merged,"differences":differences,
        "resetPassword":secret && route_changed})
}

/// The form itself displays the draft. Only show the saved values that differ.
pub fn summary(result: &Value, latest: &Value, chinese: bool) -> String {
    let tr = |en: &'static str, zh: &'static str| if chinese { zh } else { en };
    let mut lines = Vec::new();
    for key in result["differences"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let label = match key {
            "name" => tr("Name", "名称"),
            "group" => tr("Group", "分组"),
            "user" => tr("Username", "用户名"),
            "address" => tr("Host address", "主机地址"),
            "port" => tr("Port", "端口"),
            "protocol" => tr("Protocol", "协议"),
            "auth" => tr("Authentication", "认证方式"),
            "keyId" => tr("Private key", "私钥"),
            "jumpHostId" => tr("Jump host", "跳板机"),
            "networkId" => tr("Network", "网络"),
            "tmux" => tr("Terminal multiplexer", "终端复用"),
            "startupCommand" => tr("Startup command", "启动命令"),
            "loginCommand" => tr("Post-login command", "登录后命令"),
            "forwardPorts" => tr("Forward ports", "转发端口"),
            "telnetCharset" => tr("Character encoding", "字符编码"),
            "telnetBackspace" => tr("Backspace key", "退格键"),
            "passwordSaved" => tr("Password", "密码"),
            _ => continue,
        };
        let raw = field(latest, key);
        let value = match (key, raw.as_str().unwrap_or_default()) {
            ("passwordSaved", _) if latest[key] == true => tr("Saved", "已保存"),
            ("passwordSaved", _) => tr("Not saved", "未保存"),
            ("tmux", _) if latest[key] == true => "tmux",
            ("protocol", "ssh") => "SSH",
            ("protocol", "telnet") => "Telnet",
            ("telnetCharset", "UTF_8") => "UTF-8",
            ("telnetBackspace", "CTRL_H") => "Ctrl+H",
            ("auth", _) if latest["protocol"] == "telnet" => "—",
            ("auth", "key") => tr("Private key", "私钥"),
            ("auth", "password") => tr("Password", "密码"),
            ("auth", "agent") => tr("SSH agent", "密钥代理"),
            ("networkId", "") => tr("Direct", "直连"),
            ("networkId", id) => latest["networkName"].as_str().unwrap_or(id),
            ("jumpHostId", _) if latest["jump"].is_object() => {
                let via = &latest["jump"];
                lines.push(format!(
                    "{label} · {}@{}:{}",
                    via["user"].as_str().unwrap_or_default(),
                    via["address"].as_str().unwrap_or_default(),
                    via["port"]
                ));
                continue;
            }
            (_, "") => "—",
            (_, text) => text,
        };
        lines.push(format!("{label} · {value}"));
    }
    lines.join("\n")
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod abi {
    use super::*;
    use std::{
        ffi::{CString, c_char},
        panic::catch_unwind,
        ptr, slice,
    };

    #[unsafe(no_mangle)]
    unsafe extern "C" fn moke_host_edit(data: *const u8, len: usize) -> *mut c_char {
        if data.is_null() {
            return ptr::null_mut();
        }
        catch_unwind(|| {
            let input: Value =
                serde_json::from_slice(unsafe { slice::from_raw_parts(data, len) }).ok()?;
            let mut result = review(
                &input["base"],
                &input["draft"],
                &input["latest"],
                input["cancel"] == true,
            );
            result["summary"] = summary(&result, &input["latest"], input["chinese"] == true).into();
            Some(
                CString::new(serde_json::to_vec(&result).ok()?)
                    .ok()?
                    .into_raw(),
            )
        })
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn moke_host_edit_release(result: *mut c_char) {
        if !result.is_null() {
            drop(unsafe { CString::from_raw(result) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_only_local_edits_and_use_the_new_base_next_time() {
        let base = json!({"name":"old","group":"one","port":22,"networkId":"a","tmux":true});
        let draft = json!({"name":"mine","group":"one","port":"22","networkId":"a","tmux":false});
        let latest = json!({"name":"other","group":"two","port":22,"networkId":"b","tmux":true,"revision":"r2"});
        let result = review(&base, &draft, &latest, false);
        assert_eq!(
            result["differences"],
            json!(["name", "group", "networkId", "tmux"])
        );
        assert_eq!(
            summary(&result, &latest, true),
            "名称 · other\n分组 · two\n网络 · b\n终端复用 · tmux"
        );
        let kept = &result["merged"];
        assert_eq!(kept["name"], "mine");
        assert_eq!(kept["group"], "two");
        assert_eq!(kept["networkId"], "b");
        assert_eq!(kept["tmux"], false);
        assert!(kept.get("revision").is_none());
        let newer = json!({"group":"three","networkId":"c","tmux":true});
        let next = review(&latest, kept, &newer, false);
        assert_eq!(next["merged"]["name"], "mine");
        assert_eq!(next["merged"]["group"], "three");
        assert_eq!(next["merged"]["networkId"], "c");
    }
    #[test]
    fn discard_only_asks_when_leaving_a_dirty_form() {
        let base = json!({"port":22,"jumpHostId":"via","jump":{"address":"old"}});
        let mut draft = json!({"port":"22","jumpHostId":"via"});
        assert_eq!(review(&base, &draft, &base, false)["ask"], false);
        draft["passwordEdited"] = true.into();
        assert_eq!(review(&base, &draft, &base, false)["ask"], true);
        assert_eq!(review(&base, &draft, &base, true)["ask"], false);
        let latest = json!({"port":22,"jumpHostId":"via","jump":{"address":"new"}});
        let result = review(&base, &draft, &latest, false);
        assert_eq!(result["resetPassword"], true);
        assert_eq!(
            result["differences"],
            json!(["jumpHostId", "passwordSaved"])
        );
        draft["id"] = "removed".into();
        draft["port"] = "invalid".into();
        draft["password"] = "never return".into();
        let new = review(&base, &draft, &Value::Null, false);
        assert!(new["merged"].get("id").is_none());
        assert!(new["merged"].get("password").is_none());
        assert_eq!(new["merged"]["port"], "invalid");
    }
}
