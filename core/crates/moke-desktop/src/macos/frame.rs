// Copyright (C) 2026 briqt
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
    reserved: u8,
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
    cols: u16,
    rows: u16,
    x: u16,
    y: u16,
    visible: u8,
    shape: u8,
    cells: *const Cell,
    text: *const u8,
    bytes: usize,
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
        let (cols, rows) = (frame.size.cols, frame.size.rows);
        if rows < 2 || cols < 2 {
            return ptr::null_mut();
        }
        let colors = frame.colors;
        let background = u32::from_be_bytes([255, colors[257][0], colors[257][1], colors[257][2]]);
        let count = usize::from(cols) * usize::from(rows);
        let mut cells = vec![
            Cell {
                background,
                ..Cell::default()
            };
            count
        ];
        let mut text = Vec::with_capacity(count);
        let paint = grid_paint(&frame);
        for (r, row) in frame.rows.iter().enumerate() {
            for cell in &row.cells {
                let i = r * usize::from(cols) + usize::from(cell.col);
                if matches!(cell.width, Width::Tail | Width::Padding) {
                    continue;
                }
                let (foreground, background, flags) = paint(cell.style);
                let columns = if cell.width == Width::Double { 2 } else { 1 };
                cells[i] = Cell {
                    offset: text.len() as u32,
                    length: cell.text.len() as u32,
                    foreground,
                    background,
                    flags,
                    columns,
                    reserved: 0,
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
        let y = frame.cursor.row - frame.first;
        let screen = Screen {
            view: image.view,
            binding: image.binding,
            attempt: image.attempt,
            serial: image.serial,
            background,
            cols,
            rows,
            x: frame.cursor.col,
            y: y.clamp(0, i32::from(rows) - 1) as u16,
            visible: u8::from(frame.visible && (0..i32::from(rows)).contains(&y)),
            shape: frame.shape,
            cells: cells.as_ptr(),
            text: text.as_ptr(),
            bytes: text.len(),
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
