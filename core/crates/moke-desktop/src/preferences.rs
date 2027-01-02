// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The desktop settings contract. Validate the whole change before taking
//! the write lock. Apply only the requested keys to the latest document.
pub(crate) mod backup;
pub(crate) mod document;
mod recent;
use crate::colors;
use crate::local_shell::{Catalog, Preferences, ShellId, Target};
use crate::remote::remote_default;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub shells: Preferences,
    pub appearance: Map<String, Value>,
    pub terminal: Terminal,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub updates: Map<String, Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Terminal {
    pub new_tab_at_home: bool,
    pub confirm_close: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
impl Default for Terminal {
    fn default() -> Self {
        Self {
            new_tab_at_home: false,
            confirm_close: true,
            extra: Default::default(),
        }
    }
}

pub fn kind(id: &ShellId) -> &'static str {
    match id {
        ShellId::PowerShell => "powerShell",
        ShellId::WindowsPowerShell => "windowsPowerShell",
        ShellId::Preview | ShellId::OtherPowerShell(_) => "preview",
        ShellId::Cmd => "cmd",
        ShellId::GitBash => "gitBash",
        ShellId::Wsl { .. } => "wsl",
        ShellId::Nu => "nu",
        ShellId::Msys2 => "msys2",
        ShellId::Cygwin => "cygwin",
        ShellId::Unix(_) => "unix",
        _ => "manual",
    }
}
pub fn identity(id: &ShellId) -> String {
    match id {
        ShellId::Wsl { name, .. } => format!("wsl:{name}"),
        ShellId::Unix(path) => format!("unix:{path}"),
        ShellId::Manual(key) => format!("manual:{key}"),
        ShellId::OtherPowerShell(key) => format!("preview:{key}"),
        _ => kind(id).into(),
    }
}
/// The last second of the year 9999, less a day for any time zone. Not every system knows later dates.
const LAST_DATE: u64 = 253_402_300_799 - 86_400;

fn valid(key: &str, v: &Value) -> bool {
    match key {
        "font" => matches!(v.as_u64(), Some(0 | 12..=72)),
        "terminalOpacity" => matches!(v.as_u64(), Some(10..=100)),
        "terminalTransparent" => v.is_boolean(),
        "sidebarWidth" => matches!(v.as_u64(), Some(200..=360)),
        "filesWidth" => matches!(v.as_u64(), Some(280..=560)),
        "filesOpen" => v.is_boolean(),
        "collapsed" | "transparent" | "newTabAtHome" | "confirmClose" | "copyOnSelect"
        | "rightClickPaste" | "tmuxScroll" | "restoreWindow" | "highContrast" | "checkUpdates"
        | "previewUpdates" => v.is_boolean(),
        // When a check last had an outcome, in seconds since 1970, and what it found.
        "updateCheck" => {
            v["at"].as_u64().is_some_and(|at| at <= LAST_DATE)
                && v["tag"].as_str().is_some_and(|tag| tag.len() <= 64)
        }
        "window" => crate::window::valid_bounds(v),
        "schemeDark" => v.as_str().is_some_and(|id| {
            let s = colors::schemes();
            s.pairs.iter().any(|p| p.dark == id) || s.more.iter().any(|m| m.id == id)
        }),
        "schemeLight" => v
            .as_str()
            .is_some_and(|id| colors::schemes().pairs.iter().any(|p| p.light == id)),
        "theme" => matches!(v.as_str(), Some("system" | "dark" | "light")),
        "defaultShell" => v.is_null() || v.is_string() || remote_default(v).is_some(),
        // What to call a default host once its record is gone.
        "defaultHostName" => v
            .as_str()
            .is_some_and(|name| name.len() <= 1024 && !name.chars().any(char::is_control)),
        _ => false,
    }
}
pub fn read(s: &Settings) -> Value {
    let default = match &s.shells.default {
        Target::Local(id) => identity(id).into(),
        target @ (Target::Host(_) | Target::SshConfig(_)) => json!(target),
        _ => Value::Null,
    };
    let mut data = json!({"theme":"system","transparent":true,"font":21,"rightClickPaste":false,"copyOnSelect":false,"tmuxScroll":true,"restoreWindow":true,"defaultShell":default,"newTabAtHome":s.terminal.new_tab_at_home,"confirmClose":s.terminal.confirm_close,"sidebarWidth":248,"collapsed":false,"defaultHostName":""});
    #[cfg(windows)]
    {
        data["window"] = Value::Null;
        data["drawingSurface"] = true.into();
    }
    data["filesWidth"] = 340.into();
    data["filesOpen"] = false.into();
    data["schemeDark"] = "default".into();
    data["schemeLight"] = "default_light".into();
    data["highContrast"] = false.into();
    data["terminalTransparent"] = false.into();
    data["terminalOpacity"] = 30.into();
    data["checkUpdates"] = true.into();
    // Up to the window: those who run a preview want the next one.
    data["previewUpdates"] = Value::Null;
    data["updateCheck"] = json!({"at": 0, "tag": ""});
    for key in [
        "terminalTransparent",
        "terminalOpacity",
        "theme",
        "schemeDark",
        "schemeLight",
        "highContrast",
        "transparent",
        "font",
        "rightClickPaste",
        "copyOnSelect",
        "defaultHostName",
        "tmuxScroll",
        "restoreWindow",
        "filesWidth",
        "filesOpen",
        "sidebarWidth",
        "collapsed",
        "checkUpdates",
        "previewUpdates",
        "updateCheck",
        "window",
    ] {
        let fields = if matches!(key, "checkUpdates" | "previewUpdates" | "updateCheck") {
            &s.updates
        } else if matches!(
            key,
            "copyOnSelect" | "defaultHostName" | "rightClickPaste" | "tmuxScroll" | "restoreWindow"
        ) {
            &s.terminal.extra
        } else {
            &s.appearance
        };
        #[cfg(windows)]
        let stored = if key == "window" {
            match crate::windows::storage::elevated() {
                Ok(true) => "adminWindow",
                Ok(false) => key,
                Err(_) => continue,
            }
        } else {
            key
        };
        #[cfg(not(windows))]
        let stored = key;
        if let Some(value) = fields.get(stored)
            && valid(key, value)
        {
            data[key] = value.clone();
        }
    }
    if data["font"] == 0 {
        data["font"] = 21.into();
    }
    data
}

