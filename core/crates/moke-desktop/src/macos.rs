// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The caller owns one UI-thread handle. All slices are borrowed for the
//! call, except the image, whose storage lives until moke_release.
mod frame;
mod picture;
use crate::{
    protocol::*,
    unix::{
        crash::{Architecture, Build},
        host::{Focus, Host, Profile},
    },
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
const MAC_ABI: u32 = 15;
const FILE_EVENT: i32 = 3;
#[repr(C)]
#[derive(Default)]
struct BuildInfo {
    code: u64,
    version: [u16; 4],
    os: [u16; 3],
}

static ACTIVE: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_create(
    abi: u32,
    wake: Option<extern "C" fn(usize)>,
    context: usize,
    locale: *const c_char,
    home: *const c_char,
    directory: *const c_char,
    unlock: Option<extern "C" fn(u8, *mut u8) -> i32>,
    test_key: *const u8,
    info: BuildInfo,
) -> *mut App {
    let Some(wake) = wake else {
        return ptr::null_mut();
    };
    if abi != MAC_ABI || locale.is_null() || ACTIVE.swap(true, Ordering::AcqRel) {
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
        if directory.is_null() {
            return None;
        }
        let path = PathBuf::from(unsafe { CStr::from_ptr(directory) }.to_str().ok()?);
        if !path.is_absolute() {
            return None;
        }
        let test = if test_key.is_null() {
            if isolated.is_some() || unlock.is_none() {
                return None;
            }
            None
        } else {
            if !cfg!(debug_assertions) || isolated.is_none() || unlock.is_some() {
                return None;
            }
            let mut key = zeroize::Zeroizing::new([0u8; 32]);
            key.copy_from_slice(unsafe { slice::from_raw_parts(test_key, 32) });
            Some(key)
        };
        let profile = Profile {
            settings: path.join("settings"),
            crashes: path.join("crashes"),
            build: (info.code != 0).then_some(Build {
                version: info.version,
                version_code: info.code,
                os: info.os,
                arch: Architecture::Arm64,
                debug: cfg!(debug_assertions),
            }),
        };
        Host::with_data(
            Signal(wake, context),
            locale,
            isolated,
            Some(profile),
            move || {
                let key = test.clone();
                crate::unix::storage::Storage::with_key(&path, move |create| {
                    if let Some(key) = &key {
                        return Ok(key.clone());
                    }
                    let mut key = zeroize::Zeroizing::new([0u8; 32]);
                    let unlock = unlock.ok_or(std::io::ErrorKind::PermissionDenied)?;
                    if unlock(u8::from(create), key.as_mut_ptr()) != 0 {
                        return Err(std::io::ErrorKind::PermissionDenied.into());
                    }
                    Ok(key)
                })
                .ok()
                .map(|s| crate::unix::storage::ProfileData::Saved(std::sync::Arc::new(s)))
            },
        )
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

// A nullable C pointer must never enter an exported function as a Rust
// reference. The caller owns the live handle and serializes UI calls.
fn enter(app: *const App, call: impl FnOnce(&App) -> i32) -> i32 {
    guard(|| match unsafe { app.as_ref() } {
        Some(app) => call(app),
        None => INVALID,
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_command(app: *const App, id: u64, bytes: *const u8, len: usize) -> i32 {
    enter(app, |app| {
        if bytes.is_null() {
            return INVALID;
        }
        if len > crate::protocol::COMMAND_LIMIT {
            return app.oversized(id);
        }
        app.command(id, unsafe { slice::from_raw_parts(bytes, len) })
    })
}
#[unsafe(no_mangle)]
extern "C" fn moke_composing(app: *const App, f: Focus, active: u8) -> i32 {
    enter(app, |h| h.composing(f, active != 0))
}

#[unsafe(no_mangle)]
extern "C" fn moke_activity(
    app: *const App,
    window: u64,
    sequence: u64,
    covered: u8,
    read: extern "C" fn() -> u64,
) -> i32 {
    enter(app, |h| {
        h.sample_changes(read);
        h.activity(window, sequence, covered != 0);
        OK
    })
}
#[unsafe(no_mangle)]
extern "C" fn moke_cancel(app: *const App, id: u64) -> i32 {
    enter(app, |h| h.cancel(id))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_poll(app: *const App, buf: *mut u8, cap: usize, len: *mut usize) -> i32 {
    enter(app, |h| {
        if len.is_null() || (cap != 0 && buf.is_null()) || cap > isize::MAX as usize {
            return INVALID;
        }
        let mut n = 0;
        let status = h.poll_tagged(
            if cap == 0 {
                &mut []
            } else {
                unsafe { slice::from_raw_parts_mut(buf, cap) }
            },
            &mut n,
            FILE_EVENT,
        );
        unsafe { len.write(n) };
        status
    })
}
/// Read a panel's immutable preview, or the private path for an external
/// application. Native paths are byte strings without a trailing NUL.
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_file_bytes(
    app: *const App,
    view: u64,
    id: u64,
    copy: u8,
    buf: *mut u8,
    cap: usize,
    len: *mut usize,
    is_path: *mut u8,
) -> i32 {
    enter(app, |h| {
        if is_path.is_null()
            || len.is_null()
            || (buf.is_null() && cap != 0)
            || cap > isize::MAX as usize
            || copy > 1
        {
            return INVALID;
        }
        let Some((data, path)) = h.file_bytes(view, id, copy != 0) else {
            // SAFETY: the caller supplies a writable length.
            unsafe {
                len.write(0);
            }
            return EMPTY;
        };
        // SAFETY: data belongs to the shared panel through the copy.
        unsafe {
            len.write(data.len());
            is_path.write(u8::from(path));
        }
        if cap < data.len() {
            return MORE;
        }
        if !data.is_empty() {
            // SAFETY: the caller supplies cap writable bytes.
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr(), buf, data.len());
            }
        }
        OK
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
extern "C" fn moke_appearance(app: *const App, dark: u8, high: u8) -> i32 {
    enter(app, |h| h.appearance(dark != 0, high != 0))
}

#[unsafe(no_mangle)]
extern "C" fn moke_cursor_shape(visible: u8, shape: u8, keyboard_focus: u8) -> u8 {
    crate::session::cursor_shape(visible != 0, shape, keyboard_focus != 0)
        .map_or(0, |s| s.saturating_add(1))
}

/// Whether a notice belongs at the bottom of its pane, see `notice::below`. The rows are those of
/// the picture on show, and `was` is less than zero for a notice that was not shown yet.
#[unsafe(no_mangle)]
extern "C" fn moke_below(
    cursor: i32,
    last: i32,
    height: i32,
    top: i32,
    cell: i32,
    reach: i32,
    was: i32,
    prefer_bottom: u8,
) -> u8 {
    use crate::notice::{Rows, Watched, below};
    let row = |row: i32| u16::try_from(row).ok();
    let watched = Watched {
        cursor: row(cursor),
        last: row(last),
    };
    let rows = Rows { height, top, cell };
    below(
        watched,
        rows,
        reach,
        (was >= 0).then_some(was == 1),
        prefer_bottom != 0,
    )
    .into()
}

/// Whether a failure is worth telling, see `notice::route`: 0 nowhere, 1 in place, 2 over the page.
/// Takes no host and runs on any thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_notice(place: *const c_char, code: *const c_char, attached: u8) -> u8 {
    use crate::notice::{Route, route};
    let read = |text: *const c_char| match text.is_null() {
        true => "",
        false => unsafe { CStr::from_ptr(text) }.to_str().unwrap_or("unknown"),
    };
    match route(read(place), read(code), attached != 0) {
        Route::Silent => 0,
        Route::InPlace => 1,
        Route::Float => 2,
    }
}

/// The second line of a row. Takes no host and runs on any thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_detail(
    row: *const u8,
    len: usize,
    elapsed: u64,
    chinese: i32,
    out: *mut u16,
    units: usize,
) -> usize {
    catch_unwind(AssertUnwindSafe(|| {
        if row.is_null() || out.is_null() {
            return 0;
        }
        let (row, out) = unsafe {
            (
                slice::from_raw_parts(row, len),
                slice::from_raw_parts_mut(out, units),
            )
        };
        crate::session::status::copy_detail(row, elapsed, chinese != 0, out)
    }))
    .unwrap_or(0)
}

/// What closing sessions ends, see `session::closing`. Takes no host and runs on any thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_close_note(
    question: *const u8,
    len: usize,
    chinese: i32,
    out: *mut u16,
    units: usize,
) -> usize {
    catch_unwind(AssertUnwindSafe(|| {
        if question.is_null() || out.is_null() {
            return 0;
        }
        let (question, out) = unsafe {
            (
                slice::from_raw_parts(question, len),
                slice::from_raw_parts_mut(out, units),
            )
        };
        crate::session::closing::copy_note(question, chinese != 0, out)
    }))
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_layout(
    question: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
    size: *mut usize,
) -> i32 {
    unsafe {
        crate::protocol::json_answer(question, len, out, capacity, size, |q| {
            Some(crate::layout::query(q))
        })
    }
}

/// The session to show when one goes, see `session::list`. Takes no host and runs on any thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_neighbor(list: *const u8, len: usize, gone: u64) -> u64 {
    catch_unwind(|| {
        if list.is_null() {
            return 0;
        }
        crate::session::list::neighbor_in(unsafe { slice::from_raw_parts(list, len) }, gone)
    })
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
extern "C" fn moke_surface(app: *const App, focus: Focus, g: Grid) -> i32 {
    enter(app, |h| {
        h.surface(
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
extern "C" fn moke_withdraw(app: *const App, focus: Focus) -> i32 {
    enter(app, |h| h.withdraw(focus))
}
#[unsafe(no_mangle)]
extern "C" fn moke_current(app: *const App, focus: Focus) -> i32 {
    enter(app, |h| h.current(focus))
}
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_text(
    app: *const App,
    focus: Focus,
    bytes: *const u8,
    len: usize,
    paste: u8,
) -> i32 {
    enter(app, |h| {
        if bytes.is_null() || len > 1024 * 1024 {
            return INVALID;
        }
        match std::str::from_utf8(unsafe { slice::from_raw_parts(bytes, len) }) {
            Ok(text) => h.text(focus, text, paste != 0),
            Err(_) => INVALID,
        }
    })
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
        49 if modifiers & 4 != 0 => "SPACE",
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

#[repr(C)]
struct PointerEvent {
    col: i32,
    row: i32,
    lines: i32,
    action: u8,
    button: u8,
    clicks: u8,
    modifiers: u8,
}

#[unsafe(no_mangle)]
extern "C" fn moke_pointer(app: *const App, focus: Focus, serial: u64, event: PointerEvent) -> i32 {
    use crate::unix::host::{Pointer, PointerAction::*};
    enter(app, |h| {
        let action = match event.action {
            0 => Down,
            1 => Move,
            2 => Up,
            3 => Wheel,
            4 => Lost,
            5 => Smooth,
            6 => Hover,
            _ => return INVALID,
        };
        h.pointer(
            focus,
            serial,
            Pointer {
                action,
                col: event.col,
                row: event.row,
                lines: event.lines,
                button: event.button,
                clicks: event.clicks,
                modifiers: event.modifiers,
            },
        )
    })
}

#[unsafe(no_mangle)]
extern "C" fn moke_key(
    app: *const App,
    focus: Focus,
    code: u16,
    scalar: u32,
    modifiers: u8,
) -> i32 {
    enter(app, |h| {
        key(code, scalar, modifiers).map_or(PASS, |k| h.key(focus, k))
    })
}
#[unsafe(no_mangle)]
extern "C" fn moke_presented(app: *const App, binding: u64, serial: u64) {
    let _ = enter(app, |h| {
        h.presented(binding, serial);
        OK
    });
}
#[unsafe(no_mangle)]
extern "C" fn moke_session_ending(app: *const App, ending: u8) {
    let _ = enter(app, |h| {
        h.session_ending(ending != 0);
        OK
    });
}
#[unsafe(no_mangle)]
extern "C" fn moke_shutdown(app: *const App) {
    let _ = enter(app, |h| {
        h.shutdown();
        OK
    });
}

unsafe fn release(app: *mut App, abandoned: bool) -> i32 {
    guard(|| {
        if app.is_null() {
            return INVALID;
        }
        if !abandoned && !unsafe { &*app }.drained() {
            return BUSY;
        }
        // Host::drop revokes admission and joins the worker. No signal can
        // reference the caller's context after this returns.
        drop(unsafe { Box::from_raw(app) });
        ACTIVE.store(false, Ordering::Release);
        OK
    })
}
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_destroy(app: *mut App) -> i32 {
    unsafe { release(app, false) }
}
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_abandon(app: *mut App) -> i32 {
    unsafe { release(app, true) }
}

/// Return the replacement port when switching between Telnet and SSH/mosh,
/// or zero to keep the field as entered.
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_switched_port(
    port: *const u8,
    len: usize,
    was_telnet: i32,
    telnet: i32,
) -> i32 {
    guard(|| {
        if port.is_null() || len > 16 {
            return 0;
        }
        let Ok(text) = std::str::from_utf8(unsafe { slice::from_raw_parts(port, len) }) else {
            return 0;
        };
        moke_domain::switched_host_port(text, was_telnet != 0, telnet != 0).map_or(0, i32::from)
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

#[test]
fn nullable_c_inputs_and_abandonment_do_not_strand_the_host() {
    extern "C" fn signal(_: usize) {}
    extern "C" fn denied(_: u8, _: *mut u8) -> i32 {
        -1
    }
    let null = ptr::null_mut();
    let f = Focus::default();
    unsafe {
        assert!(
            moke_create(
                MAC_ABI,
                None,
                0,
                c"en".as_ptr(),
                ptr::null(),
                c"/unused".as_ptr(),
                Some(denied),
                ptr::null(),
                BuildInfo::default(),
            )
            .is_null()
        );
        assert!(
            moke_create(
                MAC_ABI,
                Some(signal),
                0,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                None,
                ptr::null(),
                BuildInfo::default(),
            )
            .is_null()
        );
        assert_eq!(moke_destroy(null), INVALID);
        assert_eq!(moke_abandon(null), INVALID);
        assert_eq!(moke_switched_port(ptr::null(), 2, 0, 1), 0);
        assert_eq!(moke_switched_port(b"22".as_ptr(), 2, 0, 1), 23);
        assert_eq!(moke_switched_port(b"23".as_ptr(), 2, 1, 0), 22);
        assert_eq!(moke_switched_port(b"2200".as_ptr(), 4, 0, 1), 0);
        assert_eq!(moke_switched_port(b"\xff\xfe".as_ptr(), 2, 0, 1), 0);
        assert_eq!(moke_cancel(null, 1), INVALID);
        assert_eq!(moke_appearance(null, 0, 0), INVALID);
        assert_eq!(moke_command(null, 1, b"x".as_ptr(), 1), INVALID);
        assert_eq!(moke_text(null, f, b"x".as_ptr(), 1, 0), INVALID);
        assert_eq!(moke_key(null, f, 0, 0, 0), INVALID);
        assert_eq!(
            moke_surface(
                null,
                f,
                Grid {
                    cols: 80,
                    rows: 24,
                    width: 8,
                    height: 18
                }
            ),
            INVALID
        );
        assert_eq!(moke_withdraw(null, f), INVALID);
        assert_eq!(moke_current(null, f), INVALID);
        assert_eq!(moke_poll(null, ptr::null_mut(), 0, &mut 0), INVALID);
        moke_shutdown(null);
        moke_presented(null, 0, 0);
        frame::test_null(null);
        for _ in 0..2 {
            let app = moke_create(
                MAC_ABI,
                Some(signal),
                0,
                c"en".as_ptr(),
                ptr::null(),
                c"/unused".as_ptr(),
                Some(denied),
                ptr::null(),
                BuildInfo::default(),
            );
            assert!(!app.is_null());
            assert_eq!(moke_destroy(app), BUSY);
            assert_eq!(moke_command(app, 1, ptr::null(), 1), INVALID);
            assert_eq!(moke_text(app, f, ptr::null(), 1, 0), INVALID);
            assert_eq!(moke_poll(app, ptr::null_mut(), 1, &mut 0), INVALID);
            assert_eq!(moke_poll(app, ptr::null_mut(), 0, ptr::null_mut()), INVALID);
            frame::test_null(app);
            assert_eq!(moke_abandon(app), OK);
        }
    }
}

#[test]
fn layout_members_need_no_window_or_measurements() {
    let question = br#"{"ask":"members","tabs":[{"root":{"pane":17},"zoom":null}]}"#;
    let mut n = 0;
    // SAFETY: the first call asks for the required size, the second owns that many bytes.
    unsafe {
        assert_eq!(
            moke_layout(
                question.as_ptr(),
                question.len(),
                ptr::null_mut(),
                0,
                &mut n
            ),
            MORE
        );
        let mut out = vec![0; n];
        assert_eq!(
            moke_layout(
                question.as_ptr(),
                question.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut n
            ),
            OK
        );
        let reply: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(reply["tabs"][0]["views"][0], 17);
        assert_eq!(
            moke_layout(ptr::null(), 0, ptr::null_mut(), 0, &mut n),
            INVALID
        );
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_backup_bytes(
    app: *const App,
    request: u64,
    part: u32,
    out: *mut u8,
    cap: usize,
    size: *mut usize,
) -> i32 {
    // SAFETY: the native caller owns the buffers for the duration of this call.
    enter(app, |h| unsafe {
        h.backup_http().copy(request, part, out, cap, size)
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_backup_reply(
    app: *const App,
    request: u64,
    meta: *const u8,
    len: usize,
    body: *const u8,
    bytes: usize,
) -> i32 {
    // SAFETY: the native caller owns the buffers for the duration of this call.
    enter(app, |h| unsafe {
        h.backup_http().receive(request, meta, len, body, bytes)
    })
}
