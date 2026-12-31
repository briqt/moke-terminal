// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Axis, Layout, Node, PaneId, Side, TOTAL, distribute};
use std::cmp::Reverse;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// Half-open pixel bounds. A pane and its neighbor share an edge, never a pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(self) -> u32 {
        self.left.abs_diff(self.right.max(self.left))
    }

    pub fn height(self) -> u32 {
        self.top.abs_diff(self.bottom.max(self.top))
    }

    pub fn contains(self, p: Point) -> bool {
        (self.left..self.right).contains(&p.x) && (self.top..self.bottom).contains(&p.y)
    }

    fn range(self, axis: Axis) -> (i32, i32) {
        match axis {
            Axis::Row => (self.left, self.right),
            Axis::Column => (self.top, self.bottom),
        }
    }

    fn slice(self, axis: Axis, start: i32, end: i32) -> Self {
        match axis {
            Axis::Row => Self {
                left: start,
                right: end,
                ..self
            },
            Axis::Column => Self {
                top: start,
                bottom: end,
                ..self
            },
        }
    }

    pub(super) fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

impl Axis {
    fn cross(self) -> Self {
        match self {
            Self::Row => Self::Column,
            Self::Column => Self::Row,
        }
    }

    pub(super) fn length(self, size: Size) -> u32 {
        match self {
            Self::Row => size.width,
            Self::Column => size.height,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub minimum: Size,
    pub divider: u32,
    pub hit_width: u32,
    pub step: Size,
    pub edge: u32,
    pub hysteresis: u32,
    pub drag_threshold: u32,
}

impl Metrics {
    /// Scale logical distances once. Cell and non-content sizes are already
    /// measured in pixels. Callers can also supply explicit pixel metrics.
    pub fn new(scale: f64, cell: Size, chrome: Size) -> Option<Self> {
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let px = |n: f64| ((scale * n).round() as u32).max(1);
        Some(Self {
            minimum: Size {
                width: cell.width.checked_mul(20)?.checked_add(chrome.width)?,
                height: cell.height.checked_mul(5)?.checked_add(chrome.height)?,
            },
            divider: px(1.0),
            hit_width: px(8.0),
            step: Size {
                width: cell.width * 2,
                height: cell.height,
            },
            edge: px(48.0),
            hysteresis: px(8.0),
            drag_threshold: px(5.0),
        })
    }

    pub fn drag_started(self, start: Point, current: Point) -> bool {
        let dx = u128::from(start.x.abs_diff(current.x));
        let dy = u128::from(start.y.abs_diff(current.y));
        dx * dx + dy * dy > u128::from(self.drag_threshold).pow(2)
    }
}

#[derive(Clone, Debug)]
pub struct Divider {
    pub axis: Axis,
    pub rect: Rect,
    group: usize,
    index: usize,
}

// Store one set of split measurements per group, shared by its dividers.
struct Group {
    path: Vec<usize>,
    spans: Vec<u32>,
    minima: Vec<u64>,
}

pub struct View<'a> {
    pub(super) layout: &'a Layout,
    pub(super) bounds: Rect,
    pub(super) metrics: Metrics,
    panes: Vec<(PaneId, Rect)>,
    dividers: Vec<Divider>,
    groups: Vec<Group>,
}

impl Layout {
    pub fn view(&self, mut bounds: Rect, metrics: Metrics) -> View<'_> {
        bounds.right = bounds.right.max(bounds.left);
        bounds.bottom = bounds.bottom.max(bounds.top);
        let mut view = View {
            layout: self,
            bounds,
            metrics,
            panes: Vec::new(),
            dividers: Vec::new(),
            groups: Vec::new(),
        };
        if let Some(id) = self.zoom {
            view.panes.push((id, bounds));
        } else {
            view.place_node(&self.root, bounds, &mut Vec::new());
        }
        view
    }
}

impl Node {
    pub(super) fn minimum(&self, along: Axis, metrics: Metrics) -> u64 {
        let Self::Split { axis, parts } = self else {
            return along.length(metrics.minimum) as u64;
        };
        let sizes = parts.iter().map(|p| p.node.minimum(along, metrics));
        if *axis == along {
            sizes.sum::<u64>() + (parts.len() - 1) as u64 * metrics.divider as u64
        } else {
            sizes.max().unwrap_or(0)
        }
    }
}

