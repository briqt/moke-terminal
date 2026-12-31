// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Register bundled fallback fonts with this process only.
use std::{
    ffi::{CString, c_void},
    path::Path,
};

#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcConfigGetCurrent() -> *mut c_void;
    fn FcConfigAppFontAddFile(config: *mut c_void, file: *const u8) -> i32;
}

pub fn register() {
    #[cfg(not(test))]
    let directory = Path::new("/usr/share/moke-terminal/fonts");
    #[cfg(test)]
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/src/main/res/font");
    // SAFETY: called on the main thread before GTK initializes its font map.
    // The configuration is borrowed. Fontconfig reads each path during the call.
    let config = unsafe { FcConfigGetCurrent() };
    if config.is_null() {
        return;
    }
    for file in ["symbols_nerd_font.ttf", "noto_sans_symbols2.ttf"] {
        let path = directory.join(file);
        let Ok(path) = CString::new(path.as_os_str().as_encoded_bytes()) else {
            continue;
        };
        // SAFETY: config is the live configuration and the path is NUL-terminated.
        unsafe {
            FcConfigAppFontAddFile(config, path.as_ptr().cast());
        }
    }
}
