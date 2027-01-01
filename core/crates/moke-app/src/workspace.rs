// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A tab owns a tree of session IDs, never a connection or a display surface.
//! The caller supplies the actual keyboard destination with each operation.
mod edit;
#[cfg(test)]
mod tests;

use crate::list::{Place, neighbor};
pub use edit::{Edit, Frame};
use moke_domain::split::{Layout, PaneId, Side, Undo};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Stale { revision: u64 },
    Invalid,
    Missing,
    Duplicate,
    NoSpace,
    Unchanged,
    Last,
    Expired,
}

type Result<T> = std::result::Result<T, Error>;

/// Lifetime changes must come from the session owner, after its normal
/// admission, confirmation and expiry checks. Edits cannot create sessions.
#[derive(Clone, Copy, Debug)]
pub enum Change {
    Open {
        view: PaneId,
        after: Option<PaneId>,
    },
    Split {
        view: PaneId,
        target: PaneId,
        side: Side,
        frame: Frame,
    },
    Close {
        view: PaneId,
        keep: bool,
    },
    Reopen(PaneId),
    Remove(PaneId),
    Edit(Edit),
}

#[derive(Debug)]
pub struct Outcome<'a> {
    pub revision: u64,
    pub tabs: &'a [Layout],
    pub current: Option<PaneId>,
    pub recipients: Vec<PaneId>,
    pub tab_closed: bool,
}

impl Outcome<'_> {
    /// The window still decides whether an open form prevents it from closing.
    pub fn last_closed(&self) -> bool {
        self.tab_closed && self.tabs.is_empty()
    }
}

struct Closed {
    tree: Layout,
    index: usize,
    next: Option<PaneId>,
}

struct Previous {
    trees: Undo,
    current: Option<PaneId>,
    edit: Edit,
}

#[derive(Default)]
pub struct Workspace {
    tabs: Vec<Layout>,
    revision: u64,
    previous: Option<Previous>,
    // Close undo has a separate lifetime, bounded by the host's grace period.
    hidden: BTreeMap<PaneId, Closed>,
}

/// Reserved for the settings sample, outside the space of live views.
pub const PREVIEW: PaneId = i64::MAX as u64;

pub fn valid_view(id: PaneId) -> bool {
    (1..PREVIEW).contains(&id)
}

impl Workspace {
    pub fn tabs(&self) -> &[Layout] {
        &self.tabs
    }

    /// A pane counts as soon as it has a slot, even during sign-in.
    pub fn has_other(&self, view: PaneId) -> bool {
        self.tabs.len() > 1
            || self
                .tabs
                .first()
                .is_some_and(|t| t.panes().into_iter().any(|id| id != view))
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn hidden(&self) -> impl Iterator<Item = PaneId> + '_ {
        self.hidden.keys().copied()
    }

    pub fn tab(&self, view: PaneId) -> Option<&Layout> {
        self.tabs.iter().find(|t| t.contains(view))
    }

    /// Only advance the caller's cursor after delivery. Focus alone is not
    /// a structural change and must not cause another tabs notification.
    pub fn event_since(&self, delivered: Option<u64>) -> Option<Value> {
        (delivered != Some(self.revision)).then(|| {
            let undo = self.previous.as_ref().map(|p| p.edit.description());
            json!({"revision":self.revision, "tabs":self.tabs, "undo":undo})
        })
    }

    /// Install the complete set before starting any restored session.
    pub fn restored(tabs: Vec<Layout>) -> Result<Self> {
        let mut ids = BTreeSet::new();
        for id in tabs.iter().flat_map(Layout::panes) {
            if !valid_view(id) {
                return Err(Error::Invalid);
            }
            if !ids.insert(id) {
                return Err(Error::Duplicate);
            }
        }
        Ok(Self {
            tabs,
            ..Self::default()
        })
    }

    fn index(&self, view: PaneId) -> Result<usize> {
        self.tabs
            .iter()
            .position(|t| t.contains(view))
            .ok_or(Error::Missing)
    }

    fn vacant(&self, view: PaneId) -> Result<()> {
        if !valid_view(view) {
            return Err(Error::Invalid);
        }
        if self.tab(view).is_some() || self.hidden.contains_key(&view) {
            return Err(Error::Duplicate);
        }
        Ok(())
    }

