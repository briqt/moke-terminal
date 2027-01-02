// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use gtk::{
    gdk::{RGBA, Rectangle},
    graphene::{Point, Rect},
    gsk, pango,
    prelude::*,
};
use moke_vt::{Frame, Size, Width};

pub const PAD: i32 = 12;

pub(super) const MONOSPACE: &str = "monospace-font-name";

pub(super) fn desktop_fonts() -> Option<gtk::gio::Settings> {
    let schema =
        gtk::gio::SettingsSchemaSource::default()?.lookup("org.gnome.desktop.interface", true)?;
    schema
        .has_key(MONOSPACE)
        .then(|| gtk::gio::Settings::new_full(&schema, None::<&gtk::gio::SettingsBackend>, None))
}

// The generic family can put a CJK face first, even for ASCII. Resolve a
// fixed-pitch face once and let the original context handle missing glyphs.
pub(super) fn text_font(context: &pango::Context, size: i32) -> pango::FontDescription {
    let mut desc = pango::FontDescription::from_string("Monospace");
    // Only the family follows the desktop. Size and emphasis belong to the terminal.
    desc.set_size(size * pango::SCALE / 2);
    if let Some(settings) = desktop_fonts() {
        let configured = pango::FontDescription::from_string(&settings.string(MONOSPACE));
        if let Some(name) = configured.family() {
            let mut choice = desc.clone();
            choice.set_family(&name);
            if let Some(font) = context.load_font(&choice)
                && font.has_char('M')
                && let Some(face) = font.face()
                && face.family().is_monospace()
                && face.family().name().eq_ignore_ascii_case(&name)
            {
                return choice;
            }
        }
    }
    let language = context.language().unwrap_or_else(pango::Language::default);
    if let Some(set) = context.load_fontset(&desc, &language) {
        set.foreach(|_, font| {
            if font.has_char('M')
                && let Some(face) = font.face()
                && face.family().is_monospace()
            {
                desc.set_family(&face.family().name());
                return true;
            }
            false
        });
    }
    desc
}

pub struct Grid {
    layout: pango::Layout,
    fonts: [pango::FontDescription; 4],
    symbols: pango::FontDescription,
    runs: [pango::Layout; 4],
    baseline: f32,
    pub font_size: i32,
    pub width: i32,
    pub height: i32,
}

impl Grid {
    pub fn new(widget: &impl IsA<gtk::Widget>, font_size: i32) -> Self {
        let layout = widget.create_pango_layout(Some("M"));
        let primary = text_font(&layout.context(), font_size);
        let fonts = std::array::from_fn(|style| {
            let mut desc = primary.clone();
            if style & 1 != 0 {
                desc.set_weight(pango::Weight::Bold);
            }
            if style & 2 != 0 {
                desc.set_style(pango::Style::Italic);
            }
            desc
        });
        layout.set_font_description(Some(&fonts[0]));
        layout.set_auto_dir(false);
        layout.set_single_paragraph_mode(true);
        let (width, height) = layout.pixel_size();
        // Pango lays out a run in fractional units. Match the measured grid
        // advance so a letter after a symbol starts at the same pixel as one
        // after a plain ASCII blank, without changing the font options.
        let runs = fonts.each_ref().map(|font| {
            let run = layout.copy();
            run.set_font_description(Some(font));
            let spacing = width * pango::SCALE - run.size().0;
            let attrs = pango::AttrList::new();
            attrs.insert(pango::AttrInt::new_letter_spacing(spacing));
            run.set_attributes(Some(&attrs));
            run
        });
        let baseline = layout.baseline() as f32 / pango::SCALE as f32 + 1.;
        let mut symbols = primary;
        symbols.set_family(&format!(
            "{},Symbols Nerd Font Mono,Noto Sans Symbols 2",
            symbols.family().unwrap_or_default()
        ));
        Self {
            layout,
            fonts,
            symbols,
            runs,
            baseline,
            font_size,
            width: width.max(1),
            height: height.max(1) + 2,
        }
    }

