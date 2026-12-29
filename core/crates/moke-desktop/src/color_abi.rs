// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{
    colors::{self, Contrast},
    protocol::{INVALID, OK, PANIC},
};
use std::{
    ffi::{CStr, CString, c_char},
    panic::catch_unwind,
    ptr,
    sync::LazyLock,
};

#[unsafe(no_mangle)]
extern "C" fn moke_schemes() -> *const c_char {
    static JSON: LazyLock<CString> =
        LazyLock::new(|| CString::new(serde_json::to_vec(colors::schemes()).unwrap()).unwrap());
    catch_unwind(|| JSON.as_ptr()).unwrap_or(ptr::null())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_palette(id: *const c_char, tone: *const c_char, out: *mut u32) -> i32 {
    if id.is_null() || tone.is_null() || out.is_null() {
        return INVALID;
    }
    catch_unwind(|| {
        // The caller borrows both UTF-8 strings and supplies 18 writable slots.
        let (Ok(id), Ok(tone)) =
            (unsafe { (CStr::from_ptr(id).to_str(), CStr::from_ptr(tone).to_str()) })
        else {
            return INVALID;
        };
        let colors = colors::palette(id, tone);
        unsafe {
            ptr::copy_nonoverlapping(colors.ansi.as_ptr(), out, 16);
            out.add(16).write(colors.fg);
            out.add(17).write(colors.bg);
        }
        OK
    })
    .unwrap_or(PANIC)
}

#[unsafe(no_mangle)]
extern "C" fn moke_resolve_contrast(setting: u32, system_high: u32) -> u32 {
    let setting = match setting {
        1 => Contrast::Standard,
        2 => Contrast::High,
        _ => Contrast::System,
    };
    colors::resolve(setting, system_high != 0).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_colors_match_the_domain() {
        let json = unsafe { CStr::from_ptr(moke_schemes()) };
        assert_eq!(
            json.to_bytes(),
            serde_json::to_vec(colors::schemes()).unwrap()
        );
        let mut dst = [0; 19];
        assert_eq!(
            unsafe { moke_palette(c"alucard".as_ptr(), c"".as_ptr(), dst.as_mut_ptr()) },
            OK
        );
        let p = colors::palette("alucard", "");
        assert_eq!(dst[..16], p.ansi);
        assert_eq!(dst[16..], [p.fg, p.bg, 0]);
        assert_eq!(
            unsafe { moke_palette(ptr::null(), c"".as_ptr(), dst.as_mut_ptr()) },
            INVALID
        );
        assert_eq!(moke_resolve_contrast(0, 1), 1);
        assert_eq!(moke_resolve_contrast(1, 1), 0);
        assert_eq!(moke_resolve_contrast(2, 0), 1);
    }
}
