// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

mod files;
use crate::{
    attachment::{Attachment, Prepared},
    session::Result,
};
use moke_desktop::{
    paste::{Clipboard, Format, Sample, Target, Writer, preferred},
    remote::InputText,
};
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
    target: Target,
) -> Result<Prepared> {
    let text = text.map(InputText::new);
    if window == 0 {
        return Err("clipboard");
    }
    let claim = ACCESS.user().ok_or("busy")?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (free, freed) = tokio::sync::oneshot::channel();
    let expired = cancel.clone();
    let start = std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            let current = || !cancel.load(Ordering::Acquire);
            let data = open(window, &current).and_then(|_open| {
                if let Some(text) = text {
                    write_text(&text, &current).map(|()| Attachment::Text(InputText::default()))
                } else {
                    read(sequence, &target)
                }
            });
            drop(claim);
            let _ = free.send(());
            let result = data.and_then(|data| {
                data.prepare(&target, || {
                    !tx.is_closed() && !cancel.load(Ordering::Acquire)
                })
            });
            let _ = tx.send(result);
        });
    if start.is_err() {
        return Err("clipboard");
    }
    // The owner of the clipboard may not answer. What was read from it takes
    // as long as it takes, and nobody else waits for that.
    if tokio::time::timeout(Duration::from_secs(2), freed)
        .await
        .is_err()
    {
        expired.store(true, Ordering::Release);
        return Err("clipboard");
    }
    rx.await.map_err(|_| "clipboard")?
}

pub fn sample() -> Option<Sample> {
    ACCESS.sample(crate::clipboard_sequence)
}

pub fn discard_revoked() {
    ACCESS.discard_revoked();
}

pub fn offer(window: usize, text: &str, cancel: Arc<AtomicBool>, owner: Weak<()>, sample: Sample) {
    let Some(mut writer) = ACCESS.offer(sample, window, text, cancel, owner) else {
        return;
    };
    // Dropping the closure also releases the worker if spawning fails.
    let _ = std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            loop {
                let owned = publish(&writer);
                if !writer.advance(owned) {
                    break;
                }
            }
        });
}

fn publish(writer: &Writer<'_>) -> Option<u32> {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic};
    let window = writer.window();
    let hwnd = HWND(window as _);
    let foreground = || unsafe { GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() };
    let guard = open(window, &|| {
        foreground() && writer.current(crate::clipboard_sequence())
    })
    .ok()?;
    let before = crate::clipboard_sequence();
    let sent = write_text(writer.text(), &|| {
        foreground() && writer.begin(crate::clipboard_sequence())
    });
    // EmptyClipboard can succeed even if transferring the new text fails.
    let changed = sent.is_ok() || crate::clipboard_sequence() != before;
    drop(guard);
    // Windows can synthesize formats on close. Never treat a change
    // from another owner in the meantime as part of our own write.
    let sequence = crate::clipboard_sequence();
    (changed && unsafe { GetClipboardOwner().ok() == Some(hwnd) }).then_some(sequence)
}

pub(super) fn copy_report(window: usize, text: &str) -> Result<()> {
    let _claim = ACCESS.user().ok_or("busy")?;
    let _open = open(window, &|| true)?;
    write_text(text, &|| true)
}

fn open(window: usize, current: &dyn Fn() -> bool) -> Result<Open> {
    let hwnd = HWND(window as _);
    for wait in [0, 10, 20, 40, 80, 120] {
        std::thread::sleep(Duration::from_millis(wait));
        if !current() {
            return Err("cancelled");
        }
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            return Ok(Open);
        }
    }
    Err("busy")
}

fn write_text(text: &str, current: &dyn Fn() -> bool) -> Result<()> {
    // Encode directly into the transfer block. On success Windows owns
    // it. On cancellation or failure erase the unpublished text first.
    unsafe {
        let len = text.encode_utf16().count() + 1;
        let mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, len * 2).map_err(|_| "clipboard")?;
        let dst = GlobalLock(mem).cast::<u16>();
        if !dst.is_null() {
            for (i, unit) in text.encode_utf16().enumerate() {
                dst.add(i).write(unit);
            }
            let _ = GlobalUnlock(mem);
            if current()
                && EmptyClipboard().is_ok()
                && SetClipboardData(UNICODE, Some(HANDLE(mem.0))).is_ok()
            {
                return Ok(());
            }
            let dst = GlobalLock(mem).cast::<u16>();
            if !dst.is_null() {
                for i in 0..len {
                    dst.add(i).write_volatile(0);
                }
                let _ = GlobalUnlock(mem);
            }
        }
        let _ = GlobalFree(Some(mem));
        Err("clipboard")
    }
}

fn read(sequence: u32, target: &Target) -> Result<Attachment> {
    unsafe {
        // The owner may have changed while the open was waiting.
        if sequence == 0 || sequence != crate::clipboard_sequence() {
            return Err("cancelled");
        }
        match (preferred(files::available), target) {
            (Some(Format::Text), _) => {}
            // Leave alone what cannot go anywhere.
            (Some(_), Target::Text(code)) => return Err(code),
            (Some(Format::Files), _) => return files::paths().map(Attachment::Files),
            (Some(Format::Image), _) => return files::image().map(Attachment::Image),
            (None, _) => return Err("no_text"),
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
            Ok(Attachment::Text(crate::input_text_lossy(&raw[..length])))
        };
        let _ = GlobalUnlock(mem);
        result
    }
}

#[cfg(test)]
mod tests;
