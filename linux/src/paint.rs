// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use gtk::{
    gdk::{RGBA, Rectangle},
    graphene::{Point, Rect},
    gsk, pango,
    prelude::*,
};
use moke_vt::{Frame, Size, Width};

pub const PAD: i32 = 12;
const FONT: &str = "Monospace 11";

pub struct Grid {
    layout: pango::Layout,
    fonts: [pango::FontDescription; 4],
    pub width: i32,
    pub height: i32,
}

impl Grid {
    pub fn new(widget: &impl IsA<gtk::Widget>) -> Self {
        let layout = widget.create_pango_layout(Some("M"));
        let fonts = [
            FONT,
            "Monospace Bold 11",
            "Monospace Italic 11",
            "Monospace Bold Italic 11",
        ]
        .map(pango::FontDescription::from_string);
        layout.set_font_description(Some(&fonts[0]));
        layout.set_auto_dir(false);
        layout.set_single_paragraph_mode(true);
        let (width, height) = layout.pixel_size();
        Self {
            layout,
            fonts,
            width: width.max(1),
            height: height.max(1) + 2,
        }
    }

    pub fn size(&self, width: i32, height: i32, scale: i32) -> Size {
        Size {
            cols: ((width - PAD * 2) / self.width).clamp(2, 1024) as u16,
            rows: ((height - PAD * 2) / self.height).clamp(2, 1024) as u16,
            cell_width: (self.width * scale) as u16,
            cell_height: (self.height * scale) as u16,
        }
    }

    pub fn cursor(&self, frame: &Frame) -> Rectangle {
        Rectangle::new(
            PAD + i32::from(frame.cursor.col) * self.width,
            PAD + (frame.cursor.row - frame.first) * self.height,
            self.width,
            self.height,
        )
    }

    pub fn paint(
        &self,
        out: &gtk::Snapshot,
        frame: &Frame,
        width: i32,
        height: i32,
        preedit: &str,
    ) {
        self.draw(out, frame, width, height, preedit, true);
    }

