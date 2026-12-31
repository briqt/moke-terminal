// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the peer is expected to show soon. It takes part only in drawing a
//! frame. The terminal never holds it, so nothing that reads the terminal,
//! such as history, search, selection or spoken text, can see it.

use crate::{
    Cell, Error, Frame, Point, Result, Row, Size, Style, Terminal, WINDOW_CELLS, WINDOW_ROWS, Width,
};

/// More than anyone types ahead. What is larger is not shown at all.
const CELLS: usize = 256;

/// One narrow cell shown in place of what the terminal has there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowCell {
    pub row: u16,
    pub col: u16,
    /// Nothing shows a blank.
    pub text: Option<char>,
    pub style: Style,
}

/// Positions are those of the screen. A change of its grid drops the shadow.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shadow {
    pub cursor: Option<Point>,
    /// In any order. A later one for the same place wins.
    pub cells: Vec<ShadowCell>,
}

impl Shadow {
    pub(super) fn bounded(&self) -> bool {
        self.cells.len() <= CELLS
    }

    /// Nothing of it is shown unless all of it can be.
    fn fits(&self, size: Size) -> bool {
        let inside =
            |row: i32, col: u16| (0..i32::from(size.rows)).contains(&row) && col < size.cols;
        let drawable =
            |c: &ShadowCell| inside(c.row.into(), c.col) && !c.text.is_some_and(char::is_control);
        self.cursor.is_none_or(|p| inside(p.row, p.col)) && self.cells.iter().all(drawable)
    }

    /// History has negative rows, so nothing ever scrolls into it from here.
    pub(super) fn row(&self, y: i32) -> Vec<ShadowCell> {
        let on = |cell: &&ShadowCell| i32::from(cell.row) == y;
        self.cells.iter().filter(on).copied().collect()
    }
}

/// Put the cells over a row. Half of a wide glyph that loses the other half
/// becomes a blank. A cell that has no place in the row is refused.
pub(super) fn lay(row: &mut Row, cells: &[ShadowCell]) -> bool {
    let blank = |cell: &mut Cell| {
        cell.text.clear();
        cell.width = Width::Single;
    };
    for over in cells {
        let x = usize::from(over.col);
        if x >= row.cells.len() || over.text.is_some_and(char::is_control) {
            return false;
        }
        match row.cells[x].width {
            Width::Tail if x > 0 => blank(&mut row.cells[x - 1]),
            Width::Double if x + 1 < row.cells.len() => blank(&mut row.cells[x + 1]),
            _ => {}
        }
        let cell = &mut row.cells[x];
        blank(cell);
        cell.text.extend(over.text);
        cell.style = over.style;
        cell.link_index = None;
    }
    true
}

impl Terminal {
    /// The rows to draw on a desktop, with the shadow over them and its cursor. Whatever reads the terminal's text
    /// takes [`Terminal::read_rows`] instead. Any number of rows can be asked for.
    pub fn draw_rows(&mut self, first: i32, count: usize) -> Result<Frame> {
        let batch = (WINDOW_CELLS / usize::from(self.size.cols)).min(WINDOW_ROWS);
        let mut frame = self.read_rows(self.version, first, count.min(batch))?;
        while frame.rows.len() < count {
            let done = frame.rows.len();
            let next = first + i32::try_from(done).map_err(|_| Error::Bounds)?;
            let mut more = self.read_rows(self.version, next, (count - done).min(batch))?;
            for cell in more.rows.iter_mut().flat_map(|row| &mut row.cells) {
                if let Some(index) = &mut cell.link_index {
                    *index += frame.links.len();
                }
            }
            frame.rows.append(&mut more.rows);
            frame.links.append(&mut more.links);
        }
        if let Some(shadow) = self.shadow().filter(|s| s.fits(self.size)) {
            frame.cursor = shadow.cursor.unwrap_or(frame.cursor);
            for (y, row) in (first..).zip(&mut frame.rows) {
                lay(row, &shadow.row(y));
            }
        }
        Ok(frame)
    }
}
