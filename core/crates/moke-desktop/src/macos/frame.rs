// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_vt::{
    Width,
    engine::{glyph, grid_paint},
};

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Cell {
    offset: u32,
    length: u32,
    foreground: u32,
    background: u32,
    flags: u16,
    columns: u8,
    highlight: u8,
}

struct Storage {
    cells: Vec<Cell>,
    text: Vec<u8>,
}

#[repr(C)]
struct Screen {
    view: u64,
    binding: u64,
    attempt: u64,
    serial: u64,
    background: u32,
    /// The one that the program sees, see `moke_vt::engine::caret`.
    cursor: u32,
    cols: u16,
    rows: u16,
    x: u16,
    y: u16,
    visible: u8,
    shape: u8,
    cells: *const Cell,
    text: *const u8,
    bytes: usize,
    crop: u16,
    terminal_rows: u16,
    selection: u64,
    revision: u64,
    find_query: u64,
    high_contrast: u8,
    alternate: u8,
    /// The rows of `crate::notice::Watched`, less than zero without one.
    cursor_row: i32,
    last_row: i32,
}

fn paint_cells<const HIGH: bool>(frame: &moke_vt::Frame, cells: &mut [Cell], text: &mut Vec<u8>) {
    let cols = frame.size.cols;
    let paint = grid_paint(frame);
    for (r, row) in frame.rows.iter().enumerate() {
        for cell in &row.cells {
            let i = r * usize::from(cols) + usize::from(cell.col);
            if matches!(cell.width, Width::Tail | Width::Padding) {
                continue;
            }
            let (foreground, background, flags) = paint(cell.style);
            let foreground = if HIGH {
                moke_vt::engine::high_contrast(cell.style, &cell.text, foreground, background)
            } else {
                foreground
            };
            let columns = if cell.width == Width::Double { 2 } else { 1 };
            cells[i] = Cell {
                offset: text.len() as u32,
                length: cell.text.len() as u32,
                foreground,
                background,
                flags,
                columns,
                highlight: 0,
            };
            text.extend_from_slice(cell.text.as_bytes());
            if columns == 2 && cell.col + 1 < cols {
                cells[i + 1] = Cell {
                    length: 0,
                    columns: 0,
                    ..cells[i]
                };
            }
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_frame(app: *const App, out: *mut Screen) -> *mut Storage {
    catch_unwind(AssertUnwindSafe(|| {
        if out.is_null() || app.is_null() {
            return ptr::null_mut();
        }
        let Some(image) = (unsafe { &*app }).take_frame() else {
            return ptr::null_mut();
        };
        let frame = image.frame;
        let cols = frame.size.cols;
        let Ok(rows) = u16::try_from(frame.rows.len()) else {
            return ptr::null_mut();
        };
        if rows < 2 || cols < 2 {
            return ptr::null_mut();
        }
        let color = |index: usize| {
            let [r, g, b] = frame.colors[index];
            u32::from_be_bytes([255, r, g, b])
        };
        let background = color(if frame.modes.reverse { 256 } else { 257 });
        let count = usize::from(cols) * usize::from(rows);
        let mut cells = vec![
            Cell {
                background,
                ..Cell::default()
            };
            count
        ];
        let mut text = Vec::with_capacity(count);
        if image.high_contrast {
            paint_cells::<true>(&frame, &mut cells, &mut text);
        } else {
            paint_cells::<false>(&frame, &mut cells, &mut text);
        }
        for mark in image.highlights {
            let start = usize::from(mark.row) * usize::from(cols);
            if mark.row >= rows || mark.start > mark.end || mark.end > cols {
                continue;
            }
            for cell in &mut cells[start + usize::from(mark.start)..start + usize::from(mark.end)] {
                if mark.kind == 4 {
                    cell.flags |= 0x100;
                } else if cell.highlight != 1 && (mark.kind == 1 || mark.kind > cell.highlight) {
                    cell.highlight = mark.kind;
                }
            }
        }
        let (selection, revision) = image.selection.unwrap_or_default();
        let y = frame.cursor.row - frame.first;
        let watched = crate::notice::Watched::new(&frame, image.crop > 0);
        let row = |row: Option<u16>| row.map_or(-1, i32::from);
        let screen = Screen {
            view: image.view,
            binding: image.binding,
            attempt: image.attempt,
            serial: image.serial,
            background,
            cursor: color(258),
            cols,
            rows,
            x: frame.cursor.col,
            y: y.clamp(0, i32::from(rows) - 1) as u16,
            visible: u8::from(frame.visible && (0..i32::from(rows)).contains(&y)),
            shape: frame.shape,
            cells: cells.as_ptr(),
            text: text.as_ptr(),
            bytes: text.len(),
            crop: image.crop,
            terminal_rows: frame.size.rows,
            selection,
            revision,
            find_query: image.find_query.unwrap_or_default(),
            high_contrast: image.high_contrast.into(),
            alternate: frame.alternate.into(),
            cursor_row: row(watched.cursor),
            last_row: row(watched.last),
        };
        unsafe { out.write(screen) };
        Box::into_raw(Box::new(Storage { cells, text }))
    }))
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_release(storage: *mut Storage) {
    if !storage.is_null() {
        let Storage { cells, text } = *unsafe { Box::from_raw(storage) };
        drop((cells, text));
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Path {
    kind: u32,
    x: f32,
    y: f32,
    a: f32,
    b: f32,
    c: f32,
    d: f32,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_geometry(cp: u32, w: u16, h: u16, out: *mut Path, cap: usize) -> usize {
    catch_unwind(|| {
        if !glyph::classify(cp) {
            return 0;
        }
        let mut n = 0;
        let mut push = |value: Path| {
            if n < cap && !out.is_null() {
                unsafe { out.add(n).write(value) }
            }
            n += 1;
        };
        for primitive in glyph::geometry(
            cp,
            glyph::Cell {
                w,
                h,
                light: (h / 18).max(1),
            },
        )
        .prims
        {
            match primitive {
                glyph::Prim::Rect {
                    x0,
                    y0,
                    x1,
                    y1,
                    alpha,
                } => push(Path {
                    kind: 0,
                    x: x0 as f32,
                    y: y0 as f32,
                    a: (x1 - x0) as f32,
                    b: (y1 - y0) as f32,
                    c: f32::from(alpha),
                    d: 0.,
                }),
                glyph::Prim::Fill(ops) => {
                    for op in ops {
                        use glyph::Op::*;
                        push(match op {
                            Move(x, y) => Path {
                                kind: 1,
                                x,
                                y,
                                ..Default::default()
                            },
                            Line(x, y) => Path {
                                kind: 2,
                                x,
                                y,
                                ..Default::default()
                            },
                            Cubic(x, y, a, b, c, d) => Path {
                                kind: 3,
                                x,
                                y,
                                a,
                                b,
                                c,
                                d,
                            },
                            Close => Path {
                                kind: 4,
                                ..Default::default()
                            },
                        })
                    }
                }
            }
        }
        n
    })
    .unwrap_or(0)
}

#[cfg(test)]
pub(super) fn test_null(app: *mut App) {
    let mut out = std::mem::MaybeUninit::<Screen>::uninit();
    unsafe {
        assert!(moke_frame(app, ptr::null_mut()).is_null());
        assert!(moke_frame(ptr::null_mut(), out.as_mut_ptr()).is_null());
        moke_release(ptr::null_mut());
    }
}