/// The colors of a settings snapshot for the actual appearance of this window,
/// and whether text is adjusted for high contrast. Either the user or the
/// system asks for that.
pub fn terminal_colors(settings: &Value, dark: bool, system_high: bool) -> (colors::Palette, bool) {
    let (key, default) = if dark {
        ("schemeDark", "default")
    } else {
        ("schemeLight", "default_light")
    };
    let id = settings[key]
        .as_str()
        .filter(|_| valid(key, &settings[key]))
        .unwrap_or(default);
    (
        colors::palette(id, ""),
        system_high || settings["highContrast"] == true,
    )
}

pub fn default_id(catalog: Option<&Catalog>, key: &str) -> Result<ShellId, &'static str> {
    catalog
        .and_then(|catalog| {
            catalog
                .shells
                .iter()
                .find(|s| identity(&s.id) == key && s.program.is_some())
        })
        .map(|s| s.id.clone())
        .ok_or("missing")
}

pub struct Patch<'a> {
    values: &'a Map<String, Value>,
    target: Target,
    #[cfg(windows)]
    admin_window: bool,
}

impl<'a> Patch<'a> {
    pub fn new(
        patch: &'a Value,
        lookup: impl FnOnce(&str) -> Result<ShellId, &'static str>,
    ) -> Result<Self, &'static str> {
        let values = patch
            .as_object()
            .filter(|object| object.iter().all(|(k, v)| valid(k, v)))
            .ok_or("invalid")?;
        let target = match values.get("defaultShell") {
            Some(Value::String(key)) => Target::Local(lookup(key)?),
            Some(Value::Null) | None => Target::Auto,
            Some(value) => remote_default(value).ok_or("invalid")?,
        };
        Ok(Self {
            values,
            target,
            #[cfg(windows)]
            admin_window: values.contains_key("window")
                && crate::windows::storage::elevated().map_err(|_| "write")?,
        })
    }
    pub(crate) fn apply(self, settings: &mut Settings, opaque: &mut document::Opaque) {
        opaque.edited(self.values);
        for (k, v) in self.values {
            match k.as_str() {
                "newTabAtHome" => settings.terminal.new_tab_at_home = v == true,
                "confirmClose" => settings.terminal.confirm_close = v == true,
                "defaultShell" => settings.shells.default = self.target.clone(),
                "copyOnSelect" | "defaultHostName" | "rightClickPaste" | "tmuxScroll"
                | "restoreWindow" => {
                    settings.terminal.extra.insert(k.clone(), v.clone());
                }
                "checkUpdates" | "previewUpdates" | "updateCheck" => {
                    settings.updates.insert(k.clone(), v.clone());
                }
                #[cfg(windows)]
                "window" if self.admin_window => {
                    settings.appearance.insert("adminWindow".into(), v.clone());
                }
                _ => {
                    settings.appearance.insert(k.clone(), v.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
