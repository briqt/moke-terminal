// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The cross-platform backup allowlist. Import under the same lock as
//! ordinary patches, comparing only preferences included in the preview.
use super::*;
use crate::remote::Result;
use moke_kernel::store::{StoreBytes, StoreStatus, SyncReply};

pub(crate) enum Change {
    Export,
    Import {
        expected: StoreBytes,
        values: StoreBytes,
    },
}

fn keys(os: &str, mut field: impl FnMut(&str, &str, &str)) {
    for (local, name, kind) in [
        ("theme", "theme_mode", "s"),
        ("schemeDark", "color_scheme_id", "s"),
        ("schemeLight", "color_scheme_id_light", "s"),
        ("highContrast", "high_contrast", "b"),
        ("confirmClose", "confirm_close_session", "b"),
        ("tmuxScroll", "tmux_scroll_setup", "b"),
        ("previewUpdates", "include_prerelease", "b"),
        ("copyOnSelect", "desktop_copy_on_select", "b"),
        ("rightClickPaste", "desktop_right_click_paste", "b"),
        ("newTabAtHome", "desktop_new_tab_at_home", "b"),
        ("restoreWindow", "desktop_restore_window", "b"),
        ("transparent", "desktop_transparent", "b"),
    ] {
        field(local, name, kind);
    }
    for (local, name, kind) in [
        ("font", "font", "i"),
        ("terminalTransparent", "terminal_transparent", "b"),
        ("terminalOpacity", "terminal_opacity", "i"),
    ] {
        field(local, &format!("{os}_{name}"), kind);
    }
}

fn enumeration(k: &str) -> bool {
    k == "theme"
}

fn export(s: &Settings, os: &str) -> Value {
    let current = read(s);
    let mut out = json!({});
    keys(os, |k, name, kind| {
        let v = &current[k];
        if !valid(k, v) {
            return;
        }
        let value = if enumeration(k) {
            Value::String(v.as_str().unwrap().to_ascii_uppercase())
        } else {
            v.clone()
        };
        out[name] = json!({"t":kind,"v":value});
    });
    out
}

fn import(s: &mut Settings, opaque: &mut document::Opaque, values: &Value, os: &str) -> Result<()> {
    let defaults = read(&Settings::default());
    let mut changes = json!({});
    keys(os, |k, name, kind| {
        let Some(field) = values.get(name) else {
            if k == "previewUpdates" {
                s.updates.remove(k);
            } else {
                changes[k] = defaults[k].clone();
            }
            return;
        };
        if field["t"] != kind {
            return;
        }
        let mut v = field["v"].clone();
        if enumeration(k) {
            let Some(text) = v
                .as_str()
                .filter(|t| t.bytes().all(|b| b.is_ascii_uppercase()))
            else {
                return;
            };
            v = text.to_ascii_lowercase().into();
        }
        if valid(k, &v) {
            changes[k] = v;
        }
    });
    Patch::new(&changes, |_| Err("invalid"))?.apply(s, opaque);
    Ok(())
}

impl Change {
    #[cfg(unix)]
    pub(crate) fn writing(&self) -> bool {
        matches!(self, Self::Import { .. })
    }

    pub(crate) fn run(
        self,
        s: &mut Settings,
        opaque: &mut document::Opaque,
        save: impl FnOnce(&Settings, &document::Opaque) -> Result<()>,
    ) -> Result<SyncReply> {
        use StoreStatus::*;
        let os = std::env::consts::OS;
        let before = export(s, os);
        let Self::Import { expected, values } = self else {
            return Ok(SyncReply::Exported {
                values: before.to_string().into_bytes().into(),
                language: String::new(),
            });
        };
        let parse = |data: StoreBytes| {
            serde_json::from_slice::<Value>(data.as_ref())
                .ok()
                .filter(Value::is_object)
                .ok_or("read")
        };
        let preferences = if before != parse(expected)? {
            Conflict
        } else {
            import(s, opaque, &parse(values)?, os)?;
            if before == export(s, os) {
                Unchanged
            } else {
                save(s, opaque)?;
                Saved
            }
        };
        Ok(SyncReply::Imported {
            preferences,
            language: Unchanged,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_and_phone_agree_on_typed_keys_and_ignore_foreign_fields() {
        let all: Value = serde_json::from_str(include_str!(
            "../../../../../app/src/test/resources/backup-preferences.json"
        ))
        .unwrap();
        for os in ["macos", "linux", "windows"] {
            let mut s = Settings::default();
            let mut o = Default::default();
            s.appearance.insert("sidebarWidth".into(), json!(325));
            assert!(export(&s, os).get("include_prerelease").is_none());
            import(&mut s, &mut o, &all, os).unwrap();
            let mut want = all.clone();
            want.as_object_mut().unwrap().retain(|name, _| {
                !["macos", "linux", "windows"]
                    .iter()
                    .any(|p| *p != os && name.starts_with(p))
            });
            assert_eq!(export(&s, os), want);
            assert_eq!(read(&s)["sidebarWidth"], 325);
            let mut invalid = want.clone();
            invalid["theme_mode"]["v"] = "SUNSET".into();
            invalid["high_contrast"]["t"] = "i".into();
            invalid["desktop_unknown"] = json!({"t":"b","v":true});
            invalid[format!("{os}_font")]["v"] = 99.into();
            import(&mut s, &mut o, &invalid, os).unwrap();
            assert_eq!(export(&s, os), want);
            import(&mut s, &mut o, &json!({}), os).unwrap();
            assert_eq!(export(&s, os), export(&Settings::default(), os));
        }
    }
}

#[test]
fn backup_can_reset_the_font_to_the_platform_default() {
    let os = std::env::consts::OS;
    let mut s = Settings::default();
    let mut opaque = document::Opaque::default();
    s.appearance.insert("font".into(), json!(0));
    let key = format!("{os}_font");
    assert_eq!(export(&s, os)[&key]["v"], 21);
    s.appearance.insert("font".into(), json!(37));
    let mut incoming = export(&s, os);
    incoming[&key]["v"] = 0.into();
    import(&mut s, &mut opaque, &incoming, os).unwrap();
    assert_eq!(read(&s)["font"], 21);
}
