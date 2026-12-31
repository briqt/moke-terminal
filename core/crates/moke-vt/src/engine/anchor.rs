// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Selections owned by the engine. A gesture names a cell of a frame the
//! host actually drew. The engine resolves it through the identity of that
//! frame, proves which rows still show what was drawn, follows the
//! selection through history and revokes it once its content changes.
use super::*;
use crate::{Point, Row, Span, Width};
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::LazyLock;

mod pointer;
pub use pointer::{Granularity, Pointer, PointerStep};

/// Confirmed frames whose identity remains resolvable.
const SHOWN: usize = 4;
/// Frames with more rows are never registered.
const SHOWN_ROWS: usize = 1024;

// Keyed per process, so remote output cannot aim for a collision.
static KEYS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
fn hasher() -> impl Hasher {
    KEYS.build_hasher()
}

/// A cell of a drawn frame, in that frame's grid coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameCell {
    pub frame_id: i64,
    pub row: i32,
    pub col: u16,
    /// The rows that were on the screen, which may be fewer than the frame
    /// holds: only those have been seen.
    pub first_row: i32,
    pub rows: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    /// The frame is not among the retained confirmed frames.
    UnknownFrame,
    /// The screen, layout or history generation changed, or the row left history.
    Gone,
    /// The row no longer shows what the frame showed.
    Changed,
    /// A newer gesture, or a different selection identity, came first.
    Superseded,
    /// The cell lies outside the rows drawn, or those outside the frame.
    Bounds,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<T> {
    Done(T),
    Rejected(Reject),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Range,
    Entity,
    Tap,
}

/// The coordinate basis of one sampling of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Basis {
    pub alternate: bool,
    pub screen_epoch: i64,
    pub history_generation: i64,
    pub shift: i64,
}

/// Some text on the primary screen or in its history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub history_generation: i64,
    /// A row plus the shift it is counted with. Output that moves the rows
    /// leaves this as it is.
    pub position: i64,
}

/// Where the host reads the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// As the host named it.
    pub place: Place,
    /// The row where that text is now.
    pub row: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridAnchor {
    pub row: i32,
    pub basis: Basis,
}

/// The first half of a two-step press, carried across classification.
pub struct Probe {
    /// The touched cell in current grid coordinates.
    pub point: Point,
    /// Sampled together with the window.
    pub basis: Basis,
    /// Only contiguous proven rows around the touch.
    pub window: RecognitionWindow,
    pub cut_above: bool,
    pub cut_below: bool,
    session: String,
    binding: i64,
    version: i64,
    layout_epoch: i64,
    serial: u64,
    digests: Vec<u64>,
    pointer: Option<(FrameCell, Pointer)>,
    grid: (u16, u16),
}
impl Probe {
    pub fn pointer_word(&self) -> bool {
        self.pointer.is_some()
    }

