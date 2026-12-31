// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A bound search refreshed before drawing. Reuse complete logical lines in
//! immutable history, including when a wrapped line straddles row zero.
use super::*;

pub(super) struct Coverage {
    window: Option<i32>,
    restart: i32,
}

impl Coverage {
    pub(super) fn shift(&mut self, delta: u64, depth: usize) {
        self.restart = (self.restart - delta.min(depth as u64) as i32).max(-(depth as i32));
    }
}

impl Overlays {
    pub(super) fn merge_live(&mut self, scan: Scan) -> Result<()> {
        let live = self.live.as_mut().unwrap();
        let keep = if live.window.is_some() {
            0
        } else {
            self.hits
                .partition_point(|hit| hit.last().unwrap().row < live.restart)
        };
        if keep + scan.matches.len() > 1_048_576 {
            return Err(Error::Limit);
        }
        // Follow the span, not its ordinal. If it disappeared, choose the
        // newest surviving match, never an obsolete grid position.
        let old = self.focused.and_then(|i| self.hits.get(i));
        let focus = if self.focused.is_some_and(|i| i < keep) {
            self.focused
        } else {
            old.and_then(|span| scan.matches.iter().position(|hit| hit == span))
                .map(|i| i + keep)
        };
        self.hits.truncate(keep);
        self.hits.extend(scan.matches);
        self.focused = focus.or_else(|| self.hits.len().checked_sub(1));
        live.restart = scan.stable_until;
        self.refresh_needed = false;
        Ok(())
    }
}

impl Terminal {
    /// Process at most one page, applying accumulated steps only on completion.
    /// The caller supplies the same id until the user edits or closes the query.
    /// A window-only search reads exactly one viewport, even on the primary grid.
    pub fn find_live(
        &mut self,
        binding: i64,
        id: i64,
        query: &str,
        window_only: bool,
        steps: i64,
    ) -> Result<FindResult> {
        self.engine()?;
        if !self.frames.bound(binding) || id <= 0 || id < self.frames.overlays.query_id {
            return Err(Error::Stale);
        }
        let window =
            (window_only || self.screen.1).then(|| self.reading().map_or(0, |r| r.row.min(0)));
        let o = &self.frames.overlays;
        let reset = id != o.query_id
            || query != o.query
            || o.live.as_ref().is_none_or(|c| c.window != window);
        if reset {
            self.find_bound(binding, id, Find::Clear)?;
            if query.len() > 32768 {
                return Err(Error::Limit);
            }
            let restart = window.unwrap_or(-(self.history()? as i32));
            let o = &mut self.frames.overlays;
            o.live = Some(Coverage { window, restart });
            o.query.push_str(query);
            o.refresh_needed = !query.is_empty();
        }
        let o = &mut self.frames.overlays;
        if o.pending.is_none() && o.refresh_needed {
            let first = window.unwrap_or(o.live.as_ref().unwrap().restart);
            o.pending = Some(Scan::from_row(first, query, window.is_some()));
        }
        let scanning = o.pending.is_some();
        self.advance_find()?;
        let o = &mut self.frames.overlays;
        if o.pending.is_none() && (scanning || steps != 0) {
            if let Some(i) = o.focused {
                let n = o.hits.len() as i64;
                o.focused = Some(((i as i64 + steps % n).rem_euclid(n)) as usize);
            }
            self.frames.redraw();
        }
        Ok(self.find_result())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Highlight {
    Match,
    Focus,
}

impl FrozenFrame {
    /// Cell backgrounds for renderers consuming the confirmed grid directly.
    /// Empty rows use no cell storage. Selection and cursor take precedence.
    pub fn find_highlights(&self) -> Vec<Vec<Option<Highlight>>> {
        let mut result = Vec::new();
        for (index, row) in self.snapshot.rows.iter().enumerate() {
            for mark in &row.marks {
                let value = match mark.kind {
                    1 => Highlight::Match,
                    2 => Highlight::Focus,
                    _ => continue,
                };
                result.resize_with(index + 1, Vec::new);
                let cells = &mut result[index];
                cells.resize(self.stamp().columns as usize, None);
                for cell in &mut cells[mark.start as usize..mark.end as usize] {
                    if *cell != Some(Highlight::Focus) {
                        *cell = Some(value);
                    }
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests;