    #[cfg(test)]
    pub fn missing_symbols(&self, text: &str) -> i32 {
        let layout = self.layout.copy();
        layout.set_font_description(Some(&self.symbols));
        layout.set_text(text);
        layout.unknown_glyphs_count()
    }
    fn draw_symbol(&self, out: &gtk::Snapshot, text: &str, limit: i32, ink: RGBA) {
        self.layout.set_font_description(Some(&self.symbols));
        self.layout.set_text(text);
        let (rect, _) = self.layout.pixel_extents();
        let width = rect.width().max(1) as f32;
        let height = rect.height().max(1) as f32;
        let zoom = (limit as f32 / width)
            .min(self.height as f32 / height)
            .min(1.);
        // Borrowing gives the ink room on the right, not a new center.
        let x = ((self.width as f32 - width * zoom) / 2.).floor().max(0.) - rect.x() as f32 * zoom;
        let baseline = self.layout.baseline() as f32 / pango::SCALE as f32;
        let top = (self.baseline - (baseline - rect.y() as f32) * zoom)
            .round()
            .clamp(0., (self.height as f32 - height * zoom).max(0.));
        out.push_clip(&Rect::new(0., 0., limit as f32, self.height as f32));
        out.save();
        out.translate(&Point::new(x, top - rect.y() as f32 * zoom));
        if zoom < 1. {
            out.scale(zoom, zoom);
        }
        out.append_layout(&self.layout, &ink);
        out.restore();
        out.pop();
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
        image: &moke_desktop::unix::host::Image,
        (width, height): (i32, i32),
        preedit: &str,
        crop: f64,
        (query, focused): (Option<u64>, bool),
    ) {
        let frame = &image.frame;
        let mut marks = Vec::new();
        if !image.highlights.is_empty() {
            let cols = usize::from(frame.size.cols);
            marks.resize(cols * frame.rows.len(), 0u8);
            for highlight in &image.highlights {
                if matches!(highlight.kind, 2 | 3) && (query.is_none() || query != image.find_query)
                {
                    continue;
                }
                let offset = usize::from(highlight.row) * cols;
                if let Some(range) = marks.get_mut(
                    offset + usize::from(highlight.start)..offset + usize::from(highlight.end),
                ) {
                    if highlight.kind == 4 {
                        for mark in range {
                            *mark |= 4;
                        }
                    } else {
                        range.fill(highlight.kind);
                    }
                }
            }
        }
        self.draw(
            out,
            frame,
            (width, height),
            preedit,
            true,
            (&marks, crop as f32, image.high_contrast, focused),
        );
    }

