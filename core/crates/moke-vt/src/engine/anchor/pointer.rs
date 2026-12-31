// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pointer selection keeps both edges of the initial unit, so a drag
//! can reverse direction without dropping any part of that unit.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granularity {
    Character,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Start(Granularity),
    Drag { id: i64 },
    Shift { id: i64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::engine) struct Fixed {
    pub anchor: (Point, Point),
    pub(super) unit: Granularity,
}

pub enum PointerStep {
    Held(Held),
    Classify(Box<Probe>),
}

fn key(p: Point) -> (i32, u16) {
    (p.row, p.col)
}

impl Terminal {
    /// A command on the whole active buffer, independent of the viewport.
    /// Copying the result with `selection_text` can still return
    /// `Error::Limit` above 8 MiB. The caller should report this to the user.
    pub fn select_all(&mut self, binding: i64, serial: u64) -> Result<Outcome<Held>> {
        self.engine()?;
        if !self.frames.bound(binding) {
            return Ok(Outcome::Rejected(Reject::Gone));
        }
        if !self.frames.admit(serial) {
            return Ok(Outcome::Rejected(Reject::Superseded));
        }
        self.frames.drop_selection();
        let stamp = &self.frames.published.as_ref().ok_or(Error::Stale)?.stamp;
        let basis = self.basis();
        if stamp.alternate != basis.alternate
            || stamp.screen_epoch != basis.screen_epoch
            || stamp.layout_epoch != self.frames.layout_epoch
            || stamp.history_generation != basis.history_generation
        {
            return Ok(Outcome::Rejected(Reject::Gone));
        }
        let start = Point {
            row: -(self.history()? as i32),
            col: 0,
        };
        let end = Point {
            row: i32::from(self.size.rows) - 1,
            col: self.size.cols - 1,
        };
        self.start_range(start, end, Granularity::Character)
    }

    fn start_range(
        &mut self,
        start: Point,
        end: Point,
        unit: Granularity,
    ) -> Result<Outcome<Held>> {
        let spans = self.range(start, end)?;
        let proofs = self.prove_spans(&spans)?;
        let anchor = if unit == Granularity::Character && start.row != end.row {
            // Select-all extends from the first complete cluster.
            (start, self.adjust(start, false, false)?)
        } else {
            (start, end)
        };
        let f = &mut self.frames;
        f.selections.next_id += 1;
        let anchor = Anchor {
            id: f.selections.next_id,
            revision: 1,
            kind: Kind::Range,
            touch: start,
            fixed: Some(Fixed { anchor, unit }),
            mark: 0,
            above: None,
            below: None,
        };
        f.overlays.install(spans, proofs, anchor);
        f.selections.checked = f.text_version;
        f.redraw();
        Ok(Outcome::Done(self.held()))
    }

    fn fixed(&mut self, id: i64) -> std::result::Result<Fixed, Reject> {
        if !self.recheck_selection() {
            return Err(Reject::Changed);
        }
        self.frames
            .overlays
            .anchor
            .filter(|a| a.id == id)
            .and_then(|a| a.fixed)
            .ok_or(Reject::Superseded)
    }

    pub fn pointer(
        &mut self,
        binding: i64,
        serial: u64,
        at: FrameCell,
        action: Pointer,
    ) -> Result<Outcome<PointerStep>> {
        use Outcome::{Done, Rejected};
        self.engine()?;
        if !self.frames.bound(binding) {
            return Ok(Rejected(Reject::Gone));
        }
        if !self.frames.admit(serial) {
            return Ok(Rejected(Reject::Superseded));
        }
        let unit = match action {
            Pointer::Start(unit) => {
                self.frames.drop_selection();
                unit
            }
            Pointer::Drag { id } | Pointer::Shift { id } => match self.fixed(id) {
                Ok(fixed) => fixed.unit,
                Err(r) => return Ok(Rejected(r)),
            },
        };
        if unit == Granularity::Word {
            return Ok(match self.sample(binding, serial, at)? {
                Done(mut probe) => {
                    probe.pointer = Some((at, action));
                    Done(PointerStep::Classify(Box::new(probe)))
                }
                Rejected(r) => Rejected(r),
            });
        }
        let (relation, p) = match self.resolve(at)? {
            Done(v) => v,
            Rejected(r) => return Ok(Rejected(r)),
        };
        let (a, b) = if unit == Granularity::Line {
            let mut top = p.row;
            let mut bottom = p.row;
            // The end of the preceding row also determines the start.
            while top > -(self.history()? as i32) {
                if !self.text_row(self.screen.0, top - 1)?.wrapped {
                    break;
                }
                if !self.proven(&relation, top - 1, None)? {
                    return Ok(Rejected(Reject::Changed));
                }
                top -= 1;
            }
            while bottom + 1 < i32::from(self.size.rows)
                && self.text_row(self.screen.0, bottom)?.wrapped
            {
                if !self.proven(&relation, bottom + 1, None)? {
                    return Ok(Rejected(Reject::Changed));
                }
                bottom += 1;
            }
            (
                Point { row: top, col: 0 },
                Point {
                    row: bottom,
                    col: self.size.cols - 1,
                },
            )
        } else {
            (self.adjust(p, true, false)?, self.adjust(p, false, false)?)
        };
        Ok(match self.apply_unit(action, at, a, b)? {
            Done(h) => Done(PointerStep::Held(h)),
            Rejected(r) => Rejected(r),
        })
    }

