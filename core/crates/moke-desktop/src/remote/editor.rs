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
            "protocol" => tr("Protocol", "连接方式"),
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
            ("networkId", _) => latest["networkName"]
                .as_str()
                .unwrap_or(tr("Network unavailable", "网络不可用")),
            ("keyId", "") => "—",
            ("keyId", _) => latest["keyName"]
                .as_str()
                .unwrap_or(tr("Another private key", "其他私钥")),
            ("jumpHostId", "") => "—",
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
            ("jumpHostId", _) => tr("Jump host deleted", "跳板机已删除"),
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
        if data.is_null() || len > 1 << 20 {
            return ptr::null_mut();
        }
        catch_unwind(|| {
            let input: Value =
                serde_json::from_slice(unsafe { slice::from_raw_parts(data, len) }).ok()?;
            if !input.is_object() {
                return None;
            }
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

    #[test]
    fn bounded_object_input_and_owned_reply() {
        unsafe {
            moke_host_edit_release(ptr::null_mut());
            assert!(moke_host_edit(ptr::null(), 0).is_null());
            let mut large = vec![b' '; (1 << 20) + 1];
            large[..2].copy_from_slice(b"{}");
            assert!(moke_host_edit(large.as_ptr(), large.len()).is_null());
            assert!(moke_host_edit(large.as_ptr(), usize::MAX).is_null());
            for bad in [b"null".as_slice(), b"[]", b"\xff", b""] {
                assert!(moke_host_edit(bad.as_ptr(), bad.len()).is_null());
            }
            let input = br#"{"draft":{"name":"host"}}"#;
            let reply = moke_host_edit(input.as_ptr(), input.len());
            assert!(!reply.is_null());
            let result: Value =
                serde_json::from_slice(std::ffi::CStr::from_ptr(reply).to_bytes()).unwrap();
            moke_host_edit_release(reply);
            assert_eq!(result["ask"], true);
        }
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
    fn a_new_or_reselected_jump_is_compared_with_the_route_the_user_saw() {
        let original = json!({"jumpHostId":"a","jump":{"address":"before"}});
        let via = json!({"id":"b","address":"old","user":"ops","port":22,"networkId":"one"});
        let mut draft = json!({"jumpHostId":"b","jump":via,"passwordEdited":true});
        for next in [
            json!({"id":"b","address":"new","user":"ops","port":22,"networkId":"one"}),
            json!({"id":"b","address":"old","user":"ops","port":22,"networkId":"two"}),
            Value::Null,
        ] {
            draft["refreshedJump"] = next;
            for base in [&Value::Null, &original] {
                let result = review(base, &draft, base, false);
                assert_eq!(result["resetPassword"], true);
                assert_eq!(result["promptPassword"], true);
                assert!(
                    result["differences"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("jumpHostId"))
                );
            }
        }
        draft["refreshedJump"] = via;
        draft["refreshedJump"]["name"] = "renamed".into();
        assert_eq!(
            review(&original, &draft, &original, false)["resetPassword"],
            false
        );
    }

    #[test]
    fn an_inactive_key_and_clear_only_do_not_request_a_password() {
        let base = json!({"auth":"password","keyId":"a"});
        let mut draft = json!({"auth":"password","keyId":"b"});
        assert_eq!(review(&base, &draft, &base, false)["ask"], false);
        draft["passwordEdited"] = true.into();
        for saved in [
            json!({"auth":"key","keyId":"key-uuid"}),
            json!({"protocol":"telnet","auth":"none"}),
            json!({"auth":"agent"}),
        ] {
            let result = review(&base, &draft, &saved, false);
            assert_eq!(result["resetPassword"], true);
            assert_eq!(result["promptPassword"], false);
            assert!(!summary(&result, &saved, false).contains("key-uuid"));
        }
        draft["passwordCleared"] = true.into();
        assert_eq!(
            review(&base, &draft, &json!({"address":"elsewhere"}), false)["promptPassword"],
            false
        );
    }

    #[test]
    fn keep_only_local_edits_and_use_the_new_base_next_time() {
        let base = json!({"name":"old","group":"one","port":22,"networkId":"a","tmux":true});
        let draft = json!({"name":"mine","group":"one","port":"22","networkId":"a","tmux":false});
        let latest = json!({"name":"other","group":"two","port":22,"networkId":"b","networkName":"Office","tmux":true,"revision":"r2"});
        let result = review(&base, &draft, &latest, false);
        assert_eq!(
            result["differences"],
            json!(["name", "group", "networkId", "tmux"])
        );
        assert_eq!(
            summary(&result, &latest, true),
            "名称 · other\n分组 · two\n网络 · Office\n终端复用 · tmux"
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
    fn the_network_of_the_first_hop_controls_password_reuse() {
        for jump in ["", "via"] {
            let base = json!({"jumpHostId":jump,"networkId":"first"});
            let mut draft = base.clone();
            draft["passwordEdited"] = true.into();
            let latest = json!({"jumpHostId":jump,"networkId":"second"});
            let kept = review(&base, &draft, &latest, false);
            assert_eq!(kept["merged"]["networkId"], "second");
            assert_eq!(kept["resetPassword"], jump.is_empty());
            draft["networkId"] = "mine".into();
            let changed = review(&base, &draft, &latest, false);
            assert_eq!(changed["merged"]["networkId"], "mine");
            assert_eq!(changed["resetPassword"], false);
        }
    }

    #[test]
    fn summaries_use_names_and_do_not_expose_internal_ids() {
        let mut saved = json!({"auth":"key","keyId":"k-id","jumpHostId":"hop-id","networkId":"n-id","protocol":"mosh"});
        let change = review(&Value::Null, &json!({}), &saved, false);
        let text = summary(&change, &saved, true);
        assert!(text.contains("连接方式") && text.contains("跳板机已删除"));
        assert!(!text.contains("-id"));
        saved["keyName"] = "Work key".into();
        saved["networkName"] = "Office".into();
        let named = summary(&change, &saved, false);
        assert!(named.contains("Work key") && named.contains("Office"));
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