    /// For the last pane of the current tab, supply the sidebar before
    /// removal, with the actual host and fold state of each tab's first row.
    pub fn apply(
        &mut self,
        revision: u64,
        current: Option<PaneId>,
        change: Change,
        sidebar: &[Place<'_>],
    ) -> Result<Outcome<'_>> {
        if revision != self.revision {
            return Err(Error::Stale {
                revision: self.revision,
            });
        }
        // Destruction is a fact. Focus or the sidebar can still refer to the
        // previous revision while the host is retiring a batch of views.
        let removing = matches!(change, Change::Remove(_));
        let current = if removing || matches!(change, Change::Open { .. }) {
            current
                .and_then(|id| self.tab(id))
                .or_else(|| self.tabs.first())
                .map(|tab| tab.visible(current))
        } else {
            if let Some(id) = current {
                let tab = self.tab(id).ok_or(Error::Missing)?;
                if tab.zoomed().is_some_and(|zoom| zoom != id) {
                    return Err(Error::Invalid);
                }
            }
            current
        };
        let mut focus = current;
        let mut recipients = Vec::new();
        let mut tab_closed = false;
        let mut previous = None;
        match change {
            Change::Open { view, after } => {
                self.vacant(view)?;
                let at = after
                    .and_then(|anchor| self.index(anchor).ok())
                    .map_or(self.tabs.len(), |i| i + 1);
                self.tabs.insert(at, Layout::single(view));
                focus = Some(view);
            }
            Change::Split {
                view,
                target,
                side,
                frame,
            } => {
                self.vacant(view)?;
                let at = self.index(target)?;
                let next = frame.split(&self.tabs[at], target, side, view)?;
                self.tabs[at] = next;
                focus = Some(view);
            }
            Change::Remove(view) if self.hidden.remove(&view).is_some() => {
                // The closed view was already absent from both the event and
                // the file. Its expiry cannot invalidate a later layout edit.
                return Ok(self.outcome(current, Vec::new(), false));
            }
            Change::Remove(view) | Change::Close { view, .. } => {
                let keep = matches!(change, Change::Close { keep: true, .. });
                let at = self.index(view)?;
                let (remaining, returned) = self.tabs[at].close_with_recipients(view);
                recipients = returned;
                tab_closed = remaining.is_none();
                if tab_closed && keep && self.tabs.len() == 1 {
                    return Err(Error::Last);
                }
                if current == Some(view) {
                    focus = if tab_closed {
                        match self.next_tab(view, sidebar) {
                            Ok(next) => next,
                            Err(_) if removing => self
                                .tabs
                                .get(at + 1)
                                .or_else(|| at.checked_sub(1).and_then(|i| self.tabs.get(i)))
                                .map(|tab| tab.visible(None)),
                            Err(error) => return Err(error),
                        }
                    } else {
                        recipients.first().copied()
                    };
                }
                let tree = match remaining {
                    Some(layout) => std::mem::replace(&mut self.tabs[at], layout),
                    None => self.tabs.remove(at),
                };
                if keep {
                    let index = at + usize::from(!tab_closed);
                    let next = self.tabs.get(index).map(|t| t.panes()[0]);
                    self.hidden.insert(view, Closed { tree, index, next });
                }
            }
            Change::Reopen(view) => {
                let closed = self.hidden.remove(&view).ok_or(Error::Expired)?;
                self.reinsert(view, closed);
                focus = Some(view);
            }
            Change::Edit(Edit::Undo) => {
                let old = self.previous.take().ok_or(Error::Expired)?;
                match old.trees.try_apply(&self.tabs) {
                    Ok(tabs) => self.tabs = tabs,
                    Err(trees) => {
                        self.previous = Some(Previous { trees, ..old });
                        return Err(Error::Expired);
                    }
                }
                focus = old.current;
            }
            Change::Edit(edit) => {
                let (tabs, selected, returned) = self.edited(edit)?;
                if tabs == self.tabs {
                    return Err(Error::Unchanged);
                }
                previous = Some(Previous {
                    trees: Undo::capture(&self.tabs).ok_or(Error::Invalid)?,
                    edit,
                    current,
                });
                self.tabs = tabs;
                focus = selected.or(current);
                recipients = returned;
            }
        }
        self.previous = previous;
        self.revision += 1;
        Ok(self.outcome(focus, recipients, tab_closed))
    }

    fn outcome(
        &self,
        current: Option<PaneId>,
        recipients: Vec<PaneId>,
        tab_closed: bool,
    ) -> Outcome<'_> {
        Outcome {
            revision: self.revision,
            tabs: &self.tabs,
            current,
            recipients,
            tab_closed,
        }
    }

    fn next_tab(&self, gone: PaneId, sidebar: &[Place<'_>]) -> Result<Option<PaneId>> {
        if self.tabs.len() == 1 {
            return Ok(None);
        }
        let mut first: BTreeSet<_> = self.tabs.iter().map(|t| t.panes()[0]).collect();
        let tabs = sidebar
            .iter()
            .filter(|p| first.remove(&p.view))
            .map(|p| Place {
                view: p.view,
                host: p.host,
                folded: p.folded,
            })
            .collect::<Vec<_>>();
        if !first.is_empty() {
            return Err(Error::Missing);
        }
        let next = neighbor(&tabs, gone).ok_or(Error::Missing)?;
        Ok(Some(
            self.tab(next).and_then(Layout::zoomed).unwrap_or(next),
        ))
    }

    fn reinsert(&mut self, view: PaneId, closed: Closed) {
        // Never replace a different layout or bring back another closed pane.
        // An edited original tab survives; the returning session stands alone.
        if let Some(rest) = closed.tree.close(view)
            && let Some(at) = self.tabs.iter().position(|t| *t == rest)
        {
            self.tabs[at] = if closed.tree.zoomed().is_some() {
                closed.tree.zoom(Some(view))
            } else {
                closed.tree
            };
            return;
        }
        let at = closed
            .next
            .and_then(|id| self.index(id).ok())
            .unwrap_or_else(|| closed.index.min(self.tabs.len()));
        self.tabs.insert(at, Layout::single(view));
    }
}
