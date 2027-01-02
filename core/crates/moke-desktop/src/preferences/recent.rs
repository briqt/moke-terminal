// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::local_shell::{HOST_MENU_LIMIT, host_menu};
use std::collections::HashMap;

// Config cards have no writable host record. Keep only opaque card IDs
// (source and alias) and connection times in the local settings document.
const RECENT: &str = "recentConfig";

impl Settings {
    pub fn touch_config(&mut self, id: &str, at: i64) {
        let entries = self
            .terminal
            .extra
            .entry(RECENT)
            .or_insert_with(|| json!({}));
        let Some(times) = entries.as_object_mut() else {
            return;
        };
        if times.get(id).and_then(Value::as_i64).unwrap_or_default() < at {
            times.insert(id.into(), at.into());
        }
        if times.len() > HOST_MENU_LIMIT {
            let mut rows: Vec<_> = times
                .iter()
                .map(|(id, time)| (time.as_i64().unwrap_or_default(), id.clone()))
                .collect();
            rows.sort_unstable();
            for (_, id) in rows.into_iter().take(times.len() - HOST_MENU_LIMIT) {
                times.remove(&id);
            }
        }
    }

    pub fn host_menu(&self, list: &mut Value) {
        let listed = crate::remote::listed_default(list, &self.shells.default);
        let times = self.terminal.extra.get(RECENT);
        let mut entries = Vec::new();
        let mut labels = HashMap::<String, Vec<_>>::new();
        for source in ["hosts", "config"] {
            for (index, card) in list
                .get_mut(source)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
                .enumerate()
            {
                if let Some(fields) = card.as_object_mut() {
                    fields.remove("menuShowAddress");
                }
                let Some(id) = card["id"].as_str() else {
                    continue;
                };
                let target = if source == "hosts" {
                    if card["auth"] == "unsupported" {
                        continue;
                    }
                    Target::Host(id.to_owned())
                } else {
                    if let Some(at) = times.and_then(|t| t[id].as_i64()).filter(|t| *t > 0) {
                        card["last"] = at.into();
                    }
                    if !crate::catalog::config::can_open(card) || card["hidden"] == true {
                        continue;
                    }
                    let Some(name) = card["name"].as_str() else {
                        continue;
                    };
                    Target::SshConfig(name.to_owned())
                };
                let label = menu_label(card);
                if !label.is_empty() {
                    labels
                        .entry(label.to_owned())
                        .or_default()
                        .push((source, index));
                }
                let at = card["last"]
                    .as_i64()
                    .unwrap_or_default()
                    .max(card["importedAt"].as_i64().unwrap_or_default());
                entries.push((at, target));
            }
        }
        // Resolve duplicate names across both sources, including cards
        // outside the short list. The display label never selects a host.
        for group in labels.values().filter(|cards| cards.len() > 1) {
            for &(source, index) in group {
                list[source][index]["menuShowAddress"] = true.into();
            }
        }
        // Stable sorting preserves the hosts page order for equal times
        // and fills unused slots with hosts that have never been opened.
        entries.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let ordered: Vec<_> = entries.into_iter().map(|(_, target)| target).collect();
        let pin = listed.as_ref().filter(|t| ordered.contains(t));
        list["menu"] = json!(host_menu(pin.unwrap_or(&Target::Auto), &ordered));
        list["menuAdd"] = json!(ordered.is_empty());
        list["default"] = json!(listed);
    }
}

fn menu_label(card: &Value) -> &str {
    card["name"]
        .as_str()
        .filter(|name| !name.is_empty())
        .or_else(|| card["address"].as_str())
        .unwrap_or_default()
}
