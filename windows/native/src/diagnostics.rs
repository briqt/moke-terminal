// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Installed once for the lifetime of the process, independently of Host.
//! The faulting thread never opens a file, serializes, or takes a store lock.
use crate::{ABI, BUSY, FAILED, INVALID, OK, VERSION, guard, preferences::test_home};
use moke_desktop::windows::crash::{
    Architecture, Build, Capture, Fault, MAX_FRAMES, ManagedClass, source_key,
};
use moke_desktop::windows::storage::Storage;
use std::{
    ffi::c_void,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*},
    },
};

// Only the first member of EXCEPTION_POINTERS and the first DWORD of
// EXCEPTION_RECORD are needed. Do not inspect addresses, registers or memory.
type Filter = unsafe extern "system" fn(*const *const u32) -> i32;
unsafe extern "system" {
    fn SetUnhandledExceptionFilter(filter: Option<Filter>) -> Option<Filter>;
    fn CreateEventW(
        attributes: *const c_void,
        manual: i32,
        initial: i32,
        name: *const u16,
    ) -> *mut c_void;
    fn SetEvent(event: *mut c_void) -> i32;
    fn ResetEvent(event: *mut c_void) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
}

fn event(manual: bool) -> Option<OwnedHandle> {
    // SAFETY: unnamed event, owned until process exit.
    let raw = unsafe { CreateEventW(ptr::null(), manual.into(), 0, ptr::null()) };
    (!raw.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(raw) })
}

const NATIVE: u32 = 0;
const PANIC: u32 = 1;
const MANAGED: u32 = 2;
static PREVIOUS: OnceLock<Option<Filter>> = OnceLock::new();
static WRITER: OnceLock<Writer> = OnceLock::new();

struct Writer {
    ready: OwnedHandle,
    done: OwnedHandle,
    busy: AtomicBool,
    kind: AtomicU32,
    code: AtomicU32,
    source: AtomicU64,
    offsets: [AtomicU32; MAX_FRAMES],
}

fn signal(kind: u32, code: u32, source: u64, frames: &[u32]) {
    let Some(w) = WRITER.get() else { return };
    if w.busy.swap(true, AcqRel) {
        // A second fatal callback must not tear down the process under the
        // writer. A recursive panic on the writer itself must never wait.
        if kind != PANIC {
            unsafe {
                WaitForSingleObject(w.done.as_raw_handle(), 3000);
            }
        }
        return;
    }
    unsafe {
        ResetEvent(w.done.as_raw_handle());
    }
    w.code.store(code, Relaxed);
    w.source.store(source, Relaxed);
    for (slot, value) in w.offsets.iter().zip(frames) {
        slot.store(*value, Relaxed);
    }
    w.kind.store(kind, Release);
    // SAFETY: both events live in static storage. On timeout leave the
    // channel closed so that a late completion cannot acknowledge a new fault.
    unsafe {
        if SetEvent(w.ready.as_raw_handle()) != 0
            && WaitForSingleObject(w.done.as_raw_handle(), 3000) == 0
            && kind == PANIC
        {
            w.busy.store(false, Release);
        }
    }
}

unsafe extern "system" fn unhandled(info: *const *const u32) -> i32 {
    // SAFETY: Windows supplies the exception record for this call only.
    if let Some(code) = unsafe { info.as_ref().and_then(|p| p.as_ref()) } {
        signal(NATIVE, *code, 0, &[]);
    }
    match PREVIOUS.get() {
        Some(Some(previous)) => unsafe { previous(info) },
        _ => 0, // EXCEPTION_CONTINUE_SEARCH
    }
}

