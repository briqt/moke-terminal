// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Transient choices for one desktop import panel. The catalog still checks
//! the revision, permitted actions and dependencies when it saves the hosts.
#[cfg(any(windows, target_os = "macos", test))]
mod abi;
mod text;

use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

fn items(value: &Value) -> impl Iterator<Item = &Value> + Clone {
    value.as_array().into_iter().flatten()
}

struct Row {
    data: Value,
    wanted: bool,
    action: String,
}

impl Row {
    fn same(&self, next: &Value) -> bool {
        ["name", "status", "digest", "via", "savedName", "changes"]
            .iter()
            .all(|field| self.data[*field] == next[*field])
    }
}

#[derive(Default)]
pub struct ImportList {
    groups: Vec<Value>,
    rows: BTreeMap<u64, Row>,
    keys: Vec<Value>,
    agreed: Vec<String>,
    chinese: bool,
    notes: Vec<String>,
}

impl ImportList {
    fn load(&mut self, preview: &Value, only: Option<&str>) -> Option<()> {
        let old: HashMap<_, _> = self
            .rows
            .values()
            .map(|row| (row.data["name"].as_str().unwrap_or_default(), row))
            .collect();
        let mut groups = preview["groups"].as_array()?.clone();
        let hidden = &preview["codeHosts"];
        if let Some(name) = only
            && let Some(row) = items(hidden).find(|r| r["name"] == name)
        {
            groups.push(json!({"name":"","rows":[row]}));
        }
        // Unlisted entries can still be required as jump hosts.
        let mut rows = BTreeMap::new();
        for (row, visible) in groups
            .iter()
            .flat_map(|g| items(&g["rows"]))
            .map(|row| (row, true))
            .chain(items(hidden).map(|row| (row, false)))
        {
            let id = row["id"].as_u64()?;
            if rows.contains_key(&id) {
                continue;
            }
            let name = row["name"].as_str()?;
            let prior = old.get(name).filter(|r| r.same(row));
            let actions = &row["actions"];
            let action = prior
                .map(|r| r.action.as_str())
                .filter(|a| items(actions).any(|v| v == a))
                .or_else(|| actions[0].as_str())
                .unwrap_or_default();
            let wanted = visible
                && !action.is_empty()
                && prior.map_or_else(
                    || only.map_or(row["checked"] == true, |target| name == target),
                    |r| r.wanted,
                );
            rows.insert(
                id,
                Row {
                    data: row.clone(),
                    wanted,
                    action: action.to_owned(),
                },
            );
        }
        for group in &mut groups {
            group["rows"] = items(&group["rows"]).map(|row| row["id"].clone()).collect();
        }
        self.groups = groups;
        self.rows = rows;
        self.keys = items(&preview["keys"])
            .filter(|key| key["path"].as_str().is_some_and(|s| !s.is_empty()))
            .cloned()
            .collect();
        Some(())
    }

    fn open(&self, row: &Row) -> bool {
        !row.action.is_empty()
            && row.data["waitsFor"]
                .as_u64()
                .is_none_or(|id| self.rows.get(&id).is_some_and(|r| r.wanted))
    }

