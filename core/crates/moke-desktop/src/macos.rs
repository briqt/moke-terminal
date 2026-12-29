// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! The caller owns one UI-thread handle. All slices are borrowed for the
//! call, except the image, whose storage lives until moke_release.
mod frame;
use crate::{
    protocol::*,
    unix::host::{Focus, Host},
};
use moke_vt::{Size, engine::VtInput};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    ffi::{CStr, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    ptr, slice,
};

struct Signal(extern "C" fn(usize), usize);
impl Wake for Signal {
    fn signal(&self) {
        (self.0)(self.1)
    }
}
type App = Host<Signal>;
static ACTIVE: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_create(
    abi: u32,
    wake: extern "C" fn(usize),
    context: usize,
    locale: *const c_char,
    home: *const c_char,
) -> *mut App {
    if abi != ABI || locale.is_null() || ACTIVE.swap(true, Ordering::AcqRel) {
        return ptr::null_mut();
    }
    let app = catch_unwind(|| {
        let locale = unsafe { CStr::from_ptr(locale) }.to_str().ok()?.to_owned();
        let isolated = if home.is_null() {
            None
        } else {
            let path = PathBuf::from(unsafe { CStr::from_ptr(home) }.to_str().ok()?);
            if !path.is_absolute() {
                return None;
            }
            Some(path)
        };
        Host::new(Signal(wake, context), locale, isolated)
            .ok()
            .map(|h| Box::into_raw(Box::new(h)))
    });
    if let Ok(Some(h)) = app {
        h
    } else {
        ACTIVE.store(false, Ordering::Release);
        ptr::null_mut()
    }
}

fn guard(call: impl FnOnce() -> i32) -> i32 {
    catch_unwind(AssertUnwindSafe(call)).unwrap_or(PANIC)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_command(app: &App, id: u64, bytes: *const u8, len: usize) -> i32 {
    if bytes.is_null() || len > 1024 * 1024 {
        return INVALID;
    }
    guard(|| app.command(id, unsafe { slice::from_raw_parts(bytes, len) }))
}
#[unsafe(no_mangle)]
extern "C" fn moke_cancel(app: &App, id: u64) -> i32 {
    guard(|| app.cancel(id))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_poll(app: &App, buf: *mut u8, cap: usize, len: &mut usize) -> i32 {
    if (cap != 0 && buf.is_null()) || cap > isize::MAX as usize {
        return INVALID;
    }
    guard(|| {
        app.poll(
            if cap == 0 {
                &mut []
            } else {
                unsafe { slice::from_raw_parts_mut(buf, cap) }
            },
            len,
        )
    })
}
#[repr(C)]
struct Grid {
    cols: u16,
    rows: u16,
    width: u16,
    height: u16,
}
#[unsafe(no_mangle)]
extern "C" fn moke_surface(app: &App, focus: Focus, g: Grid) -> i32 {
    guard(|| {
        app.surface(
            focus,
            Size {
                cols: g.cols,
                rows: g.rows,
                cell_width: g.width,
                cell_height: g.height,
            },
        )
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_text(
    app: &App,
    focus: Focus,
    bytes: *const u8,
    len: usize,
    paste: u8,
) -> i32 {
    if bytes.is_null() || len > 1024 * 1024 {
        return INVALID;
    }
    guard(
        || match std::str::from_utf8(unsafe { slice::from_raw_parts(bytes, len) }) {
            Ok(text) => app.text(focus, text, paste != 0),
            Err(_) => INVALID,
        },
    )
}

fn key(code: u16, scalar: u32, modifiers: u8) -> Option<VtInput> {
    let character = |scalar, modifiers| VtInput::Character {
        scalar,
        physical: true,
        modifiers,
    };
    let name = match code {
        36 | 76 if modifiers == 2 => return Some(character(10, 0)),
        36 | 76 => "ENTER",
        48 => "TAB",
        51 => "DEL",
        53 => "ESCAPE",
        115 => "MOVE_HOME",
        116 => "PAGE_UP",
        117 => "FORWARD_DEL",
        119 => "MOVE_END",
        121 => "PAGE_DOWN",
        123 | 124 if modifiers == 8 => {
            return Some(character(if code == 123 { 98 } else { 102 }, 8));
        }
        123 => "DPAD_LEFT",
        124 => "DPAD_RIGHT",
        125 => "DPAD_DOWN",
        126 => "DPAD_UP",
        122 => "F1",
        120 => "F2",
        99 => "F3",
        118 => "F4",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        100 => "F8",
        101 => "F9",
        109 => "F10",
        103 => "F11",
        111 => "F12",
        _ if modifiers & 4 != 0 => {
            // Physical letter shortcuts also work under non-Latin layouts.
            let letter = match code {
                0..=9 => b"asdfhgzxcv"[code as usize],
                11..=17 => b"bqweryt"[code as usize - 11],
                31 => b'o',
                32 => b'u',
                34 => b'i',
                35 => b'p',
                37 => b'l',
                38 => b'j',
                40 => b'k',
                45 => b'n',
                46 => b'm',
                _ => return Some(character(scalar, modifiers)),
            };
            return Some(character(u32::from(letter), modifiers));
        }
        _ => return None,
    };
    Some(VtInput::Physical {
        key: name.into(),
        modifiers,
    })
}

#[unsafe(no_mangle)]
extern "C" fn moke_key(app: &App, focus: Focus, code: u16, scalar: u32, modifiers: u8) -> i32 {
    guard(|| key(code, scalar, modifiers).map_or(PASS, |k| app.key(focus, k)))
}
#[unsafe(no_mangle)]
extern "C" fn moke_presented(app: &App, binding: u64, serial: u64) {
    let _ = guard(|| {
        app.presented(binding, serial);
        OK
    });
}
#[unsafe(no_mangle)]
extern "C" fn moke_shutdown(app: &App) {
    app.shutdown();
}
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_destroy(app: *mut App) -> i32 {
    guard(|| {
        if app.is_null() || !unsafe { &*app }.drained() {
            return BUSY;
        }
        drop(unsafe { Box::from_raw(app) });
        ACTIVE.store(false, Ordering::Release);
        OK
    })
}

#[test]
fn control_letters_use_keyboard_positions_even_with_another_layout() {
    for (code, letter) in [
        (8, 'c'),
        (16, 'y'),
        (17, 't'),
        (31, 'o'),
        (37, 'l'),
        (45, 'n'),
        (46, 'm'),
    ] {
        assert_eq!(
            key(code, '中' as u32, 4),
            Some(VtInput::Character {
                scalar: letter as u32,
                physical: true,
                modifiers: 4
            })
        );
    }
}
