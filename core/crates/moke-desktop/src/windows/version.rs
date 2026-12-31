// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::wide;
use std::{path::Path, ptr::null_mut};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

/// Read the product version resource without launching or loading the program.
/// A numeric file version alone does not distinguish a preview.
pub(super) fn product_version(path: &Path) -> Option<String> {
    let name = wide(path.as_os_str());
    // SAFETY: query the byte count before passing the initialized buffer.
    let size = unsafe { GetFileVersionInfoSizeW(name.as_ptr(), null_mut()) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let mut resource = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: name is terminated and the buffer holds at least size bytes.
    if unsafe { GetFileVersionInfoW(name.as_ptr(), 0, size, resource.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |key: &str, unit: usize| {
        let mut ptr = null_mut();
        let mut len = 0;
        // SAFETY: returned data borrows the resource. Translation length is
        // in bytes, string lengths are in code units. Check both ranges.
        unsafe {
            let base = resource.as_ptr().cast();
            if VerQueryValueW(base, wide(key.as_ref()).as_ptr(), &mut ptr, &mut len) == 0 {
                return None;
            }
            let offset = (ptr as usize).checked_sub(base as usize)?;
            let bytes = (len as usize).checked_mul(unit)?;
            if offset.checked_add(bytes)? > resource.len() * 4 || bytes % 2 != 0 {
                return None;
            }
            let data = std::slice::from_raw_parts(base.cast::<u8>().add(offset), bytes);
            Some(
                data.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| u16::from_le_bytes([p[0], p[1]]))
                    .collect::<Vec<_>>(),
            )
        }
    };
    let languages = query(r"\VarFileInfo\Translation", 1)?;
    for pair in languages.as_chunks::<2>().0 {
        let key = format!(
            r"\StringFileInfo\{:04x}{:04x}\ProductVersion",
            pair[0], pair[1]
        );
        if let Some(text) = query(&key, 2) {
            return String::from_utf16(text.strip_suffix(&[0]).unwrap_or(&text)).ok();
        }
    }
    None
}