    /// Columns and rows of the sampled grid.
    pub fn grid(&self) -> (u16, u16) {
        self.grid
    }
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn binding(&self) -> i64 {
        self.binding
    }
    pub fn version(&self) -> i64 {
        self.version
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    pub id: i64,
    pub revision: i64,
    pub kind: Kind,
    /// The last frame issued before this state. Later frames carry it.
    pub after_frame: i64,
}

/// Where the original hit of a selection lies now, with a fresh neighborhood.
pub struct Origin {
    pub pointer_word: bool,
    pub point: Point,
    pub basis: Basis,
    pub mark: u64,
    /// Bounded where the press found unproven rows, at the same rows.
    pub window: RecognitionWindow,
    pub cut_above: bool,
    pub cut_below: bool,
    session: String,
    version: i64,
    grid: (u16, u16),
}
impl Origin {
    /// Columns and rows of the sampled grid.
    pub fn grid(&self) -> (u16, u16) {
        self.grid
    }
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn version(&self) -> i64 {
        self.version
    }
}

/// Content of one row as drawn: clusters, columns, widths, wrap and link
/// targets. Paint, cursor and overlays are excluded.
#[derive(Default)]
pub(super) struct Digest {
    bytes: Vec<u8>,
    links: Vec<usize>,
}
impl Digest {
    pub(super) fn reset(&mut self) {
        self.bytes.clear();
        self.links.clear();
    }
    pub(super) fn cell(
        &mut self,
        x: u16,
        width: Width,
        link: Option<usize>,
        scalars: impl Iterator<Item = u32>,
    ) {
        let ordinal = link.map_or(0, |index| {
            let found = self.links.iter().position(|&l| l == index);
            1 + found.unwrap_or_else(|| {
                self.links.push(index);
                self.links.len() - 1
            }) as u32
        });
        self.bytes.extend_from_slice(&x.to_le_bytes());
        self.bytes.push(width_code(width));
        self.bytes.extend_from_slice(&ordinal.to_le_bytes());
        for scalar in scalars {
            self.bytes.extend_from_slice(&scalar.to_le_bytes());
        }
        self.bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    }
    pub(super) fn finish(&mut self, wrapped: bool, targets: &[Vec<u8>]) -> u64 {
        let mut h = hasher();
        h.write(&self.bytes);
        h.write_u8(wrapped as u8);
        for &index in &self.links {
            let target = targets.get(index).map_or(&[][..], Vec::as_slice);
            h.write_usize(target.len());
            h.write(target);
        }
        self.bytes.clear();
        self.links.clear();
        h.finish()
    }
}
fn width_code(width: Width) -> u8 {
    match width {
        Width::Single => 0,
        Width::Double => 1,
        Width::Tail => 2,
        Width::Padding => 3,
    }
}
fn row_digest(row: &Row, targets: &[Vec<u8>]) -> u64 {
    let mut d = Digest::default();
    for c in &row.cells {
        d.cell(c.col, c.width, c.link_index, c.text.chars().map(u32::from));
    }
    d.finish(row.wrapped, targets)
}
/// Everything copying a span depends on: its cells, the row's wrap flag
/// and whether the last column is a wrap pad.
fn span_digest(row: &Row, span: Span) -> u64 {
    let mut h = hasher();
    for c in &row.cells[span.start as usize..span.end as usize] {
        h.write_u16(c.col);
        h.write_u8(width_code(c.width));
        h.write_usize(c.text.len());
        h.write(c.text.as_bytes());
    }
    h.write_u8(row.wrapped as u8);
    h.write_u8(row.cells.last().is_some_and(|c| c.width == Width::Padding) as u8);
    h.finish()
}

/// The identity of a confirmed frame, without its row data.
pub(super) struct Shown {
    stamp: VtFrameStamp,
    history: i32,
    digests: Box<[u64]>,
}
impl Shown {
    fn digest(&self, y: i32) -> Option<u64> {
        let index = usize::try_from(i64::from(y) - i64::from(self.stamp.first_row)).ok()?;
        self.digests.get(index).copied()
    }
}

/// The selection record of one frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Record {
    pub id: i64,
    pub revision: i64,
    pub kind: Kind,
    pub start: Point,
    pub end: Point,
}
impl Record {
    pub(super) fn kind_code(kind: Kind) -> u8 {
        match kind {
            Kind::Range => 1,
            Kind::Entity => 2,
            Kind::Tap => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Anchor {
    pub id: i64,
    pub revision: i64,
    pub kind: Kind,
    /// The touched cell of a hit, or the first cell of a range.
    pub touch: Point,
    pub fixed: Option<pointer::Fixed>,
    pub mark: u64,
    /// Rows the press window kept above and below the touch where it was cut
    /// at an unproven row. Recognizing the hit again stays within them.
    pub above: Option<u32>,
    pub below: Option<u32>,
}

/// Selection state owned by the engine, beside the overlay coordinates.
#[derive(Default)]
pub(super) struct Selections {
    shown: VecDeque<Shown>,
    serial: u64,
    resampled: Option<u64>,
    next_id: i64,
    checked: i64,
}

impl Frames {
    /// Register a frozen snapshot once it becomes the base frame.
    pub(super) fn remember(&mut self, snapshot: &Snapshot) {
        if snapshot.rows.len() > SHOWN_ROWS {
            return;
        }
        let s = &mut self.selections;
        if s.shown.len() == SHOWN {
            s.shown.pop_front();
        }
        s.shown.push_back(Shown {
            stamp: snapshot.stamp.clone(),
            history: snapshot.history,
            digests: snapshot.rows.iter().map(|r| r.digest).collect(),
        });
    }
    /// A new binding starts with no frames and no gestures.
    pub(super) fn rebind(&mut self) {
        let s = &mut self.selections;
        s.shown.clear();
        s.serial = 0;
        s.resampled = None;
    }
    /// The binding is current and has a confirmed base frame.
    pub(super) fn bound(&self, binding: i64) -> bool {
        binding > 0 && self.binding == binding && self.published.is_some()
    }
    fn admit(&mut self, serial: u64) -> bool {
        if serial <= self.selections.serial {
            return false;
        }
        self.selections.serial = serial;
        self.selections.resampled = None;
        true
    }
    fn drop_selection(&mut self) {
        if !self.overlays.selected.is_empty() || self.overlays.anchor.is_some() {
            self.overlays.drop_selection();
            self.redraw();
        }
    }
    /// The held selection a frame carries, with inclusive endpoints.
    pub(super) fn record(&self) -> Option<Record> {
        let anchor = self.overlays.anchor?;
        let (start, end) = self.overlays.ends()?;
        Some(Record {
            id: anchor.id,
            revision: anchor.revision,
            kind: anchor.kind,
            start,
            end,
        })
    }
}

/// One drawn frame related to the current grid.
struct Relation<'a> {
    shown: &'a Shown,
    /// The rows of the frame that were on the screen.
    seen: std::ops::Range<i64>,
    /// Current shift minus the frame's shift.
    delta: i32,
}

// Window links, interned by target across rows.
#[derive(Default)]
struct Table {
    targets: Vec<Vec<u8>>,
    index: HashMap<Vec<u8>, usize>,
}
impl Table {
    fn intern(&mut self, target: Vec<u8>) -> usize {
        if let Some(&i) = self.index.get(&target) {
            return i;
        }
        let i = self.targets.len();
        self.index.insert(target.clone(), i);
        self.targets.push(target);
        i
    }
}

impl Terminal {
    pub(super) fn basis(&self) -> Basis {
        let alternate = self.screen.1;
        Basis {
            alternate,
            screen_epoch: self.life.screen_epoch,
            history_generation: self.life.generation[alternate as usize],
            shift: self.shift as i64,
        }
    }

    /// The cursor row and its basis, sampled together without events.
    pub fn cursor_anchor(&mut self) -> Result<GridAnchor> {
        let view = self.native.as_mut().ok_or(Error::Closed)?.view()?;
        Ok(GridAnchor {
            row: i32::from(view.y),
            basis: self.basis(),
        })
    }

    /// Read a row with its own links, interning targets into `table`.
    fn read_row(&self, y: i32, budget: &mut usize, table: &mut Table) -> Result<(Row, u64)> {
        let mut links = crate::native::Links::default();
        let mut row = self.engine()?.row(
            (self.screen.0 as i64 + i64::from(y)) as u32,
            self.size.cols,
            budget,
            Some(&mut links),
        )?;
        let targets = links.finish();
        let digest = row_digest(&row, &targets);
        for cell in &mut row.cells {
            if let Some(i) = cell.link_index {
                cell.link_index = Some(table.intern(targets[i].clone()));
            }
        }
        Ok((row, digest))
    }
    pub(super) fn current_digest(&self, y: i32) -> Result<u64> {
        self.read_row(y, &mut (8 << 20), &mut Table::default())
            .map(|(_, d)| d)
    }

    /// Relate a drawn frame to the grid and resolve one of its cells.
    /// The touched row must be visible in the frame and unchanged.
    fn resolve(&self, at: FrameCell) -> Result<Outcome<(Relation<'_>, Point)>> {
        use Outcome::Rejected;
        let f = &self.frames;
        let Some(shown) = f
            .selections
            .shown
            .iter()
            .find(|s| s.stamp.frame_id == at.frame_id)
        else {
            return Ok(Rejected(Reject::UnknownFrame));
        };
        let s = &shown.stamp;
        let held = i64::from(s.first_row)..i64::from(s.first_row) + i64::from(s.row_count);
        let seen = i64::from(at.first_row)..i64::from(at.first_row) + i64::from(at.rows);
        if seen.start < held.start
            || seen.end > held.end
            || !seen.contains(&at.row.into())
            || i32::from(at.col) >= s.columns
        {
            return Ok(Rejected(Reject::Bounds));
        }
        let basis = self.basis();
        if s.alternate != basis.alternate
            || s.screen_epoch != basis.screen_epoch
            || s.layout_epoch != f.layout_epoch
            || s.history_generation != basis.history_generation
        {
            return Ok(Rejected(Reject::Gone));
        }
        let Ok(delta) = i32::try_from(basis.shift - s.shift) else {
            return Ok(Rejected(Reject::Gone));
        };
        let y = i64::from(at.row) - i64::from(delta);
        if delta < 0 || y < -(self.history()? as i64) {
            return Ok(Rejected(Reject::Gone));
        }
        let y = y as i32;
        if Some(self.current_digest(y)?) != shown.digest(at.row) {
            return Ok(Rejected(Reject::Changed));
        }
        Ok(Outcome::Done((
            Relation { shown, seen, delta },
            Point {
                row: y,
                col: at.col,
            },
        )))
    }

    /// P: seen in the frame and unchanged, or already in history then.
    fn proven(&self, relation: &Relation<'_>, y: i32, digest: Option<u64>) -> Result<bool> {
        if y < -(self.history()? as i32) || y >= i32::from(self.size.rows) {
            return Ok(false);
        }
        let then = i64::from(y) + i64::from(relation.delta);
        if relation.seen.contains(&then)
            && let Some(expected) = relation.shown.digest(then as i32)
        {
            let digest = match digest {
                Some(d) => d,
                None => self.current_digest(y)?,
            };
            return Ok(digest == expected);
        }
        Ok(then < 0 && then >= -i64::from(relation.shown.history))
    }

    fn bounds(&self, p: Point) -> Result<(i32, i32)> {
        let history = self.history()? as i32;
        let rows = i32::from(self.size.rows);
        let count = (65536 / i32::from(self.size.cols)).min(255);
        let end = (p.row + 1 + count / 2).min(rows);
        let first = (end - count).max(-history).max(p.row - 127);
        let end = (first + count).min(rows).min(p.row + 128);
        Ok((first, end))
    }

    /// The contiguous proven rows around the touch, cut at the first
    /// unproven row on each side.
    fn proven_window(
        &self,
        relation: &Relation<'_>,
        p: Point,
    ) -> Result<(RecognitionWindow, Vec<u64>, bool, bool)> {
        let (first, end) = self.bounds(p)?;
        let mut budget = 8 << 20;
        let mut table = Table::default();
        let mut above = Vec::new();
        let mut cut_above = false;
        for y in (first..p.row).rev() {
            let (row, digest) = self.read_row(y, &mut budget, &mut table)?;
            if !self.proven(relation, y, Some(digest))? {
                cut_above = true;
                break;
            }
            above.push((row, digest));
        }
        let top = p.row - above.len() as i32;
        let (row, digest) = self.read_row(p.row, &mut budget, &mut table)?;
        let mut rows: Vec<_> = above.into_iter().rev().collect();
        rows.push((row, digest));
        let mut cut_below = false;
        for y in p.row + 1..end {
            let (row, digest) = self.read_row(y, &mut budget, &mut table)?;
            if !self.proven(relation, y, Some(digest))? {
                cut_below = true;
                break;
            }
            rows.push((row, digest));
        }
        let (rows, digests) = rows.into_iter().unzip();
        Ok((
            RecognitionWindow {
                first: top,
                history: self.history()? as i32,
                rows,
                links: table.targets,
            },
            digests,
            cut_above,
            cut_below,
        ))
    }

    fn sample(&self, binding: i64, serial: u64, at: FrameCell) -> Result<Outcome<Probe>> {
        let (relation, point) = match self.resolve(at)? {
            Outcome::Done(v) => v,
            Outcome::Rejected(r) => return Ok(Outcome::Rejected(r)),
        };
        let (window, digests, cut_above, cut_below) = self.proven_window(&relation, point)?;
        let f = &self.frames;
        Ok(Outcome::Done(Probe {
            point,
            basis: self.basis(),
            window,
            cut_above,
            cut_below,
            session: f.session.clone().unwrap_or_default(),
            binding,
            version: f.text_version,
            layout_epoch: f.layout_epoch,
            serial,
            digests,
            pointer: None,
            grid: (self.size.cols, self.size.rows),
        }))
    }

    /// Sample a displayed cell without admitting a gesture or changing selection.
    /// Zero is never admitted as a gesture serial.
    pub fn inspect_cell(&self, binding: i64, at: FrameCell) -> Result<Outcome<Probe>> {
        self.engine()?;
        if !self.frames.bound(binding) {
            return Ok(Outcome::Rejected(Reject::Gone));
        }
        self.sample(binding, 0, at)
    }

    /// A read-only hit may be used only on the same grid, after classification.
    pub fn inspection_current(&self, probe: &Probe) -> bool {
        let f = &self.frames;
        probe.serial == 0
            && f.bound(probe.binding)
            && f.session.as_deref() == Some(&probe.session)
            && self.basis() == probe.basis
            && f.layout_epoch == probe.layout_epoch
            && f.text_version == probe.version
    }

    /// Accept a press, revoke any earlier selection and sample the touch.
    pub fn probe_cell(
        &mut self,
        binding: i64,
        serial: u64,
        at: FrameCell,
    ) -> Result<Outcome<Probe>> {
        self.engine()?;
        let f = &mut self.frames;
        if !f.bound(binding) {
            return Ok(Outcome::Rejected(Reject::Gone));
        }
        if !f.admit(serial) {
            return Ok(Outcome::Rejected(Reject::Superseded));
        }
        // An accepted press replaces whatever came before, hit or not.
        f.drop_selection();
        self.sample(binding, serial, at)
    }

    /// One internal resample after a commit found changed content.
    pub fn probe_again(&mut self, probe: &Probe, at: FrameCell) -> Result<Outcome<Probe>> {
        self.engine()?;
        let s = &self.frames.selections;
        if !self.frames.bound(probe.binding) {
            return Ok(Outcome::Rejected(Reject::Gone));
        }
        if probe.serial == 0 || s.serial != probe.serial || s.resampled == Some(probe.serial) {
            return Ok(Outcome::Rejected(Reject::Superseded));
        }
        self.frames.selections.resampled = Some(probe.serial);
        let mut result = self.sample(probe.binding, probe.serial, at)?;
        if let Outcome::Done(next) = &mut result {
            next.pointer = probe.pointer;
        }
        Ok(result)
    }

    fn place(&self, probe: &Probe, spans: Vec<Span>) -> Result<Outcome<(Vec<Span>, i32)>> {
        use Outcome::Rejected;
        self.engine()?;
        let f = &self.frames;
        if !f.bound(probe.binding) {
            return Ok(Rejected(Reject::Gone));
        }
        if probe.serial == 0 || f.selections.serial != probe.serial {
            return Ok(Rejected(Reject::Superseded));
        }
        let basis = self.basis();
        if basis.alternate != probe.basis.alternate
            || basis.screen_epoch != probe.basis.screen_epoch
            || f.layout_epoch != probe.layout_epoch
            || basis.history_generation != probe.basis.history_generation
        {
            return Ok(Rejected(Reject::Gone));
        }
        let history = self.history()? as i64;
        let delta = basis.shift - probe.basis.shift;
        let top = i64::from(probe.window.first) - delta;
        if delta < 0 || top < -history {
            return Ok(Rejected(Reject::Gone));
        }
        let delta = delta as i32;
        let top = top as i32;
        for (i, &digest) in probe.digests.iter().enumerate() {
            if self.current_digest(top + i as i32)? != digest {
                return Ok(Rejected(Reject::Changed));
            }
        }
        if spans.is_empty() {
            return Err(Error::Bounds);
        }
        if spans.len() > 65536 {
            return Err(Error::Limit);
        }
        let rows = probe.window.first..probe.window.first + probe.digests.len() as i32;
        let mut placed = Vec::with_capacity(spans.len());
        let mut last = None;
        for span in spans {
            if !rows.contains(&span.row) || span.start >= span.end || span.end > self.size.cols {
                return Err(Error::Bounds);
            }
            let row = span.row - delta;
            let start = self
                .adjust(
                    Point {
                        row,
                        col: span.start,
                    },
                    true,
                    false,
                )?
                .col;
            let end =
                self.adjust(
                    Point {
                        row,
                        col: span.end - 1,
                    },
                    false,
                    false,
                )?
                .col + 1;
            if last.is_some_and(|p| p > (row, start)) {
                return Err(Error::Bounds);
            }
            last = Some((row, end));
            placed.push(Span { row, start, end });
        }
        Ok(Outcome::Done((placed, delta)))
    }

    /// Install the classified spans of a probe if nothing intervened.
    pub fn commit_selection(
        &mut self,
        probe: &Probe,
        spans: Vec<Span>,
        kind: Kind,
        mark: u64,
    ) -> Result<Outcome<Held>> {
        let (placed, delta) = match self.place(probe, spans)? {
            Outcome::Done(v) => v,
            Outcome::Rejected(r) => return Ok(Outcome::Rejected(r)),
        };
        let fixed = if let Some((at, action)) = probe.pointer {
            let first = placed[0];
            let last = placed[placed.len() - 1];
            let start = Point {
                row: first.row,
                col: first.start,
            };
            let end = Point {
                row: last.row,
                col: last.end - 1,
            };
            if kind == Kind::Range {
                return self.apply_word(action, at, start, end);
            }
            if !matches!(action, Pointer::Start(_)) {
                return self.apply_unit(action, at, start, end);
            }
            Some(pointer::Fixed {
                anchor: (start, end),
                unit: Granularity::Word,
            })
        } else {
            None
        };
        let proofs = self.prove_spans(&placed)?;
        let hit = kind != Kind::Range;
        let last = probe.window.first + probe.digests.len() as i32 - 1;
        let above = (hit && probe.cut_above).then(|| (probe.point.row - probe.window.first) as u32);
        let below = (hit && probe.cut_below).then(|| (last - probe.point.row) as u32);
        let touch = if hit {
            Point {
                row: probe.point.row - delta,
                col: probe.point.col,
            }
        } else {
            Point {
                row: placed[0].row,
                col: placed[0].start,
            }
        };
        let f = &mut self.frames;
        f.selections.next_id += 1;
        let anchor = Anchor {
            id: f.selections.next_id,
            revision: 1,
            kind,
            touch,
            fixed,
            mark: if hit { mark } else { 0 },
            above,
            below,
        };
        f.overlays.install(placed, proofs, anchor);
        f.selections.checked = f.text_version;
        f.redraw();
        Ok(Outcome::Done(self.held()))
    }

    fn held(&self) -> Held {
        let f = &self.frames;
        let anchor = f.overlays.anchor.expect("selection installed");
        Held {
            id: anchor.id,
            revision: anchor.revision,
            kind: anchor.kind,
            after_frame: f.next_id,
        }
    }

    /// Within a history generation, rows already in history are
    /// immutable. Only the active suffix needs content digests.
    fn prove_spans(&self, spans: &[Span]) -> Result<Vec<u64>> {
        let live = &spans[spans.partition_point(|s| s.row < 0)..];
        let old = &self.frames.overlays;
        let mut checked = old.pending_spans().iter().zip(&old.proofs).peekable();
        let mut cached: Option<(i32, Row)> = None;
        let mut proofs = Vec::with_capacity(live.len());
        for &span in live {
            // Extensions recheck the previous selection before getting
            // here, so identical spans can keep their current proofs.
            while checked
                .peek()
                .is_some_and(|(s, _)| (s.row, s.start) < (span.row, span.start))
            {
                checked.next();
            }
            if let Some((_, &digest)) = checked.next_if(|(s, _)| **s == span) {
                proofs.push(digest);
                continue;
            }
            if cached.as_ref().is_none_or(|(y, _)| *y != span.row) {
                cached = Some((span.row, self.text_row(self.screen.0, span.row)?));
            }
            proofs.push(span_digest(&cached.as_ref().expect("cached row").1, span));
        }
        Ok(proofs)
    }

    /// Verify unsettled spans once the text changed. A failure
    /// only clears the selection.
    pub(super) fn recheck_selection(&mut self) -> bool {
        let f = &self.frames;
        if f.overlays.anchor.is_none() || f.selections.checked == f.text_version {
            return true;
        }
        let verified = (|| -> Result<bool> {
            let history = self.history()? as i32;
            let mut cached: Option<(i32, Row)> = None;
            let o = &f.overlays;
            for (span, &digest) in o.pending_spans().iter().zip(&o.proofs) {
                if span.row < -history {
                    return Ok(false);
                }
                if cached.as_ref().is_none_or(|(y, _)| *y != span.row) {
                    cached = Some((span.row, self.text_row(self.screen.0, span.row)?));
                }
                if span_digest(&cached.as_ref().expect("cached row").1, *span) != digest {
                    return Ok(false);
                }
            }
            Ok(true)
        })()
        .unwrap_or(false);
        let f = &mut self.frames;
        if verified {
            let o = &mut f.overlays;
            let settled = o.pending_spans().partition_point(|s| s.row < 0);
            o.proofs.drain(..settled);
            f.selections.checked = f.text_version;
        } else {
            f.drop_selection();
        }
        verified
    }

    /// Move one handle. Every row gaining a cell must be proven in the
    /// drawn frame. Any failure leaves the selection untouched.
    pub fn drag_selection(
        &mut self,
        binding: i64,
        serial: u64,
        id: i64,
        start_handle: bool,
        at: FrameCell,
    ) -> Result<Outcome<Held>> {
        use Outcome::Rejected;
        self.engine()?;
        let f = &mut self.frames;
        if !f.bound(binding) {
            return Ok(Rejected(Reject::Gone));
        }
        if !f.admit(serial) {
            return Ok(Rejected(Reject::Superseded));
        }
        if !self.recheck_selection() {
            return Ok(Rejected(Reject::Changed));
        }
        let f = &self.frames;
        if f.overlays.anchor.is_none_or(|a| a.id != id) {
            return Ok(Rejected(Reject::Superseded));
        }
        let (relation, p) = match self.resolve(at)? {
            Outcome::Done(v) => v,
            Outcome::Rejected(r) => return Ok(Rejected(r)),
        };
        let (mut a, mut b) = f.overlays.ends().ok_or(Error::Stale)?;
        if start_handle {
            a = self.adjust(p, true, true)?;
            // At the opposite handle, keep the whole wide cell instead of crossing it.
            if p == b && a.col > b.col {
                a = self.adjust(p, true, false)?;
            }
        } else {
            b = self.adjust(p, false, true)?;
        }
        if (a.row, a.col) > (b.row, b.col) {
            return Ok(Rejected(Reject::Bounds));
        }
        let spans = self.range(a, b)?;
        if !self.proven_gains(&relation, &spans)? {
            return Ok(Rejected(Reject::Changed));
        }
        self.update_range(spans, None)
    }

    fn proven_gains(&self, relation: &Relation<'_>, spans: &[Span]) -> Result<bool> {
        let old = &self.frames.overlays.selected;
        // Both lists are ordered by row: walk the old spans once.
        let mut next = 0;
        for span in spans {
            while old.get(next).is_some_and(|o| o.row < span.row) {
                next += 1;
            }
            if old.get(next) == Some(span) {
                continue;
            }
            let same = old[next..].iter().take_while(|o| o.row == span.row);
            if gains(same.map(|o| (o.start, o.end)), span.start, span.end)
                && !self.proven(relation, span.row, None)?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn update_range(
        &mut self,
        spans: Vec<Span>,
        fixed: Option<pointer::Fixed>,
    ) -> Result<Outcome<Held>> {
        let f = &self.frames;
        let old = &f.overlays.selected;
        let anchor = f.overlays.anchor.expect("checked above");
        if spans == *old && anchor.kind == Kind::Range {
            return Ok(Outcome::Done(self.held()));
        }
        let proofs = self.prove_spans(&spans)?;
        let f = &mut self.frames;
        // A range no longer depends on the original hit; it follows its first cell.
        let anchor = Anchor {
            revision: anchor.revision + 1,
            kind: Kind::Range,
            touch: Point {
                row: spans[0].row,
                col: spans[0].start,
            },
            fixed,
            mark: 0,
            above: None,
            below: None,
            ..anchor
        };
        f.overlays.install(spans, proofs, anchor);
        f.selections.checked = f.text_version;
        f.redraw();
        Ok(Outcome::Done(self.held()))
    }

    pub fn clear_selection(&mut self, binding: i64, serial: u64) -> Result<Outcome<()>> {
        self.engine()?;
        let f = &mut self.frames;
        if !f.bound(binding) {
            return Ok(Outcome::Rejected(Reject::Gone));
        }
        if !f.admit(serial) {
            return Ok(Outcome::Rejected(Reject::Superseded));
        }
        f.drop_selection();
        Ok(Outcome::Done(()))
    }

    /// The selection must be the one named and still intact.
    fn identified(&mut self, binding: i64, id: i64, revision: i64) -> Result<Option<Reject>> {
        self.engine()?;
        let f = &self.frames;
        if !f.bound(binding) {
            return Ok(Some(Reject::Gone));
        }
        if f.overlays
            .anchor
            .is_none_or(|a| (a.id, a.revision) != (id, revision))
        {
            return Ok(Some(Reject::Superseded));
        }
        Ok((!self.recheck_selection()).then_some(Reject::Changed))
    }

    /// Validate the held selection before borrowing its current half-open
    /// cell intervals. Rows and shift are sampled together. This does not
    /// change the gesture, allocate a frame, or copy selected text.
    pub fn selection_spans(
        &mut self,
        binding: i64,
        id: i64,
        revision: i64,
    ) -> Result<Outcome<(Basis, &[Span])>> {
        if let Some(reason) = self.identified(binding, id, revision)? {
            return Ok(Outcome::Rejected(reason));
        }
        Ok(Outcome::Done((
            self.basis(),
            &self.frames.overlays.selected,
        )))
    }

    pub fn selection_text(
        &mut self,
        binding: i64,
        id: i64,
        revision: i64,
    ) -> Result<Outcome<String>> {
        if let Some(r) = self.identified(binding, id, revision)? {
            return Ok(Outcome::Rejected(r));
        }
        self.selected_text().map(Outcome::Done)
    }

    pub fn selection_origin(
        &mut self,
        binding: i64,
        id: i64,
        revision: i64,
    ) -> Result<Outcome<Origin>> {
        if let Some(r) = self.identified(binding, id, revision)? {
            return Ok(Outcome::Rejected(r));
        }
        let anchor = self.frames.overlays.anchor.expect("identified");
        let (mut first, mut end) = self.bounds(anchor.touch)?;
        let touch = anchor.touch.row;
        if let Some(n) = anchor.above {
            first = first.max(touch.saturating_sub_unsigned(n));
        }
        if let Some(n) = anchor.below {
            end = end.min(touch.saturating_add_unsigned(n).saturating_add(1));
        }
        let mut budget = 8 << 20;
        let mut table = Table::default();
        let rows = (first..end)
            .map(|y| {
                self.read_row(y, &mut budget, &mut table)
                    .map(|(row, _)| row)
            })
            .collect::<Result<_>>()?;
        Ok(Outcome::Done(Origin {
            pointer_word: anchor.fixed.is_some_and(|f| f.unit == Granularity::Word),
            point: anchor.touch,
            basis: self.basis(),
            mark: anchor.mark,
            window: RecognitionWindow {
                first,
                history: self.history()? as i32,
                rows,
                links: table.targets,
            },
            cut_above: anchor.above.is_some(),
            cut_below: anchor.below.is_some(),
            session: self.frames.session.clone().unwrap_or_default(),
            version: self.frames.text_version,
            grid: (self.size.cols, self.size.rows),
        }))
    }
}

/// Whether `start..end` has a cell outside the union of `covered`.
fn gains(covered: impl Iterator<Item = (u16, u16)>, start: u16, end: u16) -> bool {
    let mut parts: Vec<_> = covered.collect();
    parts.sort_unstable();
    let mut next = start;
    for (a, b) in parts {
        if a > next {
            break;
        }
        next = next.max(b);
        if next >= end {
            return false;
        }
    }
    next < end
}

#[cfg(test)]
impl Terminal {
    pub(super) fn selection_state(&self) -> Option<(Anchor, Vec<Span>)> {
        let o = &self.frames.overlays;
        o.anchor.map(|a| (a, o.selected.clone()))
    }
    pub(super) fn frame_digests(frame: &FrozenFrame) -> Vec<u64> {
        frame.snapshot.rows.iter().map(|r| r.digest).collect()
    }
}

#[cfg(test)]
#[path = "anchor_tests.rs"]
mod tests;

#[test]
fn selection_spans_follow_only_the_held_revision() {
    let mut t = super::tests::terminal(10, 3);
    t.feed(b"abc").unwrap();
    let frame = t
        .freeze_frame(super::reference::request(0), 1 << 20)
        .unwrap();
    t.confirm_frame(frame.stamp()).unwrap();
    let Outcome::Done(held) = t.select_all(1, 1).unwrap() else {
        panic!()
    };
    let Outcome::Done((basis, spans)) = t.selection_spans(1, held.id, held.revision).unwrap()
    else {
        panic!()
    };
    assert_eq!(basis.shift, 0);
    assert_eq!(
        spans[0],
        Span {
            row: 0,
            start: 0,
            end: 10
        }
    );
    assert_eq!(spans.len(), 3);
    for (binding, id, rev) in [
        (2, held.id, held.revision),
        (1, held.id + 1, held.revision),
        (1, held.id, held.revision + 1),
    ] {
        assert!(matches!(
            t.selection_spans(binding, id, rev).unwrap(),
            Outcome::Rejected(_)
        ));
    }
    assert!(matches!(
        t.selection_spans(1, held.id, held.revision).unwrap(),
        Outcome::Done(_)
    ));
    t.feed(b"\rX").unwrap();
    assert!(matches!(
        t.selection_spans(1, held.id, held.revision).unwrap(),
        Outcome::Rejected(_)
    ));
}
