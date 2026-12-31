// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Axis, Layout, PaneId, Point, Rect, Side, View};

#[derive(Clone, Copy, Debug)]
pub enum Drag<'a> {
    Pane(PaneId),
    FromTab { tab: &'a Layout, pane: PaneId },
    Tab(&'a Layout),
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

/// On release, use both returned layouts together. An empty source after
/// moving a tab or its last pane removes that tab. Cancellation discards both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drop {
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
    pub fn hit(&self, drag: Drag<'_>, point: Point, previous: Option<Action>) -> Drop {
        let Some(&(target, rect)) = self.panes().iter().find(|(_, r)| r.contains(point)) else {
            return Drop::Unchanged;
        };
        let w = self.metrics.edge.max(rect.width().div_ceil(4));
        let h = self.metrics.edge.max(rect.height().div_ceil(4));
        let edges = [
            (Side::Left, point.x.abs_diff(rect.left), w),
            (Side::Right, point.x.abs_diff(rect.right - 1), w),
            (Side::Top, point.y.abs_diff(rect.top), h),
            (Side::Bottom, point.y.abs_diff(rect.bottom - 1), h),
        ];
        let tab = matches!(drag, Drag::Tab(_));
        let nearest = edges
            .iter()
            .filter(|(_, distance, band)| tab || distance < band)
            .min_by_key(|(_, distance, _)| *distance);
        let mut zone = nearest.map_or(Zone::Center, |&(side, _, _)| Zone::Edge(side));
        if let Some(Action {
            target: last,
            zone: Zone::Edge(old),
        }) = previous
            && target == last
            && let Some(&(_, distance, band)) = edges.iter().find(|e| e.0 == old)
            && (tab || distance < band.saturating_add(self.metrics.hysteresis))
            && nearest.is_none_or(|&(_, d, _)| distance < d.saturating_add(self.metrics.hysteresis))
        {
            zone = Zone::Edge(old);
        }
        self.preview(drag, Action { target, zone })
    }

    /// Menu and keyboard splits use the same fit check and result as a drop.
    pub fn place(&self, drag: Drag<'_>, target: PaneId, side: Side) -> Drop {
        self.preview(
            drag,
            Action {
                target,
                zone: Zone::Edge(side),
            },
        )
    }

    fn preview(&self, drag: Drag<'_>, action: Action) -> Drop {
        let Action { target, zone } = action;
        if self.rect(target).is_none() {
            return Drop::Unchanged;
        }
        if let Drag::FromTab { tab, pane } = drag
            && (!tab.root.contains(pane)
                || tab.panes().iter().any(|&id| self.layout.root.contains(id)))
        {
            return Drop::Unchanged;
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
                _ => return Drop::Unchanged,
            };
            let Some(highlight) = layout.view(self.bounds, self.metrics).rect(pane) else {
                return Drop::Unchanged;
            };
            return Drop::Change {
                action,
                highlight,
                layout,
                source,
            };
        };

        let (base, incoming, source) = match drag {
            Drag::Pane(id) => {
                let Some(rest) = self.layout.before_move(id, target, side) else {
                    return Drop::Unchanged;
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
            return Drop::Unchanged;
        }
        // Only spend the space of the target slot after the source has left.
        // A large sibling elsewhere must not make an undersized drop valid.
        let Some(slot) = base.view(self.bounds, self.metrics).rect(target) else {
            return Drop::Unchanged;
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
            return Drop::NoSpace(action);
        }
        let view = layout.view(self.bounds, self.metrics);
        let Some(highlight) = incoming
            .panes()
            .into_iter()
            .filter_map(|id| view.rect(id))
            .reduce(Rect::union)
        else {
            return Drop::Unchanged;
        };
        Drop::Change {
            action,
            highlight,
            layout,
            source,
        }
    }
}