impl View<'_> {
    pub fn panes(&self) -> &[(PaneId, Rect)] {
        &self.panes
    }

    pub fn rect(&self, id: PaneId) -> Option<Rect> {
        self.panes.iter().find(|p| p.0 == id).map(|p| p.1)
    }

    pub fn dividers(&self) -> &[Divider] {
        &self.dividers
    }

    fn place_node(&mut self, node: &Node, rect: Rect, path: &mut Vec<usize>) {
        match node {
            Node::Pane(id) => self.panes.push((*id, rect)),
            Node::Split { axis, parts } => {
                let axis = *axis;
                let (mut start, end) = rect.range(axis);
                let length = start.abs_diff(end);
                let count = parts.len() as u32;
                // Shrink the gaps first when even one pixel per child is at risk.
                let gap = self
                    .metrics
                    .divider
                    .min(length.saturating_sub(count) / (count - 1));
                let available = length - gap * (count - 1);
                let minima: Vec<_> = parts
                    .iter()
                    .map(|p| p.node.minimum(axis, self.metrics))
                    .collect();
                let weights: Vec<_> = parts.iter().map(|p| p.weight).collect();
                let spans = allocate(available, &weights, &minima);
                let group = self.groups.len();
                self.groups.push(Group {
                    path: path.clone(),
                    spans,
                    minima,
                });
                for (index, part) in parts.iter().enumerate() {
                    let stop = start.saturating_add_unsigned(self.groups[group].spans[index]);
                    path.push(index);
                    self.place_node(&part.node, rect.slice(axis, start, stop), path);
                    path.pop();
                    if index + 1 < parts.len() {
                        start = stop.saturating_add_unsigned(gap);
                        self.dividers.push(Divider {
                            axis,
                            rect: rect.slice(axis, stop, start),
                            group,
                            index,
                        });
                    }
                }
            }
        }
    }

    /// Give the centered grab area priority over a pane click.
    pub fn divider_at(&self, point: Point) -> Option<usize> {
        if !self.bounds.contains(point) {
            return None;
        }
        self.dividers
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let (a, b) = d.rect.range(d.axis);
                let (lo, hi) = d.rect.range(d.axis.cross());
                let (across, along) = match d.axis {
                    Axis::Row => (point.x, point.y),
                    Axis::Column => (point.y, point.x),
                };
                let width = a.abs_diff(b).max(self.metrics.hit_width) as i64;
                let delta = 2 * across as i64 + 1 - a as i64 - b as i64;
                ((lo..hi).contains(&along) && (-width..width).contains(&delta))
                    .then_some((delta.abs(), i))
            })
            .min()
            .map(|(_, i)| i)
    }

    /// Positive motion is to the right or down. Use the original view for
    /// every preview in one gesture, with the total delta from pointer-down.
    pub fn resize(&self, divider: usize, delta: i64) -> Layout {
        self.change(divider, Some(delta))
    }

    pub fn equalize_pair(&self, divider: usize) -> Layout {
        self.change(divider, None)
    }

    fn change(&self, divider: usize, delta: Option<i64>) -> Layout {
        let Some(d) = self.dividers.get(divider) else {
            return self.layout.clone();
        };
        let group = &self.groups[d.group];
        let i = d.index;
        let total = group.spans[i] + group.spans[i + 1];
        // After the window shrinks, let a compressed child recover gradually.
        // A drag cannot shrink it further or jump it up to its normal minimum.
        let minimum = |k: usize| {
            let size = group.minima[k];
            if delta.is_some() {
                size.min(u64::from(group.spans[k])).max(1)
            } else {
                size.max(1)
            }
        };
        let low = minimum(i);
        let high = minimum(i + 1);
        if low + high > u64::from(total) {
            return self.layout.clone();
        }
        let desired = match delta {
            None => i64::from(total.div_ceil(2)),
            Some(px) => i64::from(group.spans[i]).saturating_add(px),
        };
        let first = desired.clamp(low as i64, i64::from(total) - high as i64) as u32;
        // A very small share can round to zero when the minimum is zero.
        // Clamping must not move the divider against the gesture.
        if let Some(delta) = delta {
            let moved = i64::from(first) - i64::from(group.spans[i]);
            if moved == 0 || moved.signum() != delta.signum() {
                return self.layout.clone();
            }
        }
        let mut next = self.layout.clone();
        let mut node = &mut next.root;
        for &k in &group.path {
            let Node::Split { parts, .. } = node else {
                unreachable!()
            };
            node = &mut parts[k].node;
        }
        let Node::Split { parts, .. } = node else {
            unreachable!()
        };
        // Preserve the other shares across window size changes. For odd pixel
        // counts a double-click still requests a true 1:1 proportion.
        let mut weights: Vec<_> = group.spans.iter().map(|&n| 2 * u64::from(n)).collect();
        if delta.is_none() && low.max(high) * 2 <= u64::from(total) {
            weights[i] = u64::from(total);
            weights[i + 1] = u64::from(total);
        } else {
            weights[i] = 2 * u64::from(first);
            weights[i + 1] = 2 * u64::from(total - first);
        }
        let pair = parts[i].weight + parts[i + 1].weight;
        distribute(&mut parts[i..=i + 1], pair, &weights[i..=i + 1]);
        let shares: Vec<_> = parts.iter().map(|p| p.weight).collect();
        let spans = allocate(group.spans.iter().sum(), &shares, &group.minima);
        // Releasing a pinned child can otherwise shift unrelated borders.
        // Rebase on measured sizes only when the pair cannot move in isolation.
        if spans[..i] != group.spans[..i]
            || spans[i + 2..] != group.spans[i + 2..]
            || (delta.is_some() && spans[i] != first)
        {
            distribute(parts, TOTAL, &weights);
        }
        next
    }

    /// Prefer a shared edge, then the largest overlap and nearest center.
    pub fn neighbor(&self, id: PaneId, side: Side) -> Option<PaneId> {
        if self.layout.zoomed().is_some() {
            return self
                .layout
                .zoom(None)
                .view(self.bounds, self.metrics)
                .neighbor(id, side);
        }
        let here = self.rect(id)?;
        let axis = side.axis();
        let (start, end) = here.range(axis);
        let (lo, hi) = here.range(axis.cross());
        self.panes
            .iter()
            .filter_map(|&(other, rect)| {
                let (a, b) = rect.range(axis);
                let (c, d) = rect.range(axis.cross());
                let gap = if side.before() {
                    i64::from(start) - i64::from(b)
                } else {
                    i64::from(a) - i64::from(end)
                };
                let overlap = i64::from(hi.min(d)) - i64::from(lo.max(c));
                let distance = (i64::from(lo) + i64::from(hi) - i64::from(c) - i64::from(d)).abs();
                (other != id && gap >= 0 && overlap > 0 && a < b)
                    .then_some(((gap, Reverse(overlap), distance), other))
            })
            .min_by_key(|p| p.0)
            .map(|p| p.1)
    }

    /// Move the border facing the arrow. At the outside edge use the opposite
    /// border, still moving in the direction of the arrow.
    pub fn adjust(&self, pane: PaneId, side: Side) -> Layout {
        let Some(rect) = self.rect(pane) else {
            return self.layout.clone();
        };
        let axis = side.axis();
        let (start, end) = rect.range(axis);
        let (lo, hi) = rect.range(axis.cross());
        for before in [side.before(), !side.before()] {
            if let Some(i) = self.dividers.iter().position(|d| {
                let (a, b) = d.rect.range(axis);
                let (c, e) = d.rect.range(axis.cross());
                d.axis == axis && c < hi && e > lo && if before { b == start } else { a == end }
            }) {
                let step = i64::from(axis.length(self.metrics.step));
                return self.resize(i, if side.before() { -step } else { step });
            }
        }
        self.layout.clone()
    }
}

