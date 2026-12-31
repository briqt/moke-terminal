// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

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
        if times.len() > 3 {
            let mut rows: Vec<_> = times
                .iter()
                .map(|(id, time)| (time.as_i64().unwrap_or_default(), id.clone()))
                .collect();
            rows.sort_unstable();
            for (_, id) in rows.into_iter().take(times.len() - 3) {
                times.remove(&id);
            }
        }
    }

    pub fn host_menu(&self, list: &mut Value) {
        let mut recent = Vec::new();
        for card in list["hosts"].as_array().into_iter().flatten() {
            if let (Some(id), Some(at)) = (card["id"].as_str(), card["last"].as_i64())
                && at > 0
            {
                recent.push((at, Target::Host(id.into())));
            }
        }
        if let Some(times) = self.terminal.extra.get(RECENT) {
            for card in list
                .get_mut("config")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(id) = card["id"].as_str()
                    && let Some(at) = times[id].as_i64()
                    && at > 0
                {
                    card["last"] = at.into();
                    if card["mode"] == "native"
                        && let Some(name) = card["name"].as_str()
                    {
                        recent.push((at, Target::SshConfig(name.into())));
                    }
                }
            }
        }
        recent.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
        let targets = recent
            .into_iter()
            .map(|(_, target)| target)
            .collect::<Vec<_>>();
        let default = &self.shells.default;
        let listed = crate::remote::listed_default(list, default);
        list["default"] = json!(listed);
        list["menu"] = json!(crate::local_shell::host_menu(
            listed.as_ref().unwrap_or(default),
            &targets
        ));
    }
}