fn write_loop(build: Build) {
    let Some(w) = WRITER.get() else { return };
    // SAFETY: only this worker consumes ready. Process exit closes both events.
    while unsafe { WaitForSingleObject(w.ready.as_raw_handle(), u32::MAX) } == 0 {
        let kind = w.kind.load(Acquire);
        let code = w.code.load(Relaxed);
        let source = w.source.load(Relaxed);
        let fault = match kind {
            NATIVE => Fault::Native { code },
            PANIC => Fault::Panic { source, line: code },
            _ => Fault::Managed {
                code,
                exception: match kind - MANAGED {
                    1 => ManagedClass::OutOfMemoryException,
                    2 => ManagedClass::InvalidOperationException,
                    3 => ManagedClass::NullReferenceException,
                    4 => ManagedClass::IndexOutOfRangeException,
                    5 => ManagedClass::ArgumentException,
                    6 => ManagedClass::IOException,
                    _ => ManagedClass::Exception,
                },
                offsets: w
                    .offsets
                    .iter()
                    .take(source as usize)
                    .map(|v| v.load(Relaxed))
                    .collect(),
            },
        };
        let storage = match test_home() {
            Some(home) => Storage::open_profile(&home),
            None => Storage::open(),
        };
        if let Ok(store) = storage {
            let _ = store.record_crash(&Capture { build, fault });
        }
        unsafe {
            SetEvent(w.done.as_raw_handle());
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn moke_diagnostics_start(abi: u32, version: u64, os: u64, debug: u32) -> i32 {
    if abi != ABI {
        return VERSION;
    }
    guard(|| {
        let (Some(ready), Some(done)) = (event(false), event(true)) else {
            return FAILED;
        };
        let writer = Writer {
            ready,
            done,
            busy: false.into(),
            kind: 0.into(),
            code: 0.into(),
            source: 0.into(),
            offsets: [const { AtomicU32::new(0) }; MAX_FRAMES],
        };
        if WRITER.set(writer).is_err() {
            return BUSY;
        }
        let build = Build {
            version: [
                (version >> 48) as u16,
                (version >> 32) as u16,
                (version >> 16) as u16,
                version as u16,
            ],
            os: [(os >> 32) as u16, (os >> 16) as u16, os as u16],
            arch: if cfg!(target_arch = "aarch64") {
                Architecture::Arm64
            } else {
                Architecture::X64
            },
            debug: debug != 0,
        };
        if std::thread::Builder::new()
            .name("diagnostics".into())
            .spawn(move || write_loop(build))
            .is_err()
        {
            return FAILED;
        }
        std::panic::set_hook(Box::new(|info| {
            let (line, source) = info
                .location()
                .map(|loc| (loc.line(), source_key(loc.file())))
                .unwrap_or_default();
            signal(PANIC, line, source, &[]);
        }));
        // SAFETY: registration and the native library are process-lifetime.
        let _ = PREVIOUS.set(unsafe { SetUnhandledExceptionFilter(Some(unhandled)) });
        OK
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_managed_failure(
    class: u32,
    code: u32,
    frames: *const u32,
    count: usize,
) -> i32 {
    if class > 6 || count > MAX_FRAMES || (count != 0 && frames.is_null()) {
        return INVALID;
    }
    // SAFETY: caller lends at most MAX_FRAMES relative offsets for this call.
    let frames = if count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(frames, count) }
    };
    signal(MANAGED + class, code, count as u64, frames);
    OK
}

pub fn command(
    store: &Storage,
    op: crate::Op,
    args: &serde_json::Value,
) -> crate::session::Result<serde_json::Value> {
    use crate::Op;
    use serde_json::json;
    match op {
        Op::CrashNotice => Ok(json!({"reportId": store.crash_notice().map_err(|_| "read")?})),
        Op::Crashes => {
            let reports = store
                .crashes()
                .map_err(|_| "read")?
                .into_iter()
                .map(|entry| json!({"id": entry.id, "report": entry.report}))
                .collect::<Vec<_>>();
            Ok(json!({"reports": reports}))
        }
        Op::DeleteCrash => {
            let id = args["reportId"].as_str().ok_or("invalid")?;
            store.delete_crash(id).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => "missing",
                _ => "write",
            })?;
            Ok(json!({}))
        }
        _ => Err("invalid"),
    }
}

/// A snapshot already rendered for the user, independent of any terminal
/// selection. Run off the UI thread even if another process owns the clipboard.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_copy_report(window: usize, bytes: *const u8, len: usize) -> i32 {
    guard(|| {
        if window == 0 || bytes.is_null() || len == 0 || len > moke_domain::crash::MAX_BYTES {
            return INVALID;
        }
        // SAFETY: bytes are borrowed for the duration of this call.
        let text = unsafe { std::slice::from_raw_parts(bytes, len) };
        let Ok(text) = std::str::from_utf8(text) else {
            return INVALID;
        };
        match crate::clipboard::access(window, Some(text.into()), &AtomicBool::new(false), 0) {
            Ok(_) => OK,
            Err("busy") => BUSY,
            _ => FAILED,
        }
    })
}
