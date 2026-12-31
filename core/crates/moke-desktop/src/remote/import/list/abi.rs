// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::ImportList;
use std::{
    ffi::{CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
};

#[derive(Default)]
struct List {
    choices: ImportList,
    result: CString,
}

#[unsafe(no_mangle)]
extern "C" fn moke_import_list() -> *mut List {
    Box::into_raw(Box::default())
}

// One panel owns the handle. Calls on it are serialized. A result lives
// until the next edit or until the panel releases the handle.
#[unsafe(no_mangle)]
unsafe extern "C" fn moke_import_edit(
    list: *mut List,
    data: *const u8,
    len: usize,
) -> *const c_char {
    if list.is_null() || data.is_null() {
        return ptr::null();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let list = unsafe { &mut *list };
        let edit = serde_json::from_slice(unsafe { slice::from_raw_parts(data, len) }).ok()?;
        let result = list.choices.edit(&edit)?;
        list.result = CString::new(serde_json::to_vec(&result).ok()?).ok()?;
        Some(list.result.as_ptr())
    }))
    .ok()
    .flatten()
    .unwrap_or(ptr::null())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn moke_import_release(list: *mut List) {
    if !list.is_null() {
        drop(unsafe { Box::from_raw(list) });
    }
}
