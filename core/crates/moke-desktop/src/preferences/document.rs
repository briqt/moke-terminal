// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Decode individual preferences independently. Opaque values stay in the
//! original JSON and are put back unless their field was explicitly edited.
use super::{Map, Preferences, Settings, Terminal, Value};
use crate::local_shell::{Known, Manual};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::io;

#[derive(Default)]
pub(crate) struct Opaque {
    fields: Vec<(String, Value)>,
    entries: Vec<(&'static str, usize, Value)>,
    pub(crate) unsupported_root: bool,
}

impl Opaque {
    fn filter_fields<T: DeserializeOwned>(
        &mut self,
        object: &mut Map<String, Value>,
        prefix: &str,
    ) {
        object.retain(|key, value| {
            let single = serde_json::json!({(key):value});
            let valid = serde_json::from_value::<T>(single).is_ok();
            if !valid {
                self.fields.push((format!("{prefix}/{key}"), value.take()));
            }
            valid
        });
    }

    fn filter_entries<T: DeserializeOwned>(
        &mut self,
        object: &mut Map<String, Value>,
        key: &'static str,
    ) {
        if let Some(Value::Array(rows)) = object.get_mut(key) {
            for (index, row) in std::mem::take(rows).into_iter().enumerate() {
                if T::deserialize(&row).is_ok() {
                    rows.push(row);
                } else {
                    self.entries.push((key, index, row));
                }
            }
        }
    }

    pub(crate) fn decode(mut doc: Value) -> (Settings, Self) {
        let mut opaque = Self::default();
        if doc.is_object()
            && let Ok(s) = Settings::deserialize(&doc)
        {
            return (s, opaque);
        }
        let Some(root) = doc.as_object_mut() else {
            opaque.unsupported_root = true;
            return (Settings::default(), opaque);
        };
        if let Some(Value::Object(shells)) = root.get_mut("shells") {
            opaque.filter_entries::<Known>(shells, "known");
            opaque.filter_entries::<Manual>(shells, "manual");
            opaque.filter_fields::<Preferences>(shells, "/shells");
        }
        if let Some(Value::Object(terminal)) = root.get_mut("terminal") {
            opaque.filter_fields::<Terminal>(terminal, "/terminal");
        }
        opaque.filter_fields::<Settings>(root, "");
        (
            serde_json::from_value(doc).expect("validated settings fields"),
            opaque,
        )
    }

    /// Replacing even a default-valued field is an explicit edit.
    pub(super) fn edited(&mut self, keys: &Map<String, Value>) {
        self.fields.retain(|(path, _)| match path.as_str() {
            "/shells" | "/shells/default" => !keys.contains_key("defaultShell"),
            "/terminal" => !keys.contains_key("confirmClose") && !keys.contains_key("newTabAtHome"),
            "/terminal/confirmClose" => !keys.contains_key("confirmClose"),
            "/terminal/newTabAtHome" => !keys.contains_key("newTabAtHome"),
            _ => true,
        });
    }

    pub(crate) fn encode(&self, settings: &Settings) -> io::Result<Vec<u8>> {
        if self.unsupported_root {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut doc = serde_json::to_value(settings)?;
        if !self.fields.is_empty() {
            let defaults = serde_json::to_value(Settings::default())?;
            for (path, value) in &self.fields {
                if let Some(slot) = doc.pointer_mut(path)
                    && Some(&*slot) == defaults.pointer(path)
                {
                    *slot = value.clone();
                }
            }
        }
        for &(key, i, ref row) in &self.entries {
            if let Some(items) = doc["shells"][key].as_array_mut() {
                items.insert(i.min(items.len()), row.clone());
            }
        }
        let mut bytes = serde_json::to_vec_pretty(&doc)?;
        bytes.push(b'\n');
        Ok(bytes)
    }
}