    pub(crate) fn draw(
        &self,
        out: &gtk::Snapshot,
        frame: &Frame,
        (width, height): (i32, i32),
        preedit: &str,
        runs: bool,
        (marks, crop, high_contrast, focused): (&[u8], f32, bool, bool),
    ) {
        let paint = moke_vt::engine::grid_paint(frame);
        let channels = |argb: u32| {
            let [_, r, g, b] = argb.to_be_bytes();
            [r, g, b]
        };
        let paper = paper(frame);
        let rect = |color, x: i32, y: i32, w: i32, h: i32| {
            out.append_color(&color, &Rect::new(x as f32, y as f32, w as f32, h as f32))
        };
        rect(rgb(paper), 0, 0, width, height);
        let (cw, ch) = (self.width, self.height);
        let cursor = self.cursor(frame);
        let shape = moke_desktop::session::cursor_shape(frame.visible, frame.shape, focused);
        out.push_clip(&Rect::new(
            PAD as f32,
            PAD as f32,
            f32::from(frame.size.cols) * cw as f32,
            f32::from(frame.size.rows) * ch as f32,
        ));
        out.save();
        out.translate(&Point::new(0., -crop));
        let mut text = String::with_capacity(frame.size.cols.into());
        for (line, row) in frame.rows.iter().enumerate() {
            let y = PAD + line as i32 * ch;
            let mark = |col: u16| {
                marks
                    .get(line * usize::from(frame.size.cols) + usize::from(col))
                    .copied()
                    .unwrap_or(0)
            };
            let mut cells = row.cells.iter().peekable();
            while let Some(cell) = cells.next() {
                if matches!(cell.width, Width::Tail | Width::Padding) {
                    continue;
                }
                let x = PAD + i32::from(cell.col) * cw;
                let style = cell.style;
                let (foreground, background, flags) = paint(style);
                let (mut fg, mut bg) = (channels(foreground), channels(background));
                let highlight = mark(cell.col);
                match highlight & 3 {
                    1 => {
                        fg = [255; 3];
                        bg = [36, 94, 160];
                    }
                    2 => {
                        fg = [22; 3];
                        bg = [255, 225, 132];
                    }
                    3 => {
                        fg = [20; 3];
                        bg = [255, 165, 70];
                    }
                    _ => (),
                }
                let at_cursor = frame.visible && x == cursor.x() && y == cursor.y();
                let mut cols = if cell.width == Width::Double { 2 } else { 1 };
                text.clear();
                text.push_str(&cell.text);
                if runs && !at_cursor && plain(cell) {
                    while let Some(next) = cells.next_if(|c| {
                        c.col == cell.col + cols
                            && mark(c.col) == highlight
                            && c.style == style
                            && plain(c)
                            && !(frame.visible && y == cursor.y() && c.col == frame.cursor.col)
                    }) {
                        text.push_str(&next.text);
                        cols += 1;
                    }
                }
                let w = i32::from(cols) * cw;
                let cursor_color = moke_vt::engine::caret(frame.colors[258], bg);
                if at_cursor && shape == Some(1) {
                    fg = bg;
                    bg = cursor_color;
                }
                if bg != paper {
                    rect(rgb(bg), x, y, w, ch);
                }
                if at_cursor {
                    let ink = rgb(cursor_color);
                    match shape {
                        Some(0) => rect(ink, x, y, 2, ch),
                        Some(2) => rect(ink, x, y + ch - 2, w, 2),
                        Some(3) => {
                            rect(ink, x, y, w, 1);
                            rect(ink, x, y + ch - 1, w, 1);
                            rect(ink, x, y, 1, ch);
                            rect(ink, x + w - 1, y, 1, ch);
                        }
                        _ => (),
                    }
                }
                if flags & 8 != 0 {
                    continue;
                }
                if high_contrast {
                    let color = |[r, g, b]: [u8; 3]| u32::from_be_bytes([255, r, g, b]);
                    fg = channels(moke_vt::engine::high_contrast(
                        style,
                        &cell.text,
                        color(fg),
                        color(bg),
                    ));
                }
                let ink = rgb(fg);
                if !text.trim().is_empty() {
                    out.save();
                    out.translate(&Point::new(x as f32, y as f32));
                    if let Some(c) = text
                        .chars()
                        .next()
                        .filter(|c| c.len_utf8() == text.len() && moke_glyph::classify(*c as u32))
                    {
                        glyph(out, c, w, ch, ink);
                    } else if cell.width == Width::Single
                        && text.len() > 1
                        && text.chars().next().is_some_and(|c| {
                            c.len_utf8() == text.len() && moke_vt::engine::symbol(c as u32)
                        })
                    {
                        use moke_vt::engine::Borrow;
                        let borrow = cells.peek().is_some_and(|next| {
                            if next.col != cell.col + 1
                                || next.width != Width::Single
                                || !matches!(next.text.as_str(), "" | " ")
                            {
                                return false;
                            }
                            let entry = |c: &moke_vt::Cell, paper| Borrow {
                                style: c.style,
                                background: paper,
                                covered: mark(c.col) != 0,
                                cursor: frame.visible
                                    && y == cursor.y()
                                    && c.col == frame.cursor.col,
                            };
                            entry(cell, background).mask(entry(next, paint(next.style).1)) & 2 != 0
                        });
                        self.draw_symbol(out, &text, if borrow { 2 * cw } else { cw }, ink);
                    } else if cols > 1 && plain(cell) {
                        let layout = &self.runs[usize::from(flags & 3)];
                        layout.set_text(&text);
                        let (_, th) = layout.pixel_size();
                        out.translate(&Point::new(0., ((ch - th) as f32 / 2.).round()));
                        out.append_layout(layout, &ink);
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
                if flags & 0x700 != 0 || highlight & 4 != 0 {
                    rect(
                        if style.underline == -1 {
                            ink
                        } else {
                            let (line, _, _) = paint(moke_vt::Style {
                                fg: style.underline,
                                bg: style.underline,
                                flags: 0,
                                ..style
                            });
                            rgb(channels(line))
                        },
                        x,
                        y + ch - 2,
                        w,
                        1,
                    );
                }
                if flags & 4 != 0 {
                    rect(ink, x, y + ch / 2, w, 1);
                }
                if style.flags & 128 != 0 {
                    rect(ink, x, y, w, 1);
                }
            }
        }
        out.restore();
        out.pop();
        if !preedit.is_empty() {
            self.layout.set_font_description(Some(&self.fonts[0]));
            self.layout.set_text(preedit);
            let (tw, th) = self.layout.pixel_size();
            let x = cursor.x().min(width - tw).max(0);
            let y = (cursor.y() - crop as i32).min(height - th).max(0);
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

pub(crate) fn paper(frame: &Frame) -> [u8; 3] {
    frame.colors[if frame.modes.reverse { 256 } else { 257 }]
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
