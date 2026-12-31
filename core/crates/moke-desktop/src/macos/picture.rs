// Copyright (C) 2026 郑州墨客智能科技有限公司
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
    read: u64,
    token: usize,
    encode: extern "C" fn(usize, *mut *const u8) -> isize,
    release: extern "C" fn(usize),
) -> i32 {
    let source = Source {
        token,
        encode,
        release,
    };
    enter(app, |h| {
        if read == 0 {
            return h.picture(focus, move || source.png());
        }
        h.finish_read(
            read,
            Ok(crate::unix::host::ClipboardData::Picture(Box::new(
                move || source.png(),
            ))),
        );
        OK
    })
}

#[unsafe(no_mangle)]
extern "C" fn moke_image_pixels() -> usize {
    crate::paste::MAX_PIXELS
}

#[unsafe(no_mangle)]
extern "C" fn moke_begin_read(app: *const App, focus: Focus, id: u64) -> i32 {
    enter(app, |h| h.begin_read(focus, id))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_finish_read(
    app: *const App,
    id: u64,
    kind: u8,
    bytes: *const u8,
    len: usize,
) -> i32 {
    use crate::unix::host::ClipboardData;
    enter(app, |h| {
        let result = if len > 1024 * 1024 {
            Err("paste.too_large")
        } else if kind == 0 {
            Err("no_text")
        } else if bytes.is_null() || len == 0 {
            Err("paste.clipboard")
        } else {
            // SAFETY: valid for the synchronous call, copied before return.
            let bytes = unsafe { slice::from_raw_parts(bytes, len) };
            match kind {
                1 => std::str::from_utf8(bytes)
                    .map(|s| ClipboardData::Text(s.to_owned().into()))
                    .map_err(|_| "paste.clipboard"),
                2 => serde_json::from_slice(bytes)
                    .map(ClipboardData::Files)
                    .map_err(|_| "drop.clipboard"),
                _ => Err("paste.clipboard"),
            }
        };
        h.finish_read(id, result);
        OK
    })
}
