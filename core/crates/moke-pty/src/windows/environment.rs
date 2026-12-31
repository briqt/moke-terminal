// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Build a fresh Unicode environment for each child.
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString, c_void},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{FromRawHandle, OwnedHandle},
    },
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    Security::{TOKEN_DUPLICATE, TOKEN_QUERY},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

#[link(name = "userenv")]
unsafe extern "system" {
    fn CreateEnvironmentBlock(block: *mut *mut c_void, token: HANDLE, inherit: i32) -> i32;
    fn DestroyEnvironmentBlock(block: *mut c_void) -> i32;
}

type Vars = BTreeMap<String, (OsString, OsString)>;

fn key(name: &OsStr) -> String {
    name.to_string_lossy().to_uppercase()
}

fn user() -> Option<Vars> {
    let mut token = null_mut();
    let mut block = null_mut();
    let mut vars = Vars::new();
    // SAFETY: both outputs are owned on success. The block contains terminated
    // UTF-16 strings followed by an empty string. Copy them before freeing it.
    unsafe {
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut token,
        ) == 0
        {
            return None;
        }
        let _token = OwnedHandle::from_raw_handle(token);
        if CreateEnvironmentBlock(&mut block, token, 0) == 0 {
            return None;
        }
        let mut at = block.cast::<u16>();
        while *at != 0 {
            let mut len = 0;
            while *at.add(len) != 0 {
                len += 1;
            }
            let line = std::slice::from_raw_parts(at, len);
            if let Some(i) = line[1..].iter().position(|&c| c == b'=' as u16) {
                let name = OsString::from_wide(&line[..i + 1]);
                let value = OsString::from_wide(&line[i + 2..]);
                vars.insert(key(&name), (name, value));
            }
            at = at.add(len + 1);
        }
        DestroyEnvironmentBlock(block);
    }
    let original = vars.clone();
    for (_, value) in vars.values_mut() {
        if let Some(text) = value.to_str()
            && text.contains('%')
        {
            *value = expand(text, &original).into();
        }
    }
    for name in ["SESSIONNAME", "CLIENTNAME"] {
        if let Some(value) = std::env::var_os(name) {
            vars.entry(name.into()).or_insert((name.into(), value));
        }
    }
    Some(vars)
}

/// Search for programs in the same user environment a new child would get.
pub fn user_environment() -> impl Fn(&str) -> Option<OsString> {
    let vars = user();
    move |name| match &vars {
        Some(vars) => vars.get(&name.to_uppercase()).map(|(_, v)| v.clone()),
        None => std::env::var_os(name),
    }
}

fn expand(mut rest: &str, vars: &Vars) -> String {
    let mut out = String::new();
    while let Some((prefix, tail)) = rest.split_once('%') {
        let Some((name, after)) = tail.split_once('%') else {
            break;
        };
        out.push_str(prefix);
        if let Some(value) = vars.get(&name.to_uppercase()).and_then(|(_, v)| v.to_str()) {
            out.push_str(value);
        } else {
            out.push_str(&format!("%{name}%"));
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

pub(super) fn block(extra: &[(OsString, OsString)], fresh: bool) -> Option<Vec<u16>> {
    let mut vars = if fresh {
        user()?
    } else {
        std::env::vars_os()
            .map(|(k, v)| (key(&k), (k, v)))
            .collect()
    };
    for (name, value) in extra {
        vars.insert(key(name), (name.clone(), value.clone()));
    }
    let mut wsl = vars.remove("WSLENV").map(|(_, v)| v).unwrap_or_default();
    for name in ["COLORTERM", "TERM_PROGRAM", "TERM_PROGRAM_VERSION"] {
        if vars.contains_key(name)
            && !wsl
                .to_string_lossy()
                .split(':')
                .any(|v| v.split('/').next() == Some(name))
        {
            if !wsl.is_empty() {
                wsl.push(":");
            }
            wsl.push(name);
        }
    }
    vars.insert("WSLENV".into(), ("WSLENV".into(), wsl));
    let mut block = Vec::new();
    for (name, value) in vars.values() {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    Some(block)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn substitutions_are_case_insensitive_and_single_pass() {
        let vars = Vars::from([("BASE".into(), ("Base".into(), "%next%".into()))]);
        assert_eq!(expand("%Base%/%unknown%/%", &vars), "%next%/%unknown%/%");
    }
}
