// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Whole-directory selection is a range plus exceptions, not a copy of
/// every filename. New rows are initially unselected in either mode.
#[derive(Clone, Default)]
pub(super) struct Keys {
    pub all: bool,
    pub exceptions: HashSet<Value>,
    count: usize,
}
impl Keys {
    pub fn set_all(&mut self, selected: bool, total: usize) {
        self.all = selected;
        self.count = if selected { total } else { 0 };
        self.exceptions.clear();
    }
    pub fn contains(&self, key: &Value) -> bool {
        self.all != self.exceptions.contains(key)
    }
    pub fn set(&mut self, key: &Value, select: bool) -> bool {
        if self.contains(key) == select {
            return false;
        }
        if select == self.all {
            self.exceptions.remove(key);
        } else {
            self.exceptions.insert(key.clone());
        }
        if select {
            self.count += 1
        } else {
            self.count -= 1
        }
        true
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    fn remove(&mut self, key: &Value) {
        if self.contains(key) {
            self.count -= 1
        }
        self.exceptions.remove(key);
    }
}
/// Keep raw keys, including names that are not UTF-8. Display strings
/// cannot identify a file, even within a single listing.
#[derive(Default)]
pub(super) struct Listing {
    pub revision: u64,
    newest: u64,
    pub location: Value,
    pub status: Value,
    pub error: Value,
    pub rows: Vec<Arc<Value>>,
    pub positions: HashMap<Value, usize>,
    pub selected: Keys,
    pub complete: bool,
    order: Vec<Arc<Value>>,
}

#[derive(Default)]
pub(super) enum Change {
    #[default]
    State,
    Rows(usize),
    Detail,
    Selection,
    Skip,
}

fn take_array(v: &mut Value) -> Vec<Value> {
    if let Value::Array(items) = v.take() {
        items
    } else {
        vec![]
    }
}

impl Listing {
    pub fn newest_revision(&self) -> u64 {
        self.newest
    }
    pub fn disconnected(&self) -> bool {
        self.status["code"] == "files.disconnected"
    }
    pub fn offset(&self) -> usize {
        usize::from(self.location["parent"] == true && !self.disconnected())
    }
    pub fn row(&self, pos: u32) -> Option<&Value> {
        self.rows
            .get((pos as usize).checked_sub(self.offset())?)
            .map(Arc::as_ref)
    }
    pub fn index(&self, key: &Value) -> Option<u32> {
        self.positions.get(key).map(|i| (i + self.offset()) as u32)
    }
    pub fn anchor(&self, y: f64) -> Option<(Value, i32)> {
        let top = (y as u32) / HEIGHT;
        Some((
            self.row(top)?["key"].clone(),
            y.round() as i32 - (top * HEIGHT) as i32,
        ))
    }

    pub fn apply(&mut self, event: &mut Value) -> Change {
        let rev = event["revision"].as_u64().unwrap_or_default();
        if rev != 0 && rev < self.newest {
            return Change::Skip;
        }
        let kind = text(&event["kind"]);
        let old = self.offset();
        if rev > 0 {
            // A refresh can advertise its destination while the previous
            // contents are still interactive. Keep their original revision.
            if self.newest != rev {
                self.order.clear()
            }
            self.newest = rev;
            if self.rows.is_empty()
                || matches!(kind, "reset" | "end" | "navigationError" | "status")
            {
                self.revision = rev;
            }
        }
        match kind {
            "reset" => {
                let old = std::mem::take(self);
                self.location = old.location;
                self.revision = old.revision;
                self.newest = old.newest;
                // Releasing metadata can take longer than drawing the first
                // screen of the next folder. Never drop a large tree on GTK.
                if old.rows.len() >= 2000 {
                    gio::spawn_blocking(move || {
                        drop((old.rows, old.positions, old.order, old.selected))
                    });
                }
                self.complete = false;
                self.status = Value::Null;
                return Change::Rows(0);
            }
            "location" => {
                if self.location["location"] != event["location"] {
                    self.status = Value::Null;
                    self.error = Value::Null;
                }
                self.location = event.take();
            }
            "end" => {
                self.complete = true;
            }
            "rows" => return self.block(&mut event["block"]),
            "status" => self.status = event["reason"].take(),
            "navigationError" => self.error = event["reason"].take(),
            _ => return Change::Skip,
        }
        if old != self.offset() {
            Change::Rows(0)
        } else {
            Change::State
        }
    }

