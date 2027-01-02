// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Axis, Layout, Node, PaneId, Point, Rect, Side, View};

#[derive(Clone, Copy, Debug)]
pub enum Drag<'a> {
    Pane(PaneId),
    /// One pane from a multi-pane tab. A sole pane moves as the whole tab.
    FromTab {
        tab: &'a Layout,
        pane: PaneId,
    },
    Tab(&'a Layout),
}

impl Drag<'_> {
    fn normalized(self) -> Self {
        match self {
            Self::FromTab { tab, pane } if tab.root == Node::Pane(pane) => Self::Tab(tab),
            _ => self,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Edge(Side),
    Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    pub target: PaneId,
    pub zone: Zone,
}

/// On release, apply the destination and any remaining source together.
/// A whole tab leaves no source. Cancellation discards the preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropResult {
    Unchanged,
    NoSpace(Action),
    Change {
        action: Action,
        highlight: Rect,
        layout: Layout,
        source: Option<Layout>,
    },
}

impl View<'_> {
    /// Pass the previous action in this drag to retain the edge near a tie.
    pub fn hit(&self, drag: Drag<'_>, point: Point, previous: Option<Action>) -> DropResult {
        let Some(&(target, rect)) = self.panes().iter().find(|(_, r)| r.contains(point)) else {
            return DropResult::Unchanged;
        };
        let w = self.metrics.edge.max(rect.width().div_ceil(4));
        let h = self.metrics.edge.max(rect.height().div_ceil(4));
        let edges = [
            (Side::Left, point.x.abs_diff(rect.left), w),
            (Side::Right, point.x.abs_diff(rect.right - 1), w),
            (Side::Top, point.y.abs_diff(rect.top), h),
            (Side::Bottom, point.y.abs_diff(rect.bottom - 1), h),
        ];
        let drag = drag.normalized();
        let in_band = edges
            .iter()
            .filter(|(_, distance, band)| distance < band)
            .min_by_key(|(_, distance, _)| *distance);
        // A tab has no center. The nearest edge outside the bands only
        // participates when there is no eligible edge inside them.
        let tab = matches!(drag, Drag::Tab(_));
        let nearest = in_band.or_else(|| tab.then(|| edges.iter().min_by_key(|e| e.1).unwrap()));
        let mut zone = nearest.map_or(Zone::Center, |&(side, _, _)| Zone::Edge(side));
        if let Some(old) = previous.filter(|a| a.target == target && a.zone != zone) {
            let margin = self.metrics.hysteresis;
            let entering = in_band.is_some_and(|&(_, d, band)| d.saturating_add(margin) >= band);
            let retain = match old.zone {
                Zone::Center => !tab && entering,
                Zone::Edge(side) => {
                    let &(_, distance, band) = edges.iter().find(|e| e.0 == side).unwrap();
                    let near = nearest.is_none_or(|e| distance < e.1.saturating_add(margin));
                    let leaving = distance < band.saturating_add(margin);
                    match in_band {
                        // At a corner, preserve the old side near the diagonal
                        // even as it leaves its band. A tab can also enter a
                        // band from the unbanded center, in either direction.
                        Some(_) => near && (leaving || (tab && entering)),
                        None => leaving || (tab && near),
                    }
                }
            };
            if retain {
                zone = old.zone;
            }
        }
        self.preview(drag, Action { target, zone })
    }

    /// Menu and keyboard splits use the same fit check and result as a drop.
    pub fn place(&self, drag: Drag<'_>, target: PaneId, side: Side) -> DropResult {
        self.preview(
            drag,
            Action {
                target,
                zone: Zone::Edge(side),
            },
        )
    }

    /// Recheck the operation chosen by a drag or menu against this view.
    pub fn preview(&self, drag: Drag<'_>, action: Action) -> DropResult {
        let drag = drag.normalized();
        let Action { target, zone } = action;
        if !self.layout.root.contains(target) {
            return DropResult::Unchanged;
        }
        if let Drag::FromTab { tab, pane } = drag
            && (!tab.root.contains(pane)
                || tab.panes().iter().any(|&id| self.layout.root.contains(id)))
        {
            return DropResult::Unchanged;
        }
        let Zone::Edge(side) = zone else {
            let (pane, layout, source) = match drag {
                Drag::Pane(id) if id != target && self.layout.root.contains(id) => {
                    (id, self.layout.swap(id, target), None)
                }
                Drag::FromTab { tab, pane } => (
                    pane,
                    self.layout
                        .remap(|id| if id == target { pane } else { id })
                        .zoom(None),
                    Some(
                        tab.remap(|id| if id == pane { target } else { id })
                            .zoom(None),
                    ),
                ),
                _ => return DropResult::Unchanged,
            };
            let Some(highlight) = layout.view(self.bounds, self.metrics).rect(pane) else {
                return DropResult::Unchanged;
            };
            return DropResult::Change {
                action,
                highlight,
                layout,
                source,
            };
        };

        let (base, incoming, source) = match drag {
            Drag::Pane(id) => {
                let Some(rest) = self.layout.before_move(id, target, side) else {
                    return DropResult::Unchanged;
                };
                (rest, Layout::single(id), None)
            }
            Drag::FromTab { tab, pane } => (
                self.layout.zoom(None),
                Layout::single(pane),
                tab.close(pane),
            ),
            Drag::Tab(tab) => (self.layout.zoom(None), tab.clone(), None),
        };
        let layout = base.insert(target, side, &incoming);
        if layout == base || layout == *self.layout {
            return DropResult::Unchanged;
        }
        // Only spend the space of the target slot after the source has left.
        // A large sibling elsewhere must not make an undersized drop valid.
        let Some(slot) = base.view(self.bounds, self.metrics).rect(target) else {
            return DropResult::Unchanged;
        };
        let minimum = |axis: Axis| {
            let old = u64::from(axis.length(self.metrics.minimum));
            let new = incoming.root.minimum(axis, self.metrics);
            if side.axis() == axis {
                old + u64::from(self.metrics.divider) + new
            } else {
                old.max(new)
            }
        };
        if minimum(Axis::Row) > u64::from(slot.width())
            || minimum(Axis::Column) > u64::from(slot.height())
            || layout.root.minimum(Axis::Row, self.metrics) > u64::from(self.bounds.width())
            || layout.root.minimum(Axis::Column, self.metrics) > u64::from(self.bounds.height())
        {
            return DropResult::NoSpace(action);
        }
        let view = layout.view(self.bounds, self.metrics);
        let Some(highlight) = incoming
            .panes()
            .into_iter()
            .filter_map(|id| view.rect(id))
            .reduce(Rect::union)
        else {
            return DropResult::Unchanged;
        };
        DropResult::Change {
            action,
            highlight,
            layout,
            source,
        }
    }
}