    pub(crate) fn draw(
        &self,
        out: &gtk::Snapshot,
        frame: &Frame,
        width: i32,
        height: i32,
        preedit: &str,
        runs: bool,
    ) {
        let palette = |index: i32, fallback: usize| match index {
            -1 => frame.colors[fallback],
            0..=255 => frame.colors[index as usize],
            _ => [(index >> 16) as u8, (index >> 8) as u8, index as u8],
        };
        let paper = frame.colors[if frame.modes.reverse { 256 } else { 257 }];
        let rect = |color, x: i32, y: i32, w: i32, h: i32| {
            out.append_color(&color, &Rect::new(x as f32, y as f32, w as f32, h as f32))
        };
        rect(rgb(paper), 0, 0, width, height);
        let (cw, ch) = (self.width, self.height);
        let cursor = self.cursor(frame);
        let mut text = String::with_capacity(frame.size.cols.into());
        for (line, row) in frame.rows.iter().enumerate() {
            let y = PAD + line as i32 * ch;
            let mut cells = row.cells.iter().peekable();
            while let Some(cell) = cells.next() {
                if matches!(cell.width, Width::Tail | Width::Padding) {
                    continue;
                }
                let x = PAD + i32::from(cell.col) * cw;
                let style = cell.style;
                let flags = style.flags;
                let mut fg = palette(style.fg, 256);
                let mut bg = palette(style.bg, 257);
                if (flags & 16 != 0) ^ frame.modes.reverse {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let at_cursor = frame.visible && x == cursor.x() && y == cursor.y();
                let mut cols = if cell.width == Width::Double { 2 } else { 1 };
                text.clear();
                text.push_str(&cell.text);
                if runs && !at_cursor && plain(cell) {
                    while let Some(next) = cells.next_if(|c| {
                        c.col == cell.col + cols
                            && c.style == style
                            && plain(c)
                            && !(frame.visible && y == cursor.y() && c.col == frame.cursor.col)
                    }) {
                        text.push_str(&next.text);
                        cols += 1;
                    }
                }
                let w = i32::from(cols) * cw;
                let cursor_color = if bg
                    .map(u32::from)
                    .into_iter()
                    .zip([299, 587, 114])
                    .map(|(c, k)| c * k)
                    .sum::<u32>()
                    > 128000
                {
                    [0; 3]
                } else {
                    [255; 3]
                };
                if at_cursor && frame.shape == 1 {
                    fg = bg;
                    bg = cursor_color;
                }
                if bg != paper {
                    rect(rgb(bg), x, y, w, ch);
                }
                if at_cursor {
                    let ink = rgb(cursor_color);
                    match frame.shape {
                        0 => rect(ink, x, y, 2, ch),
                        2 => rect(ink, x, y + ch - 2, w, 2),
                        3 => {
                            rect(ink, x, y, w, 1);
                            rect(ink, x, y + ch - 1, w, 1);
                            rect(ink, x, y, 1, ch);
                            rect(ink, x + w - 1, y, 1, ch);
                        }
                        _ => (),
                    }
                }
                if flags & 32 != 0 {
                    continue;
                }
                let mut ink = rgb(fg);
                if flags & 4 != 0 {
                    ink.set_alpha(0.6);
                }
                if !text.trim().is_empty() {
                    out.save();
                    out.translate(&Point::new(x as f32, y as f32));
                    if let Some(c) = text
                        .chars()
                        .next()
                        .filter(|c| c.len_utf8() == text.len() && moke_glyph::classify(*c as u32))
                    {
                        glyph(out, c, w, ch, ink);
                    } else {
                        self.layout
                            .set_font_description(Some(&self.fonts[usize::from(flags & 3)]));
                        self.layout.set_text(&text);
                        let (tw, th) = self.layout.pixel_size();
                        let zoom = (w as f32 / tw.max(1) as f32).min(1.);
                        out.translate(&Point::new(
                            0.,
                            ((ch as f32 - th as f32 * zoom) / 2.).round(),
                        ));
                        if zoom < 1. {
                            out.scale(zoom, zoom);
                        }
                        out.append_layout(&self.layout, &ink);
                    }
                    out.restore();
                }
                if flags & 0x700 != 0 {
                    rect(
                        if style.underline == -1 {
                            ink
                        } else {
                            rgb(palette(style.underline, 256))
                        },
                        x,
                        y + ch - 2,
                        w,
                        1,
                    );
                }
                if flags & 64 != 0 {
                    rect(ink, x, y + ch / 2, w, 1);
                }
                if flags & 128 != 0 {
                    rect(ink, x, y, w, 1);
                }
            }
        }
        if !preedit.is_empty() {
            self.layout.set_font_description(Some(&self.fonts[0]));
            self.layout.set_text(preedit);
            let (tw, th) = self.layout.pixel_size();
            let x = cursor.x().min(width - tw).max(0);
            let y = cursor.y().min(height - th).max(0);
            rect(RGBA::WHITE, x, y, tw, th);
            rect(RGBA::BLACK, x, y + th - 1, tw, 1);
            out.save();
            out.translate(&Point::new(x as f32, y as f32));
            out.append_layout(&self.layout, &RGBA::BLACK);
            out.restore();
        }
    }
}

fn plain(c: &moke_vt::Cell) -> bool {
    c.width == Width::Single && c.text.len() == 1 && c.text.is_ascii()
}

fn rgb([r, g, b]: [u8; 3]) -> RGBA {
    RGBA::new(
        f32::from(r) / 255.,
        f32::from(g) / 255.,
        f32::from(b) / 255.,
        1.,
    )
}

fn glyph(out: &gtk::Snapshot, c: char, w: i32, h: i32, ink: RGBA) {
    use moke_glyph::{Cell, Op, Prim, geometry};
    for prim in geometry(
        c as u32,
        Cell {
            w: w as u16,
            h: h as u16,
            light: 1,
        },
    )
    .prims
    {
        match prim {
            Prim::Rect {
                x0,
                y0,
                x1,
                y1,
                alpha,
            } => {
                let mut fill = ink;
                fill.set_alpha(fill.alpha() * f32::from(alpha) / 255.);
                out.append_color(
                    &fill,
                    &Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32),
                );
            }
            Prim::Fill(ops) => {
                let path = gsk::PathBuilder::new();
                for op in ops {
                    match op {
                        Op::Move(x, y) => path.move_to(x, y),
                        Op::Line(x, y) => path.line_to(x, y),
                        Op::Cubic(x, y, a, b, u, v) => path.cubic_to(x, y, a, b, u, v),
                        Op::Close => path.close(),
                    }
                }
                out.append_fill(&path.to_path(), gsk::FillRule::Winding, &ink);
            }
        }
    }
}