    fn block(&mut self, b: &mut Value) -> Change {
        let from = if b["insert"].is_array() {
            // Each offset is in the final list. Merge the sorted runs in
            // one pass, with a fast path for contiguous appends.
            let insert = take_array(&mut b["insert"]);
            let Some(start) = insert.first().and_then(|e| e[0].as_u64()) else {
                return Change::Skip;
            };
            let start = (start as usize).min(self.rows.len());
            let mut rest = self.rows.split_off(start).into_iter();
            self.rows.reserve(insert.len() + rest.len());
            for mut pair in insert {
                let at = pair[0].as_u64().unwrap_or_default() as usize;
                self.rows
                    .extend(rest.by_ref().take(at.saturating_sub(self.rows.len())));
                if self.selected.all {
                    self.selected.exceptions.insert(pair[1]["key"].clone());
                }
                self.rows.push(Arc::new(pair[1].take()));
            }
            self.rows.extend(rest);
            start
        } else if b["update"].is_array() {
            for item in take_array(&mut b["update"]) {
                if let Some(i) = self.positions.get(&item["key"]) {
                    self.rows[*i] = Arc::new(item)
                }
            }
            return Change::Detail;
        } else if b["remove"].is_array() {
            let gone = take_array(&mut b["remove"]);
            let mut first = self.rows.len();
            for key in gone {
                if let Some(pos) = self.positions.remove(&key) {
                    first = first.min(pos);
                }
                self.selected.remove(&key);
            }
            self.rows
                .retain(|row| self.positions.contains_key(&row["key"]));
            first
        } else if b["order"].is_array() {
            let start = b["start"].as_u64().unwrap_or_default() as usize;
            if start == 0 {
                self.order.clear();
            }
            if start != self.order.len() {
                return Change::Skip;
            }
            for key in take_array(&mut b["order"]) {
                let Some(i) = self.positions.get(&key) else {
                    return Change::Skip;
                };
                self.order.push(self.rows[*i].clone());
            }
            if self.order.len() != self.rows.len() {
                return Change::Skip;
            }
            self.rows = std::mem::take(&mut self.order);
            0
        } else if let Some(all) = b["all"].as_bool() {
            self.selected.set_all(all, self.rows.len());
            return Change::Selection;
        } else if let Some(select) = b["selected"].as_bool() {
            for key in take_array(&mut b["keys"]) {
                if self.positions.contains_key(&key) {
                    self.selected.set(&key, select);
                }
            }
            return Change::Selection;
        } else {
            return Change::Skip;
        };
        for (index, row) in self.rows.iter().enumerate().skip(from) {
            self.positions.insert(row["key"].clone(), index);
        }
        Change::Rows(from + self.offset())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_directory_stream_uses_the_displayed_revision() {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../../../../core/crates/moke-desktop/src/file_panel/presentation/listing.json"
        ))
        .unwrap();
        let mut data = Listing::default();
        let mut anchor = Value::Null;
        for mut event in take_array(&mut fixture["events"]) {
            let revision = event["revision"].as_u64().unwrap();
            let kind = text(&event["kind"]).to_owned();
            anchor = event["anchor"].clone();
            data.apply(&mut event);
            if revision == 11 && kind != "end" {
                assert_eq!(data.revision, 10)
            }
        }
        let expected = &fixture["expected"];
        let keys: Vec<_> = data.rows.iter().map(|r| &r["key"]).collect();
        assert_eq!(json!(keys), expected["keys"]);
        assert_eq!(data.selected.len(), 1);
        assert!(data.selected.contains(&expected["selected"][0]));
        assert_eq!(data.rows[0]["key"], expected["folder"]);
        let at = data.index(&expected["sizeKey"]).unwrap();
        assert_eq!(
            data.row(at).unwrap()["detail"]["sizeLabel"],
            expected["sizeLabel"]
        );
        assert_eq!(data.revision, expected["revision"]);
        assert_eq!(anchor, expected["anchor"]);
        assert_eq!(
            data.anchor(f64::from(data.index(&anchor["key"]).unwrap() * HEIGHT + 7)),
            Some((anchor["key"].clone(), 7))
        );
    }
}
