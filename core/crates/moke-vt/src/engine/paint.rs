// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Cursor, symbols::SYMBOLS};
use crate::Style;

pub(super) const GLYPH: u8 = 8;
pub(super) const FLAG_START: u8 = 8;

pub(super) fn primitive(cp: u32) -> [u8; 3] {
    if moke_glyph::classify(cp) {
        [GLYPH, 0, 0]
    } else {
        [0; 3]
    }
}

/// A character drawn as an icon rather than as text. Its ink may leave its column.
pub fn symbol(cp: u32) -> bool {
    if cp < 128 {
        return false;
    }
    let index = SYMBOLS.partition_point(|&(_, end)| end < cp);
    SYMBOLS.get(index).is_some_and(|&(start, _)| start <= cp)
}

/// The color to draw the cursor with: its own, which a program can change, or a neutral one
/// where the ground would hide it.
pub fn caret(own: [u8; 3], ground: [u8; 3]) -> [u8; 3] {
    let bright =
        |[r, g, b]: [u8; 3]| u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 > 128_000;
    match (bright(ground), bright(own)) {
        (true, true) => [0; 3],
        (false, false) => [255; 3],
        _ => own,
    }
}

const BOLD: u16 = 1;
const ITALIC: u16 = 2;
const DIM: u16 = 4;
const BLINK: u16 = 8;
const INVERSE: u16 = 16;
const HIDDEN: u16 = 32;
const STRIKE: u16 = 64;
const LINE: u16 = 0x700;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Paint {
    pub colors: [u32; 4],
    pub flags: u8,
    pub underline: u8,
    pub line_color: [u32; 2],
    pub link: i32,
}

impl Paint {
    pub fn enhance(&mut self, style: Style, mark: u8, cursor: Option<u32>) {
        // The packed reader draws search above the paper, then the block
        // cursor above both. Keep the original backgrounds for that pass.
        let paper = self.colors[1];
        let visible = if mark & 4 != 0 {
            0xffe8a92b
        } else if mark & 2 != 0 {
            let blend = |shift: u32| {
                let base = (paper >> shift) & 255;
                let overlay = (0xffe8a92bu32 >> shift) & 255;
                ((base * (255 - 92) + overlay * 92 + 127) / 255) << shift
            };
            0xff000000 | blend(16) | blend(8) | blend(0)
        } else {
            paper
        };
        self.colors[0] = super::contrast::ink(style, self.colors[0], visible);
        self.colors[2] = if let Some(cursor) = cursor {
            super::contrast::ink(style, self.colors[2], cursor)
        } else {
            self.colors[0]
        };
        if style.underline == -1 {
            self.line_color = [self.colors[0], self.colors[2]];
        }
    }
}

pub(super) struct Brush<'a> {
    pub palette: &'a [u32; 259],
    pub reverse: bool,
    pub cursor: Option<Cursor>,
}

impl Brush<'_> {
    fn color(&self, index: i32, default: u32, bright: bool) -> u32 {
        match index {
            -1 => default,
            0..=7 if bright => self.palette[index as usize + 8],
            0..=255 => self.palette[index as usize],
            _ => 0xff000000 | index as u32,
        }
    }

    pub fn resolve(
        &self,
        style: Style,
        selected: bool,
        focus: bool,
        block: bool,
        link: i32,
    ) -> Paint {
        let f = style.flags;
        let bold = f & (BOLD | BLINK) != 0;
        let fg = self.color(style.fg, self.palette[256], bold);
        let bg = self.color(style.bg, self.palette[257], false);
        let phase = |cursor: bool| {
            let invert = (self.reverse || cursor || selected) ^ (f & INVERSE != 0);
            let (ink, paper) = if invert { (bg, fg) } else { (fg, bg) };
            let ink = if focus {
                if cursor || selected { ink } else { 0xff141516 }
            } else if f & DIM != 0 {
                let dim = |c: u32| ((ink >> c) & 255) * 2 / 3;
                0xff000000 | (dim(16) << 16) | (dim(8) << 8) | dim(0)
            } else {
                ink
            };
            (ink, paper)
        };
        let (ink, paper) = phase(false);
        let (on, on_paper) = if block { phase(true) } else { (ink, paper) };
        Paint {
            colors: [ink, paper, on, on_paper],
            flags: u8::from(bold)
                | (f & ITALIC) as u8
                | ((f & STRIKE) >> 4) as u8
                | ((f & HIDDEN) >> 2) as u8
                | ((f & BLINK) << 1) as u8,
            underline: ((f & LINE) >> 8) as u8,
            line_color: [ink, on].map(|c| self.color(style.underline, c, false)),
            link,
        }
    }
}

/// Whether a symbol may draw over the blank column after it.
// Compare source styles before relaxing equality for undecorated blanks.
// Suppress ink conflicts for both columns, separately for each cursor phase.
#[derive(Clone, Copy)]
pub struct Borrow {
    pub style: Style,
    pub background: u32,
    pub covered: bool,
    pub cursor: bool,
}
impl Borrow {
    /// Bit 0 allows it while the cursor is hidden, bit 1 while it is shown.
    pub fn mask(self, next: Self) -> u8 {
        if self.covered || next.covered {
            return 0;
        }
        if self.style != next.style
            && (((self.style.flags | next.style.flags) & (LINE | STRIKE)) != 0
                || self.background != next.background)
        {
            return 0;
        }
        if self.cursor || next.cursor { 1 } else { 3 }
    }
}

#[test]
fn a_cursor_keeps_its_color_where_it_can_be_seen() {
    let (dark, light, own) = ([16; 3], [250; 3], [0xc0, 0x40, 0]);
    assert_eq!(caret([255; 3], dark), [255; 3]);
    assert_eq!(caret([0; 3], light), [0; 3]);
    // What a program chose, on the paper and on a cell that would hide it.
    assert_eq!(caret(own, light), own);
    assert_eq!(caret(own, dark), [255; 3]);
    assert_eq!(caret([255, 220, 0], light), [0; 3]);
}
