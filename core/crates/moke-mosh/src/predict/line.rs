// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{Glyph, Grid, Position, Screen, Shadow, ShadowCell};
use zeroize::Zeroize;

pub(super) const WIDTH: usize = 161;

pub(super) enum Key {
    Insert(u8),
    Back,
    Left,
    Right,
    Home,
    End,
}

impl Key {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        Some(match bytes {
            [b @ b' '..=b'~'] => Self::Insert(*b),
            [8 | 127] => Self::Back,
            b"\x1b[D" | b"\x1bOD" => Self::Left,
            b"\x1b[C" | b"\x1bOC" => Self::Right,
            [1] => Self::Home,
            [5] => Self::End,
            _ => return None,
        })
    }

    pub fn mate(&self) -> Option<char> {
        Some(match self {
            Self::Insert(b'(') => ')',
            Self::Insert(b'[') => ']',
            Self::Insert(b'{') => '}',
            Self::Insert(b'"') => '"',
            Self::Insert(b'\'') => '\'',
            _ => return None,
        })
    }

    pub fn wipe(&mut self) {
        if let Self::Insert(byte) = self {
            byte.zeroize();
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Area {
    left: usize,
    end: usize,
    wall: usize,
    jumps: bool,
    pub command: bool,
    pub suggestion: bool,
    pub paired: bool,
    entry: bool,
    placeholder: bool,
}

type Cell<S> = (Glyph, S);

fn clear(glyph: &mut Glyph) {
    if let Glyph::Char(ch) = glyph {
        ch.zeroize();
    }
}

pub(super) struct Line<S> {
    grid: Grid,
    cursor: Position,
    pen: S,
    cells: Vec<Cell<S>>,
}

impl<S> Drop for Line<S> {
    fn drop(&mut self) {
        for (glyph, _) in &mut self.cells {
            clear(glyph);
        }
    }
}

impl<S: Copy + PartialEq> Line<S> {
    pub fn read(raw: &dyn Screen<Style = S>) -> Option<Self> {
        let grid = raw.grid();
        let cursor = raw.cursor();
        if cursor.col >= grid.cols || cursor.row >= grid.rows || usize::from(grid.cols) > WIDTH {
            return None;
        }
        let mut line = Self {
            grid,
            cursor,
            pen: raw.pen(),
            cells: Vec::with_capacity(usize::from(grid.cols)),
        };
        for col in 0..grid.cols {
            let (glyph, style) = raw.cell(Position { col, ..cursor });
            line.cells.push((
                match glyph {
                    Glyph::Char(' ') => Glyph::Blank,
                    other => other,
                },
                style,
            ));
        }
        Some(line)
    }

    pub fn work(&self) -> Self {
        Self {
            grid: self.grid,
            cursor: self.cursor,
            pen: self.pen,
            cells: self.cells.clone(),
        }
    }

    pub fn agrees(&self, other: &Self, area: Area) -> bool {
        let stop = (area.wall + 1).min(self.cells.len());
        self.grid == other.grid
            && self.cursor == other.cursor
            && if area.suggestion || area.entry || area.paired {
                self.same_text(other, stop)
            } else {
                self.pen == other.pen && self.cells[..stop] == other.cells[..stop]
            }
    }

    fn same_text(&self, other: &Self, stop: usize) -> bool {
        self.cells[..stop]
            .iter()
            .zip(&other.cells)
            .all(|(a, b)| a.0 == b.0)
    }

    // Newly drawn suffixes can justify following existing text, never inserting into it.
    pub fn offered(&self, other: &Self, mut area: Area) -> Option<Area> {
        let c = usize::from(self.cursor.col);
        if !area.command
            || area.suggestion
            || area.end != c
            || area.wall != self.cells.len()
            || self.grid != other.grid
            || self.cursor != other.cursor
            || !self.same_text(other, c)
        {
            return None;
        }
        let end = other
            .cells
            .iter()
            .rposition(|cell| cell.0 != Glyph::Blank)?
            + 1;
        if end <= c || end >= area.wall || !other.plain(c, end) {
            return None;
        }
        area.end = end;
        area.suggestion = true;
        area.jumps = false;
        Some(area)
    }

    pub fn question(&self) -> bool {
        let before = &self.cells[..usize::from(self.cursor.col)];
        let last = before.iter().rev().find(|cell| cell.0 != Glyph::Blank);
        last.is_some_and(|cell| matches!(cell.0, Glyph::Char('?' | ']')))
    }

    // A field and a line of text may have the same geometry.
    pub fn candidates(&self) -> Option<(Vec<Area>, usize)> {
        let c = usize::from(self.cursor.col);
        let prompt =
            |cell: &Cell<S>| matches!(cell.0, Glyph::Char('$' | '%' | '>' | '#' | '❯' | '›'));
        let ink = |cell: &Cell<S>| cell.0 != Glyph::Blank;
        let before = &self.cells[..c];
        let first = before.iter().position(ink);
        let entry = first.is_some_and(|i| matches!(before[i].0, Glyph::Char('❯' | '›')));
        let start = first.filter(|&i| prompt(&before[i]) && i + 1 < c && !ink(&before[i + 1]));
        let suffix = before
            .iter()
            .rposition(ink)
            .is_some_and(|i| i + 1 < c && prompt(&before[i]));
        if start.is_none()
            && !suffix
            && before
                .iter()
                .any(|cell| matches!(cell.0, Glyph::Char(':' | '?' | ']')))
        {
            return None;
        }
        let left = start.map_or(c, |i| i + 2);
        let command = start.is_some() || suffix || entry;
        let jumps = c == 0 || command;
        let needed = if command || ink(&self.cells[c]) { 1 } else { 5 };
        let end = self.cells.iter().rposition(ink).map_or(c, |i| c.max(i + 1));
        let mut areas = Vec::with_capacity(3);
        let wall = self.cells.len();
        if entry && c == left && ink(&self.cells[c]) {
            areas.push(Area {
                left,
                end: c,
                wall,
                jumps,
                command,
                suggestion: false,
                paired: false,
                entry,
                placeholder: true,
            });
        }
        if end < wall && self.plain(left, end) {
            areas.push(Area {
                left,
                end,
                wall,
                jumps,
                command,
                entry,
                placeholder: false,
                paired: false,
                suggestion: false,
            });
        }
        if command && ink(&self.cells[c]) && end < wall && self.plain(c, end) {
            areas.push(Area {
                left,
                end,
                wall,
                jumps: false,
                command,
                entry,
                placeholder: false,
                paired: false,
                suggestion: true,
            });
        }
        if !ink(&self.cells[c])
            && self.plain(left, c)
            && let Some(offset) = self.cells[c..].iter().position(ink)
        {
            areas.push(Area {
                left,
                end: c,
                wall: c + offset,
                jumps,
                command,
                entry,
                placeholder: false,
                paired: false,
                suggestion: false,
            });
        }
        (!areas.is_empty()).then_some((areas, needed))
    }

    fn plain(&self, start: usize, end: usize) -> bool {
        self.cells[start..end]
            .iter()
            .all(|cell| matches!(cell.0, Glyph::Blank | Glyph::Char('!'..='~')))
    }

    fn set(&mut self, index: usize, cell: Cell<S>) {
        clear(&mut self.cells[index].0);
        self.cells[index] = cell;
    }

    // Away from a command prompt, pairing and gaps can change edit semantics.
    pub fn defer(&self, area: Area, key: &Key) -> bool {
        if area.command {
            return false;
        }
        if key.mate().is_some() {
            return !area.paired;
        }
        let c = usize::from(self.cursor.col);
        match key {
            Key::Back if c > area.left && c < area.end => {
                self.cells[c - 1].0 == Glyph::Blank && self.cells[c].0 == Glyph::Blank
            }
            _ => false,
        }
    }

    // Return whether the operation supplied visible evidence of insertion.
    pub fn apply(&mut self, area: &mut Area, key: &Key) -> Option<bool> {
        let mut c = usize::from(self.cursor.col);
        let d = area.end;
        if area.placeholder {
            // A redraw may replace the entire hint. Only a peer match can select this path.
            for i in c..area.wall {
                self.set(i, (Glyph::Blank, self.pen));
            }
            area.placeholder = false;
        }
        if area.suggestion {
            let Key::Insert(b) = key else {
                return None;
            };
            let glyph = if *b == b' ' {
                Glyph::Blank
            } else {
                Glyph::Char(char::from(*b))
            };
            if c >= d || self.cells[c].0 != glyph {
                return None;
            }
            self.set(c, (glyph, self.pen));
            self.cursor.col += 1;
            return Some(!matches!(*b, b' ' | b'*'));
        }
        if area.paired {
            if let Key::Insert(b) = key
                && matches!(b, b')' | b']' | b'}' | b'"' | b'\'')
                && self.cells[c].0 == Glyph::Char(char::from(*b))
            {
                self.cursor.col += 1;
                return Some(false);
            }
            if let (Some(mate), Key::Insert(ch)) = (key.mate(), key) {
                if d + 2 >= area.wall {
                    return None;
                }
                for i in (c..d).rev() {
                    self.set(i + 2, self.cells[i]);
                }
                self.set(c, (Glyph::Char(char::from(*ch)), self.pen));
                self.set(c + 1, (Glyph::Char(mate), self.pen));
                area.end += 2;
                self.cursor.col += 1;
                return Some(false);
            }
        }
        let mut proof = false;
        match key {
            Key::Insert(b) if d + 1 < area.wall => {
                let ch = char::from(*b);
                if matches!(ch, ')' | ']' | '}' | '"' | '\'') && self.cells[c].0 == Glyph::Char(ch)
                {
                    return None;
                }
                let glyph = if ch == ' ' {
                    Glyph::Blank
                } else {
                    Glyph::Char(ch)
                };
                proof = ch != ' ' && ch != '*' && self.cells[c].0 != glyph;
                for i in (c..d).rev() {
                    self.set(i + 1, self.cells[i]);
                }
                self.set(c, (glyph, self.pen));
                area.end += 1;
                c += 1;
            }
            Key::Back if c > area.left => {
                if let (Glyph::Char(a), Glyph::Char(b)) = (self.cells[c - 1].0, self.cells[c].0)
                    && matches!(
                        (a, b),
                        ('(', ')') | ('[', ']') | ('{', '}') | ('"', '"') | ('\'', '\'')
                    )
                {
                    if !area.paired || c >= d {
                        return None;
                    }
                    for i in c + 1..d {
                        self.set(i - 2, self.cells[i]);
                    }
                    self.set(d - 2, (Glyph::Blank, self.pen));
                    self.set(d - 1, (Glyph::Blank, self.pen));
                    area.end -= 2;
                    self.cursor.col -= 1;
                    return Some(false);
                }
                for i in c..d {
                    self.set(i - 1, self.cells[i]);
                }
                self.set(d - 1, (Glyph::Blank, self.pen));
                area.end -= 1;
                c -= 1;
            }
            Key::Left if c > area.left => c -= 1,
            Key::Right if c < d => c += 1,
            Key::Home if area.jumps && c > area.left => c = area.left,
            Key::End if area.jumps && c < d => c = d,
            _ => return None,
        }
        self.cursor.col = c as u16;
        Some(proof)
    }

    pub fn diff(&self, base: &Self, cursor_only: bool, out: &mut Shadow<S>) {
        out.cursor = (self.cursor != base.cursor).then_some(self.cursor);
        for (i, (&(glyph, style), old)) in self.cells.iter().zip(&base.cells).enumerate() {
            if (glyph, style) != *old && (!cursor_only || glyph == old.0) {
                let text = match glyph {
                    Glyph::Blank => None,
                    Glyph::Char(ch) => Some(ch),
                    Glyph::Other => continue,
                };
                out.cells.push(ShadowCell {
                    at: Position {
                        col: i as u16,
                        ..self.cursor
                    },
                    text,
                    style,
                    underline: false,
                });
            }
        }
    }
}
