// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::remote::Catalog;
use moke_app::workspace::Workspace;
use moke_domain::split::{self, Layout};

/// Prepared without starting connections. Install the plan only after the
/// host has checked cancellation and before opening any of its destinations.
pub struct Plan {
    pub workspace: Workspace,
    pub current: Option<u64>,
    pub rows: Vec<(u64, Initial)>,
}

/// Facts supplied for each visible or background row in tree order.
/// Every row must be classified, even when it has no destination to save.
pub enum Source<'a> {
    Saved(&'a Pane),
    Opening {
        previous: &'a Pane,
        title: &'a str,
    },
    Session {
        previous: Option<&'a Pane>,
        link: Option<&'a Link>,
        shell: Option<&'a str>,
        title: &'a str,
        directory: Option<&'a str>,
    },
    /// No witnessed destination yet. Omit this row only, including first
    /// login or trust prompts, failed opens and unresolved defaults. A
    /// reconnect with a known destination uses Opening or Saved instead.
    Unwitnessed,
}

fn rows(count: usize) -> Vec<Option<u64>> {
    (1..=count as u64).map(Some).collect()
}

fn grouped(tabs: &[Layout]) -> Read<Option<Value>> {
    split::save(tabs).map_err(|_| Invalid::Unsupported)
}

impl Window {
    pub(super) fn read_splits(&mut self, saved: &Value) -> Read<()> {
        let layouts = match split::restore(Some(saved), &rows(self.tabs.len())) {
            Ok(tabs) => tabs,
            Err(split::Invalid::Unsupported | split::Invalid::Malformed) => return Ok(()),
        };
        // The flat active index remains authoritative for older readers.
        let selected = self.active as u64 + 1;
        if layouts
            .iter()
            .any(|tab| tab.contains(selected) && tab.zoomed().is_some_and(|v| v != selected))
        {
            return Ok(());
        }
        self.splits = grouped(&layouts)?;
        Ok(())
    }

    pub async fn prepare(self, catalog: &Catalog) -> Read<Plan> {
        let listing = self.listing(catalog).await;
        self.plan(listing.as_ref())
    }

    pub(super) fn plan(self, listing: Option<&Value>) -> Read<Plan> {
        let trees = split::restore(self.splits.as_ref(), &rows(self.tabs.len()))
            .map_err(|_| Invalid::Corrupt)?;
        let workspace = Workspace::restored(trees).map_err(|_| Invalid::Corrupt)?;
        let current = (!self.tabs.is_empty()).then_some(self.active as u64 + 1);
        let visible = current.and_then(|id| workspace.tab(id));
        let starts = |i: usize| {
            visible.is_some_and(|tab| {
                let id = i as u64 + 1;
                tab.zoomed()
                    .map_or_else(|| tab.contains(id), |zoom| zoom == id)
            })
        };
        let rows = (1..).zip(self.initial(listing, starts)).collect();
        Ok(Plan {
            workspace,
            current,
            rows,
        })
    }

    /// Pass None only while loading the previous window or installing its
    /// complete row set. This is the sole deferral: installation (or the
    /// decision to start empty) must trigger a fresh capture. A read error
    /// that protects the previous file must leave the writer disabled.
    /// Once ready, neither a login prompt nor delayed focus can stall saves.
    pub fn capture<'a>(
        ready: Option<&Workspace>,
        current: Option<u64>,
        source: impl FnMut(u64) -> Source<'a>,
    ) -> Read<Option<Self>> {
        ready
            .map(|w| Self::capture_ordered(w.tabs(), current, source))
            .transpose()
    }

    pub fn capture_listed<'a>(
        workspace: &Workspace,
        sections: &crate::session::list::Sections,
        current: Option<u64>,
        source: impl FnMut(u64) -> Source<'a>,
    ) -> Read<Self> {
        use std::collections::BTreeMap;
        // The file follows sidebar order, which can differ from insertion
        // order when hosts are interleaved. Reorder whole tabs only.
        let listed = sections
            .last()
            .iter()
            .flat_map(|s| s["views"].as_array().into_iter().flatten())
            .filter_map(Value::as_u64);
        let tabs = workspace.tabs();
        let positions: BTreeMap<_, _> = listed.enumerate().map(|(i, id)| (id, i)).collect();
        let mut order: Vec<_> = tabs.iter().collect();
        order.sort_by_cached_key(|tab| {
            positions
                .get(&tab.panes()[0])
                .copied()
                .unwrap_or(usize::MAX)
        });
        Self::capture_ordered(order, current, source)
    }

    fn capture_ordered<'a, 'b>(
        order: impl IntoIterator<Item = &'b Layout>,
        current: Option<u64>,
        mut source: impl FnMut(u64) -> Source<'a>,
    ) -> Read<Self> {
        let mut tabs = Vec::new();
        let mut trees = Vec::new();
        let mut active = 0;
        for tab in order {
            let start = tabs.len();
            let mut tree = Some(tab.clone());
            for id in tab.panes() {
                if let Some(pane) = source(id).snapshot() {
                    tabs.push(pane);
                } else {
                    tree = tree.and_then(|t| t.close(id));
                }
            }
            let Some(mut tree) = tree else { continue };
            if let Some(id) = tab.zoomed().filter(|&id| tree.contains(id)) {
                tree = tree.zoom(Some(id));
            }
            // Prefer a visible member of the original tab even when the
            // selected row was pruned. Otherwise keep the first surviving tab.
            if trees.is_empty() || current.is_some_and(|id| tab.contains(id)) {
                let selected = tree.visible(current);
                active = start + tree.panes().iter().position(|&id| id == selected).unwrap();
            }
            trees.push(tree);
        }
        Ok(Self {
            tabs,
            active,
            splits: grouped(&trees)?,
        })
    }
}

impl Source<'_> {
    fn snapshot(self) -> Option<Pane> {
        match self {
            Self::Unwitnessed => None,
            Self::Saved(old) => Some(old.clone()),
            Self::Opening { previous, title } => Some(Pane {
                title: title.to_owned(),
                ..previous.clone()
            }),
            Self::Session {
                previous,
                link,
                shell,
                title,
                directory,
            } => {
                let directory = directory
                    .or_else(|| previous.map(|p| p.dir.as_str()))
                    .unwrap_or_default();
                Pane::snapshot(previous, link, shell, title, directory)
            }
        }
    }
}

impl Plan {
    /// Same startup rows for both hosts. A missing card is still a
    /// destination and must not silently fall back to a local shell.
    pub fn reply(&self) -> Value {
        let entries: Vec<_> =
            self.rows
                .iter()
                .map(|(view, initial)| {
                    let pane = &initial.pane;
                    let mut row = json!({"view":view,"title":pane.title,
                "label":pane.label(initial.card.as_ref()),"start":initial.action == Action::Start});
                    match &pane.open {
                        Open::Shell(id) => {
                            row["shell"] = id.clone().into();
                            row["manual"] = (initial.action == Action::Manual).into();
                        }
                        Open::Host(host) => {
                            row["host"] = initial.card.clone().unwrap_or_else(
                                || json!({"source":host.source,"id":host.id,"name":""}),
                            )
                        }
                    }
                    row
                })
                .collect();
        json!({"active":self.current.unwrap_or(1)-1,"tabs":entries})
    }
}
