// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

struct Source {
    token: usize,
    encode: extern "C" fn(usize, *mut *const u8) -> isize,
    release: extern "C" fn(usize),
}

impl Source {
    fn png(&self) -> Result<Vec<u8>, &'static str> {
        let mut bytes = std::ptr::null();
        let size = (self.encode)(self.token, &mut bytes);
        if size == -1 {
            return Err("paste.megapixels");
        }
        if bytes.is_null() || size <= 0 {
            return Err("paste.clipboard");
        }
        let size = size as usize;
        let mut data = Vec::new();
        data.try_reserve_exact(size)
            .map_err(|_| "paste.too_large")?;
        // SAFETY: the source owns the complete encoded buffer until release.
        data.extend_from_slice(unsafe { slice::from_raw_parts(bytes, size) });
        Ok(data)
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        (self.release)(self.token);
    }
}

#[unsafe(no_mangle)]
extern "C" fn moke_picture(
    app: *const App,
    focus: Focus,
    token: usize,
    encode: extern "C" fn(usize, *mut *const u8) -> isize,
    release: extern "C" fn(usize),
) -> i32 {
    let source = Source {
        token,
        encode,
        release,
    };
    enter(app, |h| h.picture(focus, move || source.png()))
}