    /// Replace the preview, set a group or row, choose its action, or
    /// consent to the key files currently shown. Never read files here.
    pub fn edit(&mut self, change: &Value) -> Option<Value> {
        if let Some(preview) = change.get("preview") {
            self.chinese = change["chinese"] == true;
            self.notes = text::notes(preview, self.chinese);
            self.load(preview, change["only"].as_str())?;
        } else if let Some(group) = change["group"].as_u64() {
            let on = change["on"].as_bool()?;
            for id in items(&self.groups.get(usize::try_from(group).ok()?)?["rows"]) {
                let row = self.rows.get_mut(&id.as_u64()?)?;
                row.wanted = on && !row.action.is_empty();
            }
        } else if let Some(id) = change["row"].as_u64() {
            let row = self.rows.get_mut(&id)?;
            if let Some(action) = change["action"].as_str() {
                if !items(&row.data["actions"]).any(|a| a == action) {
                    return None;
                }
                row.action = action.to_owned();
                row.wanted = true;
            } else {
                row.wanted = change["on"].as_bool()? && !row.action.is_empty();
            }
        } else if !change["withKeys"].is_boolean() {
            return None;
        }
        let held: HashSet<_> = self
            .rows
            .values()
            .filter(|r| r.wanted && self.open(r))
            .filter_map(|r| r.data["brings"].as_u64())
            .collect();
        let mut selected = HashSet::new();
        let mut choices = Vec::new();
        let mut rows = Vec::new();
        for (&id, row) in &self.rows {
            let open = self.open(row);
            let held = held.contains(&id);
            let on = held || open && row.wanted;
            if on {
                selected.insert(id);
                choices.push(json!({"row":id,"action":row.action}));
            }
            let data = &row.data;
            let waiting = data["waitsFor"]
                .as_u64()
                .filter(|_| !open)
                .and_then(|id| self.rows.get(&id));
            rows.push(json!({"id":id,"name":data["name"],"target":text::target(data),
                "actions":data["actions"],"open":open,"held":held,"on":on,"action":row.action,
                "note":text::status(row,waiting,self.chinese),"extras":text::extras(row,self.chinese)}));
        }
        let groups: Vec<_> = self
            .groups
            .iter()
            .enumerate()
            .map(|(index, group)| {
                let eligible = items(&group["rows"])
                    .filter_map(Value::as_u64)
                    .filter(|id| self.open(&self.rows[id]));
                let count = eligible.clone().count();
                let on = eligible.filter(|id| selected.contains(id)).count();
                let check = (on == 0 || on == count).then_some(on != 0);
                json!({"id": index, "name": group["name"], "system": group["system"],
                   "rows": group["rows"], "open": count != 0, "on": check})
            })
            .collect();
        let keys: Vec<_> = self
            .keys
            .iter()
            .filter(|k| {
                items(&k["rows"])
                    .filter_map(Value::as_u64)
                    .any(|id| selected.contains(&id))
            })
            .collect();
        let paths: Vec<_> = keys
            .iter()
            .filter_map(|k| k["path"].as_str().map(str::to_owned))
            .collect();
        match change["withKeys"].as_bool() {
            Some(true) => self.agreed = paths,
            Some(false) => self.agreed.clear(),
            None if paths != self.agreed => self.agreed.clear(),
            None => {}
        }
        Some(
            json!({"groups":groups,"rows":rows,"choices":choices,"keys":keys,"agreed":self.agreed,"notes":self.notes}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_rows_only_accompany_a_selection_and_new_key_paths_need_new_consent() {
        let preview = json!({"groups":[{"rows":[
            {"id":1,"name":"app","checked":true,"actions":["add"],"brings":0},
            {"id":2,"name":"docs","actions":["add","update"]}]}],
            "codeHosts":[{"id":0,"name":"jump","checked":true,"actions":["add"]}],
            "keys":[{"path":"/first","rows":[1]},{"path":"/second","rows":[2]}]});
        let mut plan = ImportList::default();
        let edited = plan.edit(&json!({"preview":preview})).unwrap();
        assert_eq!(
            edited["choices"],
            json!([{"row":0,"action":"add"},{"row":1,"action":"add"}])
        );
        assert_eq!(
            plan.edit(&json!({"withKeys":true})).unwrap()["agreed"],
            json!(["/first"])
        );
        let next = plan.edit(&json!({"row":2,"action":"update"})).unwrap();
        assert_eq!(next["agreed"], json!([]));
        let next = plan.edit(&json!({"row":1,"on":false})).unwrap();
        assert_eq!(next["choices"], json!([{"row":2,"action":"update"}]));
    }
}
