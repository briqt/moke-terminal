// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What terminals are drawn with, which is also what their programs are told.
use moke_vt::Palette;
use serde_json::Value;
use windows::Win32::Graphics::Gdi;

pub type Rgb = [u8; 3];

/// How the window looks. A contrast theme of the system brings its own colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Dark,
    Light,
    Contrast,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Colors {
    pub look: Look,
    /// ANSI, the cube and the grays, then foreground, background and cursor.
    pub table: Palette,
    /// Whether text is adjusted until it stands out from what is behind it.
    pub high: bool,
    /// Text and ground of a selection. Text without a color keeps its own.
    pub selected: (Option<Rgb>, Rgb),
}

impl Default for Colors {
    fn default() -> Self {
        Self::new(&Value::Null, Look::Dark)
    }
}
impl Colors {
    pub fn new(settings: &Value, look: Look) -> Self {
        if look == Look::Contrast {
            let system = |index| {
                let [r, g, b, _] = unsafe { Gdi::GetSysColor(index) }.to_le_bytes();
                [r, g, b]
            };
            let ink = system(Gdi::COLOR_WINDOWTEXT);
            // Text has this one color there, whatever a program asks for.
            let mut table = [ink; 259];
            table[257] = system(Gdi::COLOR_WINDOW);
            return Self {
                look,
                table,
                high: false,
                selected: (
                    Some(system(Gdi::COLOR_HIGHLIGHTTEXT)),
                    system(Gdi::COLOR_HIGHLIGHT),
                ),
            };
        }
        let dark = look == Look::Dark;
        let (palette, high) = moke_desktop::preferences::terminal_colors(settings, dark, false);
        Self {
            look,
            table: palette.table(),
            high,
            selected: (None, if dark { [49, 78, 121] } else { [177, 211, 254] }),
        }
    }
    /// The table to draw a picture with, given its own and the colors it was
    /// taken with. What its program changed stays, except in a contrast theme.
    pub fn draw(&self, picture: &Palette, taken: &Self) -> Palette {
        if self.look == Look::Contrast {
            return self.table;
        }
        std::array::from_fn(|i| {
            if picture[i] == taken.table[i] {
                self.table[i]
            } else {
                picture[i]
            }
        })
    }
}
