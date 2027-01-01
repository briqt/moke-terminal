// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_domain::{
    EntryKind,
    files::{self, Icon, Sort, System},
};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    ffi::OsStr,
    sync::Arc,
};

pub type Key = Arc<OsStr>;
pub type Attributes<I> = (Key, Result<(I, Detail), &'static str>);
const BLOCK: usize = 2000;

#[derive(Clone, Debug)]
pub struct Anchor {
    pub name: Key,
    pub offset: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub sort: Sort,
    pub reverse: bool,
    pub hidden: bool,
    pub filter: String,
}

impl Default for View {
    fn default() -> Self {
        Self {
            sort: Sort::Name,
            reverse: false,
            hidden: false,
            filter: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    pub size: Option<u64>,
    pub modified: Option<i64>,
    pub mode: Option<u32>,
    pub hidden: bool,
    pub package: bool,
    pub link_directory: bool,
    pub offline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub key: Key,
    pub display: Arc<str>,
    pub kind: EntryKind,
    pub icon: Icon,
    pub hidden: bool,
    pub detail: Option<Result<Detail, &'static str>>,
}

impl Row {
    pub fn directory(&self) -> bool {
        self.kind == EntryKind::Directory
            || self
                .detail
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .is_some_and(|d| d.link_directory)
    }
    fn sort_key(&self) -> files::Row<'_> {
        let detail = self.detail.as_ref().and_then(|value| value.as_ref().ok());
        files::Row {
            name: &self.display,
            folder: self.directory(),
            size: detail.and_then(|d| d.size),
            modified: detail.and_then(|d| d.modified),
        }
    }
}

/// The host's evidence for a mutation is kept out of the presentation.
#[derive(Clone, Debug)]
pub struct Entry<I> {
    pub row: Arc<Row>,
    pub item: Option<I>,
    // A refresh can replace the object without changing its name or type.
    // Zero means the entry has survived since this directory was opened.
    kind_since: u64,
    file_since: u64,
}

#[derive(Debug)]
pub enum Block {
    /// Indices are in the resulting visible order. Apply insertions from left to right.
    Insert(Vec<(usize, Arc<Row>)>),
    Update(Vec<Arc<Row>>),
    Remove(Vec<Key>),
    Order {
        start: usize,
        names: Vec<Key>,
    },
    Selection {
        selected: bool,
        names: Vec<Key>,
    },
}

/// A single directory. Sort and filter indices, leaving the entries in place.
pub struct Listing<I> {
    system: System,
    entries: Vec<Entry<I>>,
    by_name: HashMap<Key, usize>,
    order: Vec<usize>,
    visible: Vec<usize>,
    selected: HashSet<Key>,
    anchor: Option<Anchor>,
    view: View,
    complete: bool,
}

fn blocks<T>(items: Vec<T>, wrap: impl Fn(Vec<T>) -> Block, into: &mut Vec<Block>) {
    let mut rest = items.into_iter();
    while rest.len() != 0 {
        into.push(wrap(rest.by_ref().take(BLOCK).collect()));
    }
}

impl<I: Eq> Listing<I> {
    pub fn new(system: System, view: View) -> Self {
        Self {
            system,
            entries: vec![],
            by_name: HashMap::new(),
            order: vec![],
            visible: vec![],
            selected: HashSet::new(),
            anchor: None,
            view,
            complete: false,
        }
    }

    pub fn get(&self, name: &OsStr) -> Option<&Entry<I>> {
        self.by_name.get(name).map(|&i| &self.entries[i])
    }

    /// A spelling match only suggests a probe. The filesystem decides
    /// whether two names identify the same entry in this directory.
    pub(super) fn spellings(&self) -> HashMap<String, Key> {
        if self.system == System::Linux {
            return HashMap::new();
        }
        self.by_name
            .keys()
            .filter_map(|k| Some((k.to_str()?.to_lowercase(), k.clone())))
            .collect()
    }

    pub fn rows(&self) -> impl ExactSizeIterator<Item = &Row> {
        self.visible.iter().map(|&i| self.entries[i].row.as_ref())
    }

    pub fn selection(&self) -> &HashSet<Key> {
        &self.selected
    }
    pub fn anchor(&self) -> Option<&Anchor> {
        self.anchor.as_ref()
    }
    pub fn view(&self) -> &View {
        &self.view
    }
    pub fn complete(&self) -> bool {
        self.complete
    }

    pub fn set_anchor(&mut self, anchor: Option<Anchor>) {
        if anchor
            .as_ref()
            .is_none_or(|a| self.by_name.contains_key(&a.name))
        {
            self.anchor = anchor;
        }
    }

    pub fn status(&self) -> Option<&'static str> {
        if !self.complete || !self.visible.is_empty() {
            return None;
        }
        Some(if self.entries.is_empty() {
            "files.empty"
        } else if !self.view.hidden && self.entries.iter().all(|entry| entry.row.hidden) {
            "files.onlyHidden"
        } else {
            "files.noMatches"
        })
    }

    fn compare(entries: &[Entry<I>], view: &View, left: usize, right: usize) -> Ordering {
        let a = &entries[left].row;
        let b = &entries[right].row;
        let (x, y) = (a.sort_key(), b.sort_key());
        let order = files::compare(view.sort, x, y).then_with(|| a.key.cmp(&b.key));
        if view.reverse && x.folder == y.folder {
            order.reverse()
        } else {
            order
        }
    }

    fn sort(&mut self) {
        self.order
            .sort_unstable_by(|&a, &b| Self::compare(&self.entries, &self.view, a, b));
    }

    fn matches(&self, i: usize) -> bool {
        let row = &self.entries[i].row;
        (self.view.hidden || !row.hidden) && files::matches_filter(&row.display, &self.view.filter)
    }

    // A refresh has no intermediate consumers. Build the index once
    // without sorting each incoming block or constructing discarded rows.
    pub(super) fn append_names(&mut self, names: impl IntoIterator<Item = (Key, EntryKind)>) {
        for (key, kind) in names {
            if key.is_empty()
                || key.as_ref() == OsStr::new(".")
                || key.as_ref() == OsStr::new("..")
                || self.by_name.contains_key(&key)
            {
                continue;
            }
            let display: Arc<str> = Arc::from(files::display_name(&key.to_string_lossy()));
            self.by_name.insert(key.clone(), self.entries.len());
            self.entries.push(Entry {
                item: None,
                kind_since: 0,
                file_since: 0,
                row: Arc::new(Row {
                    icon: files::icon(kind, false, &display),
                    hidden: files::hidden(self.system, &display, false),
                    key,
                    display,
                    kind,
                    detail: None,
                }),
            });
        }
    }

    pub fn names(&mut self, names: impl IntoIterator<Item = (Key, EntryKind)>) -> Vec<Block> {
        if self.complete {
            return vec![];
        }
        let first = self.entries.len();
        self.append_names(names);
        if first == self.entries.len() {
            return vec![];
        }
        let mut new: Vec<_> = (first..self.entries.len()).collect();
        if self.view.sort == Sort::Name {
            let cmp = |a, b| Self::compare(&self.entries, &self.view, a, b);
            new.sort_unstable_by(|&a, &b| cmp(a, b));
            let mut old = std::mem::take(&mut self.order).into_iter().peekable();
            self.order.reserve(self.entries.len());
            for n in new {
                while old.peek().is_some_and(|&i| cmp(i, n).is_lt()) {
                    self.order.push(old.next().unwrap());
                }
                self.order.push(n);
            }
            self.order.extend(old);
        } else {
            self.order.extend(new);
        }
        let mut inserted = vec![];
        let mut visible = Vec::with_capacity(self.order.len());
        for &i in &self.order {
            if self.matches(i) {
                if i >= first {
                    inserted.push((visible.len(), self.entries[i].row.clone()));
                }
                visible.push(i);
            }
        }
        self.visible = visible;
        let mut result = vec![];
        blocks(inserted, Block::Insert, &mut result);
        result
    }

    fn set_detail(&mut self, i: usize, result: Result<(I, Detail), &'static str>) {
        let entry = &mut self.entries[i];
        entry.item = None;
        let row = Arc::make_mut(&mut entry.row);
        row.detail = Some(result.map(|d| {
            entry.item = Some(d.0);
            row.hidden = files::hidden(self.system, &row.display, d.1.hidden);
            row.icon = if d.1.link_directory {
                Icon::Folder
            } else {
                files::icon(row.kind, d.1.package, &row.display)
            };
            d.1
        }));
    }
    pub(super) fn append_details(&mut self, details: Vec<Attributes<I>>) {
        for (key, result) in details {
            if let Some(&i) = self.by_name.get(&key) {
                self.set_detail(i, result);
            }
        }
    }

    pub fn details(&mut self, details: impl IntoIterator<Item = Attributes<I>>) -> Vec<Block> {
        if self.complete {
            return vec![];
        }
        let mut updated = vec![];
        let mut changed = false;
        for (key, result) in details {
            let Some(&i) = self.by_name.get(&key) else {
                continue;
            };
            let before = self.matches(i);
            self.set_detail(i, result);
            let after = self.matches(i);
            changed |= before != after;
            if before && after {
                updated.push(self.entries[i].row.clone());
            }
        }
        let mut result = if changed { self.refilter() } else { vec![] };
        blocks(updated, Block::Update, &mut result);
        result
    }

    fn refilter(&mut self) -> Vec<Block> {
        let mut result = vec![];
        let mut was = vec![false; self.entries.len()];
        let mut removed = vec![];
        for &i in &self.visible {
            was[i] = true;
            if !self.matches(i) {
                removed.push(self.entries[i].row.key.clone());
            }
        }
        for name in &removed {
            self.selected.remove(name);
        }
        blocks(removed, Block::Remove, &mut result);
        let mut inserted = vec![];
        self.visible.clear();
        for &i in &self.order {
            if self.matches(i) {
                if !was[i] {
                    inserted.push((self.visible.len(), self.entries[i].row.clone()));
                }
                self.visible.push(i);
            }
        }
        blocks(inserted, Block::Insert, &mut result);
        result
    }

    fn ordered(&self, into: &mut Vec<Block>) {
        for (chunk, rows) in self.visible.chunks(BLOCK).enumerate() {
            into.push(Block::Order {
                start: chunk * BLOCK,
                names: rows
                    .iter()
                    .map(|&i| self.entries[i].row.key.clone())
                    .collect(),
            });
        }
    }

    pub fn configure(&mut self, view: View) -> Vec<Block> {
        let sort = self.view.sort != view.sort || self.view.reverse != view.reverse;
        self.view = view;
        let reorder = sort && (self.complete || self.view.sort == Sort::Name);
        if reorder {
            self.sort();
        }
        let mut result = self.refilter();
        if reorder {
            self.ordered(&mut result);
        }
        result
    }

    pub fn finish(&mut self) -> Vec<Block> {
        self.complete = true;
        let mut result = vec![];
        if self.view.sort != Sort::Name
            || self
                .entries
                .iter()
                .any(|e| e.row.kind == EntryKind::Symlink && e.row.directory())
        {
            self.sort();
            self.visible = self
                .order
                .iter()
                .copied()
                .filter(|&i| self.matches(i))
                .collect();
            self.ordered(&mut result);
        }
        result
    }

    pub fn select(&mut self, names: impl IntoIterator<Item = Key>, selected: bool) -> Vec<Block> {
        let mut changed = vec![];
        for key in names {
            if let Some(&i) = self.by_name.get(&key)
                && self.matches(i)
                && if selected {
                    self.selected.insert(key.clone())
                } else {
                    self.selected.remove(&key)
                }
            {
                changed.push(key);
            }
        }
        let mut result = vec![];
        blocks(
            changed,
            |names| Block::Selection { selected, names },
            &mut result,
        );
        result
    }

    pub(super) fn finish_refresh(&mut self, previous: &Self, revision: u64) -> Option<Vec<Block>>
    where
        I: super::SameFile,
    {
        self.complete = true;
        // A complete order is a permutation of all indices. Reuse it as
        // the starting point so the sort can recognize an unchanged order.
        self.order = if previous.order.len() == self.entries.len() {
            previous.order.clone()
        } else {
            (0..self.entries.len()).collect()
        };
        self.sort();
        self.visible = self
            .order
            .iter()
            .copied()
            .filter(|&i| self.matches(i))
            .collect();
        for (index, entry) in self.entries.iter_mut().enumerate() {
            // Repeated listings often arrive in the same order.
            let previous = previous
                .entries
                .get(index)
                .filter(|old| old.row.key == entry.row.key)
                .or_else(|| previous.get(&entry.row.key));
            let same_kind = previous.filter(|old| {
                old.row.kind == entry.row.kind && old.row.directory() == entry.row.directory()
            });
            entry.kind_since = same_kind.map_or(revision, |old| old.kind_since);
            entry.file_since = same_kind
                .filter(|old| {
                    old.item
                        .as_ref()
                        .zip(entry.item.as_ref())
                        .is_some_and(|(a, b)| a.same_file(b))
                })
                .map_or(revision, |old| old.file_since);
        }
        self.restore(previous);
        self.updates_since(previous)
    }

    pub(super) fn accepts(&self, key: &OsStr, revision: u64, change: bool) -> bool {
        self.get(key).is_some_and(|entry| {
            revision >= entry.kind_since
                && (!change || entry.item.is_some() && revision >= entry.file_since)
        })
    }

    pub fn updates_since(&self, previous: &Self) -> Option<Vec<Block>> {
        if self.visible.len() != previous.visible.len() {
            return None;
        }
        let mut updates = vec![];
        for (&new, &old) in self.visible.iter().zip(&previous.visible) {
            let row = &self.entries[new].row;
            let prior = &previous.entries[old].row;
            if row.key != prior.key || row.kind != prior.kind {
                return None;
            }
            if row != prior {
                updates.push(row.clone());
            }
        }
        let mut out = vec![];
        blocks(updates, Block::Update, &mut out);
        Some(out)
    }
    pub fn restore(&mut self, previous: &Self) {
        let same = |name: &Key| {
            self.get(name).is_some_and(|now| {
                previous
                    .get(name)
                    .is_some_and(|then| then.row.kind == now.row.kind)
                    && self.matches(self.by_name[name])
            })
        };
        let selected = previous
            .selected
            .iter()
            .filter(|n| same(n))
            .cloned()
            .collect();
        self.anchor = previous.anchor.as_ref().filter(|a| same(&a.name)).cloned();
        self.selected = selected;
    }

    pub fn show(&self) -> Vec<Block> {
        let mut result = vec![];
        for (number, chunk) in self.visible.chunks(BLOCK).enumerate() {
            result.push(Block::Insert(
                chunk
                    .iter()
                    .enumerate()
                    .map(|(i, &n)| (number * BLOCK + i, self.entries[n].row.clone()))
                    .collect(),
            ));
        }
        blocks(
            self.selected.iter().cloned().collect(),
            |names| Block::Selection {
                selected: true,
                names,
            },
            &mut result,
        );
        result
    }
}
