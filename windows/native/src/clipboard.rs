// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

mod files;
use crate::{attachment::Attachment, session::Result};
use moke_desktop::{
    local_shell::PasteShell,
    paste::{Clipboard, Format, preferred},
};
use moke_desktop::remote::InputText;
use windows::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
};
const UNICODE: u32 = 13;

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

use std::{
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

// A delayed-rendering owner can hang inside GetClipboardData. Keep at most
// one such call alive, outside both the event loop and runtime shutdown.
static ACCESS: std::sync::LazyLock<Clipboard> = std::sync::LazyLock::new(Clipboard::default);
pub async fn exchange(
    window: usize,
    text: Option<String>,
    cancel: Arc<AtomicBool>,
    sequence: u32,
    local: Option<PasteShell>,
) -> Result<InputText> {
    start(window, text, cancel, sequence, None, local)?
        .await
        .map_err(|_| "clipboard")?
}

// Program writes are best effort. Do not queue behind a blocked owner.
pub fn offer(window: usize, text: String, cancel: Arc<AtomicBool>, owner: Weak<()>, sequence: u32) {
    drop(start(
        window,
        Some(text),
        cancel,
        sequence,
        Some(owner),
        None,
    ));
}

fn start(
    window: usize,
    text: Option<String>,
    cancel: Arc<AtomicBool>,
    sequence: u32,
    owner: Option<Weak<()>>,
    local: Option<PasteShell>,
) -> Result<tokio::sync::oneshot::Receiver<Result<InputText>>> {
    if window == 0 {
        return Err("clipboard");
    }
    let claim = ACCESS
        .claim(owner.as_ref().map(|_| sequence))
        .ok_or("busy")?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let start = std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            let current = || {
                use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic};
                !cancel.load(Ordering::Acquire)
                    && owner.as_ref().is_none_or(|lease| {
                        let hwnd = HWND(window as _);
                        lease.strong_count() != 0
                            && unsafe { GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() }
                            && claim.current(crate::clipboard_sequence())
                    })
            };
            let result = access(window, text, &current, sequence, local.as_ref());
            drop(claim);
            let _ = tx.send(result);
        });
    if start.is_err() {
        return Err("clipboard");
    }
    Ok(rx)
}

pub(super) fn copy_report(window: usize, text: &str) -> Result<()> {
    let _claim = ACCESS.claim(None).ok_or("busy")?;
    access(window, Some(text.into()), &|| true, 0, None).map(drop)
}

fn access(
    window: usize,
    text: Option<String>,
    current: &dyn Fn() -> bool,
    sequence: u32,
    local: Option<&PasteShell>,
) -> Result<InputText> {
    unsafe {
        let hwnd = HWND(window as _);
        for wait in [0, 10, 20, 40, 80, 120] {
            std::thread::sleep(Duration::from_millis(wait));
            if !current() {
                return Err("cancelled");
            }
            if OpenClipboard(Some(hwnd)).is_ok() {
                return exchange_open(text, current, sequence, local);
            }
        }
        Err("busy")
    }
}
fn exchange_open(
    text: Option<String>,
    current: &dyn Fn() -> bool,
    sequence: u32,
    local: Option<&PasteShell>,
) -> Result<InputText> {
    unsafe {
        let _open = Open;
        if let Some(text) = text {
            let data: Vec<_> = text.encode_utf16().chain([0]).collect();
            let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2).map_err(|_| "clipboard")?;
            let dst = GlobalLock(mem).cast::<u16>();
            if !dst.is_null() {
                dst.copy_from_nonoverlapping(data.as_ptr(), data.len());
                let _ = GlobalUnlock(mem);
                if current()
                    && EmptyClipboard().is_ok()
                    && SetClipboardData(UNICODE, Some(HANDLE(mem.0))).is_ok()
                {
                    return Ok(InputText::default());
                }
            }
            let _ = GlobalFree(Some(mem));
            Err("clipboard")
        } else {
            // The owner may have changed while the open was waiting.
            if sequence == 0 || sequence != crate::clipboard_sequence() {
                return Err("cancelled");
            }
            let data = match preferred(local.is_some(), files::available) {
                Some(Format::Text) => None,
                Some(Format::Files) => Some(Attachment::Files(files::paths()?)),
                Some(Format::Image) => Some(Attachment::Image(files::image()?)),
                None => return Err("no_text"),
            };
            if let Some(data) = data {
                drop(_open);
                if !current() {
                    return Err("cancelled");
                }
                return data.arguments(local).map(Into::into);
            }
            let mem = HGLOBAL(GetClipboardData(UNICODE).map_err(|_| "clipboard")?.0);
            let count = GlobalSize(mem) / 2;
            const LIMIT: usize = 4 * 1024 * 1024;
            let src = GlobalLock(mem).cast::<u16>();
            if src.is_null() {
                return Err("clipboard");
            }
            let raw = std::slice::from_raw_parts(src, count.min(LIMIT + 1));
            let length = raw.iter().position(|c| *c == 0).unwrap_or(raw.len());
            let result = if length > LIMIT {
                Err("too_large")
            } else {
                Ok(crate::input_text_lossy(&raw[..length]))
            };
            let _ = GlobalUnlock(mem);
            result
        }
    }
}