    /// Plain words may be longer than the bounded recognition sample.
    /// Walk clusters only while the next row is both wrapped and proven.
    pub(super) fn apply_word(
        &mut self,
        action: Pointer,
        at: FrameCell,
        start: Point,
        end: Point,
    ) -> Result<Outcome<Held>> {
        let relation = match self.resolve(at)? {
            Outcome::Done((r, _)) => r,
            Outcome::Rejected(r) => return Ok(Outcome::Rejected(r)),
        };
        let first = self.word_edge(&relation, start, true)?;
        let last = self.word_edge(&relation, end, false)?;
        self.apply_unit(action, at, first, last)
    }

    fn word_edge(&self, relation: &Relation<'_>, mut edge: Point, left: bool) -> Result<Point> {
        // Shell operators and punctuation separate identifiers. Keep
        // contiguous non-Latin text and combining clusters together.
        const DELIMITERS: &str = r#"/\()"'-:,.;<>~!@#$%^&*|+=[]{}?│"#;
        let part = |row: &Row, col: u16| {
            let mut i = usize::from(col);
            if row.cells[i].width == Width::Tail {
                i = i.saturating_sub(1);
            }
            let cell = &row.cells[i];
            cell.width == Width::Padding
                || cell
                    .text
                    .chars()
                    .next()
                    .is_some_and(|ch| !ch.is_whitespace() && !DELIMITERS.contains(ch))
        };
        let mut row = self.text_row(self.screen.0, edge.row)?;
        if !part(&row, edge.col) {
            return Ok(edge);
        }
        loop {
            let mut next = edge;
            if left && edge.col == 0 || !left && edge.col + 1 == self.size.cols {
                next.row += if left { -1 } else { 1 };
                if !left && !row.wrapped || !self.proven(relation, next.row, None)? {
                    break;
                }
                row = self.text_row(self.screen.0, next.row)?;
                if left && !row.wrapped {
                    break;
                }
                next.col = if left { self.size.cols - 1 } else { 0 };
            } else if left {
                next.col -= 1;
            } else {
                next.col += 1;
            }
            if !part(&row, next.col) {
                break;
            }
            edge = next;
        }
        Ok(edge)
    }

    pub(super) fn apply_unit(
        &mut self,
        action: Pointer,
        at: FrameCell,
        a: Point,
        b: Point,
    ) -> Result<Outcome<Held>> {
        use Outcome::{Done, Rejected};
        let id = match action {
            Pointer::Start(unit) => return self.start_range(a, b, unit),
            Pointer::Drag { id } | Pointer::Shift { id } => id,
        };
        let fixed = match self.fixed(id) {
            Ok(v) => v,
            Err(r) => return Ok(Rejected(r)),
        };
        // A hit can have gaps between its spans. Turning it into a
        // continuous range would copy padding and discard its actions.
        if (a, b) == fixed.anchor
            && self
                .frames
                .overlays
                .anchor
                .is_some_and(|h| h.kind == Kind::Entity)
        {
            return Ok(Done(self.held()));
        }
        let start = std::cmp::min_by_key(a, fixed.anchor.0, |p| key(*p));
        let end = std::cmp::max_by_key(b, fixed.anchor.1, |p| key(*p));
        let spans = self.range(start, end)?;
        let relation = match self.resolve(at)? {
            Done((r, _)) => r,
            Rejected(r) => return Ok(Rejected(r)),
        };
        if !self.proven_gains(&relation, &spans)? {
            return Ok(Rejected(Reject::Changed));
        }
        self.update_range(spans, Some(fixed))
    }
}
