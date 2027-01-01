// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One tree per tab. Pane IDs identify live sessions independently of their
//! position. All changes, including drag previews, leave the input intact.

mod geometry;
mod hit;
mod saved;
#[cfg(test)]
mod tests;

pub use geometry::{Corner, Divider, Metrics, PaneButtons, Point, Rect, Size, View};
pub use hit::{Action, Drag, DropResult, Zone};
pub use saved::{Invalid, restore, save};
use serde::Serialize;
use std::collections::BTreeSet;

pub type PaneId = u64;

// One flat destination per pane in a saved window.
const MAX_ROWS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    Row,
    Column,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Row,
            Self::Top | Self::Bottom => Axis::Column,
        }
    }

    fn before(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

// Fixed-point shares keep the sum exact across saves and repeated edits.
// Each split adds four levels of JSON inside the window record.
const TOTAL: u64 = 1 << 52;
const MAX_DEPTH: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Layout {
    root: Node,
    zoom: Option<PaneId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Node {
    Pane(PaneId),
    Split { axis: Axis, parts: Vec<Part> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Part {
    weight: u64,
    // A pane in the sibling which gave up space. It can itself be split later.
    from: Option<PaneId>,
    node: Node,
}

impl Layout {
    pub fn single(id: PaneId) -> Self {
        Self {
            root: Node::Pane(id),
            zoom: None,
        }
    }

    /// Tree order, also used for the flat list of saved destinations.
    pub fn panes(&self) -> Vec<PaneId> {
        let mut ids = Vec::new();
        self.root.visit(&mut |id| ids.push(id));
        ids
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.root.contains(id)
    }

    /// Resolve a selection against the surviving tree, including zoom.
    pub fn visible(&self, preferred: Option<PaneId>) -> PaneId {
        self.zoom
            .or_else(|| preferred.filter(|&id| self.contains(id)))
            .unwrap_or_else(|| self.panes()[0])
    }

    pub fn zoomed(&self) -> Option<PaneId> {
        self.zoom
    }

    /// Pass another pane to keep zoom while changing focus, or None to restore.
    pub fn zoom(&self, pane: Option<PaneId>) -> Self {
        let mut next = self.clone();
        if matches!(self.root, Node::Split { .. }) && pane.is_none_or(|id| self.root.contains(id)) {
            next.zoom = pane;
        }
        next
    }

    /// Split a slot, or insert the entire contents of a different tab.
    /// Use View::place for interactive changes subject to size constraints.
    pub fn insert(&self, target: PaneId, side: Side, other: &Self) -> Self {
        let incoming = other.panes();
        if !self.root.contains(target)
            || self.panes().len() + incoming.len() > MAX_ROWS
            || incoming.iter().any(|&id| self.root.contains(id))
        {
            return self.clone();
        }
        let mut root = self.root.clone();
        root.insert(target, side, &other.root);
        if root.depth() <= MAX_DEPTH {
            Self { root, zoom: None }
        } else {
            self.clone()
        }
    }

    pub fn split(&self, target: PaneId, side: Side, new: PaneId) -> Self {
        self.insert(target, side, &Self::single(new))
    }

    pub fn swap(&self, a: PaneId, b: PaneId) -> Self {
        if a == b || !self.root.contains(a) || !self.root.contains(b) {
            return self.clone();
        }
        // Swap the occupants. The shares and return paths belong to the slots.
        self.remap(|id| {
            if id == a {
                b
            } else if id == b {
                a
            } else {
                id
            }
        })
        .zoom(None)
    }

    fn before_move(&self, pane: PaneId, target: PaneId, side: Side) -> Option<Self> {
        if pane == target || !self.root.contains(pane) || self.root.adjacent(pane, target, side) {
            return None;
        }
        self.close(pane)
    }

    pub fn move_to(&self, pane: PaneId, target: PaneId, side: Side) -> Self {
        self.before_move(pane, target, side)
            .map(|base| base.split(target, side, pane))
            .filter(|next| next.root.contains(pane))
            .unwrap_or_else(|| self.clone())
    }

    /// None means that the last pane closed. An unknown ID changes nothing.
    pub fn close(&self, id: PaneId) -> Option<Self> {
        self.close_with_recipients(id).0
    }

    /// The receiving slot can contain a whole subtree. Report its occupants
    /// before collapsing parallel groups loses the boundary of that slot.
    pub fn close_with_recipients(&self, id: PaneId) -> (Option<Self>, Vec<PaneId>) {
        let mut recipients = Vec::new();
        if !self.contains(id) {
            return (Some(self.clone()), recipients);
        }
        let next = self
            .root
            .clone()
            .remove(id, &mut recipients)
            .map(|root| Self { root, zoom: None });
        (next, recipients)
    }

    /// A single pane is already an independent tab.
    pub fn detach(&self, id: PaneId) -> Option<(Self, Self)> {
        if !self.root.contains(id) {
            return None;
        }
        Some((self.close(id)?, Self::single(id)))
    }

    pub fn equalize(&self) -> Self {
        let mut next = self.clone();
        next.root.equalize();
        next.zoom = None;
        next
    }

    fn remap(&self, map: impl Fn(PaneId) -> PaneId) -> Self {
        let mut next = self.clone();
        next.root.remap(&map);
        next.zoom = next.zoom.map(map);
        next
    }
}

impl Node {
    fn visit(&self, f: &mut impl FnMut(PaneId)) {
        match self {
            Self::Pane(id) => f(*id),
            Self::Split { parts, .. } => parts.iter().for_each(|p| p.node.visit(f)),
        }
    }

    fn contains(&self, id: PaneId) -> bool {
        match self {
            Self::Pane(pane) => *pane == id,
            Self::Split { parts, .. } => parts.iter().any(|p| p.node.contains(id)),
        }
    }

    fn depth(&self) -> usize {
        match self {
            Self::Pane(_) => 0,
            Self::Split { parts, .. } => {
                1 + parts.iter().map(|p| p.node.depth()).max().unwrap_or(0)
            }
        }
    }

    fn remap(&mut self, map: &impl Fn(PaneId) -> PaneId) {
        match self {
            Self::Pane(id) => *id = map(*id),
            Self::Split { parts, .. } => {
                for part in parts {
                    part.from = part.from.map(map);
                    part.node.remap(map);
                }
            }
        }
    }

    fn adjacent(&self, pane: PaneId, target: PaneId, side: Side) -> bool {
        let Self::Split { axis, parts } = self else {
            return false;
        };
        let (a, b) = if side.before() {
            (pane, target)
        } else {
            (target, pane)
        };
        (*axis == side.axis()
            && parts
                .windows(2)
                .any(|p| p[0].node == Self::Pane(a) && p[1].node == Self::Pane(b)))
            || parts.iter().any(|p| p.node.adjacent(pane, target, side))
    }

    fn insert(&mut self, target: PaneId, side: Side, other: &Self) {
        if let Self::Split { parts, .. } = self {
            if let Some(part) = parts.iter_mut().find(|p| p.node.contains(target)) {
                part.node.insert(target, side, other);
                self.flatten();
            }
            return;
        }
        let mut parts = vec![
            Part {
                weight: TOTAL / 2,
                from: None,
                node: Self::Pane(target),
            },
            Part {
                weight: TOTAL / 2,
                from: Some(target),
                node: other.clone(),
            },
        ];
        if side.before() {
            parts.reverse();
        }
        *self = Self::Split {
            axis: side.axis(),
            parts,
        };
        self.flatten();
    }

    // Both insertion and collapsing a one-child branch can expose a group
    // parallel to its parent. Keep the group's total share while splicing it in.
    fn flatten(&mut self) {
        let Self::Split { axis, parts } = self else {
            return;
        };
        let Some(i) = parts
            .iter()
            .position(|p| matches!(&p.node, Self::Split { axis: a, .. } if a == axis))
        else {
            return;
        };
        let Part {
            mut weight,
            from,
            node,
        } = parts.remove(i);
        let Self::Split {
            parts: mut children,
            ..
        } = node
        else {
            unreachable!()
        };
        if weight < children.len() as u64 {
            // At the limit of fixed-point precision, borrow the few missing
            // units from the other siblings, keeping every child representable.
            weight = children.len() as u64;
            let weights: Vec<_> = parts.iter().map(|p| p.weight).collect();
            distribute(parts, TOTAL - weight, &weights);
        }
        let weights: Vec<_> = children.iter().map(|p| p.weight).collect();
        distribute(&mut children, weight, &weights);
        for child in &mut children {
            child.from = child.from.or(from);
        }
        parts.splice(i..i, children);
    }

    fn remove(self, id: PaneId, recipients: &mut Vec<PaneId>) -> Option<Self> {
        let Self::Split { axis, mut parts } = self else {
            return None;
        };
        let i = parts.iter().position(|p| p.node.contains(id))?;
        let mut part = parts.remove(i);
        if let Some(node) = part.node.remove(id, recipients) {
            part.node = node;
            parts.insert(i, part);
        } else {
            let recipient = part
                .from
                .and_then(|donor| parts.iter().position(|p| p.node.contains(donor)))
                .unwrap_or(i.saturating_sub(1));
            parts[recipient]
                .node
                .visit(&mut |pane| recipients.push(pane));
            parts[recipient].weight += part.weight;
        }
        if parts.len() == 1 {
            return Some(parts.remove(0).node);
        }
        for part in &mut parts {
            if part.from == Some(id) {
                part.from = None;
            }
        }
        let mut next = Self::Split { axis, parts };
        next.flatten();
        Some(next)
    }

    fn equalize(&mut self) {
        if let Self::Split { parts, .. } = self {
            let weights = vec![1; parts.len()];
            distribute(parts, TOTAL, &weights);
            for part in parts {
                part.node.equalize();
            }
        }
    }
}

// Round cumulative boundaries, reserving one unit per remaining child.
// A tiny share must never disappear just because its group was flattened.
fn distribute(parts: &mut [Part], total: u64, weights: &[u64]) {
    let sum = weights.iter().sum::<u64>() as u128;
    let mut cumulative = 0u128;
    let mut start = 0;
    let mut remaining = parts.len() as u64;
    for (part, &weight) in parts.iter_mut().zip(weights) {
        remaining -= 1;
        cumulative += weight as u128;
        let edge = ((cumulative * total as u128 + sum / 2) / sum) as u64;
        let end = edge.clamp(start + 1, total - remaining);
        part.weight = end - start;
        start = end;
    }
}

/// A single undo may span a detach or a tab merge. Supply all affected tabs
/// in their original order. IDs must not be reused while undo is available.
pub struct Undo {
    tabs: Vec<Layout>,
    panes: BTreeSet<PaneId>,
}

fn members(tabs: &[Layout]) -> Option<BTreeSet<PaneId>> {
    let mut ids = BTreeSet::new();
    tabs.iter()
        .flat_map(Layout::panes)
        .all(|id| ids.insert(id))
        .then_some(ids)
}

impl Undo {
    pub fn capture(tabs: &[Layout]) -> Option<Self> {
        Some(Self {
            tabs: tabs.to_vec(),
            panes: members(tabs)?,
        })
    }

    /// Consume the snapshot even on a mismatch. Never resurrect a closed
    /// destination or discard one opened since the change.
    pub fn apply(self, current: &[Layout]) -> Option<Vec<Layout>> {
        self.try_apply(current).ok()
    }

    /// A failed check must leave an advertised undo available to its owner.
    pub fn try_apply(self, current: &[Layout]) -> Result<Vec<Layout>, Self> {
        if members(current).as_ref() == Some(&self.panes) {
            Ok(self.tabs)
        } else {
            Err(self)
        }
    }
}