// Freeze undersized children, then divide the rest at rounded cumulative
// boundaries. If the window is too small, keep the proportions with a
// one-pixel floor where possible. Never write that compromise into the tree.
fn allocate(length: u32, weights: &[u64], minima: &[u64]) -> Vec<u32> {
    let compressed = minima.iter().sum::<u64>() > u64::from(length);
    let mut pixels = u64::from(length);
    let mut units = TOTAL;
    let mut spans = vec![None; weights.len()];
    loop {
        let mut pinned = false;
        for (i, &weight) in weights.iter().enumerate() {
            let floor = if compressed {
                u64::from(length as usize >= weights.len())
            } else {
                minima[i]
            };
            if spans[i].is_none()
                && (pixels as u128 * weight as u128) < floor as u128 * units as u128
            {
                spans[i] = Some(floor as u32);
                units -= weight;
                pixels -= floor;
                pinned = true;
            }
        }
        if !pinned {
            break;
        }
    }
    let mut start = 0;
    let mut cumulative = 0u128;
    spans
        .into_iter()
        .zip(weights)
        .map(|(fixed, &weight)| {
            fixed.unwrap_or_else(|| {
                cumulative += weight as u128;
                let end =
                    ((cumulative * pixels as u128 + u128::from(units / 2)) / units as u128) as u32;
                let span = end - start;
                start = end;
                span
            })
        })
        .collect()
}

/// Available actions in the focused pane's title, before measuring text.
/// Drop the directory first if it would displace the title or these actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneButtons {
    All,
    More,
    Hidden,
}

impl PaneButtons {
    pub fn for_width(logical_width: u32, focused: bool) -> Self {
        match logical_width {
            _ if !focused => Self::Hidden,
            0..200 => Self::Hidden,
            200..320 => Self::More,
            _ => Self::All,
        }
    }
}

/// Where the shared controls fit given the top-right pane's logical width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    All,
    Files,
    More,
    SeparateTitle,
}

impl Corner {
    pub fn for_width(logical_width: u32) -> Self {
        match logical_width {
            0..290 => Self::SeparateTitle,
            290..340 => Self::More,
            340..=360 => Self::Files,
            _ => Self::All,
        }
    }
}
