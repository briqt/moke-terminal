// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::attachment::{buffer, choose_image};
use moke_desktop::windows::storage::images::Image;
use windows::Win32::Graphics::Gdi::*;
use windows_core::w;

const HDROP: u32 = 15;
const BITMAP: u32 = 2;
const MAX_BYTES: usize = 256 << 20;

#[link(name = "shell32")]
unsafe extern "system" {
    fn DragQueryFileW(drop: HANDLE, index: u32, path: *mut u16, length: u32) -> u32;
}

pub(super) fn available(f: Format) -> bool {
    let has = |id| unsafe { IsClipboardFormatAvailable(id).is_ok() };
    match f {
        Format::Text => has(UNICODE),
        Format::Files => has(HDROP),
        Format::Image => has(BITMAP) || png_format().is_some(),
    }
}

fn png_format() -> Option<u32> {
    unsafe {
        let png = RegisterClipboardFormatW(w!("PNG"));
        (png != 0 && IsClipboardFormatAvailable(png).is_ok()).then_some(png)
    }
}

pub(super) fn paths() -> Result<Vec<String>> {
    // Query one item at a time, including paths longer than MAX_PATH.
    // The clipboard retains ownership of the drop handle.
    unsafe {
        let drop = GetClipboardData(HDROP).map_err(|_| "clipboard")?;
        let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
        let mut budget = 4 * 1024 * 1024u32;
        let mut paths = Vec::new();
        for index in 0..count {
            let n = DragQueryFileW(drop, index, std::ptr::null_mut(), 0);
            if n == 0 {
                return Err("clipboard");
            }
            budget = budget.checked_sub(n).ok_or("too_large")?;
            let mut path = vec![0; n as usize + 1];
            if DragQueryFileW(drop, index, path.as_mut_ptr(), n + 1) != n {
                return Err("clipboard");
            }
            paths.push(String::from_utf16(&path[..n as usize]).map_err(|_| "clipboard")?);
        }
        Ok(paths)
    }
}

pub(super) fn image() -> Result<Image> {
    choose_image(read_png, read_bitmap)
}

fn read_png() -> Result<Image> {
    let png = png_format().ok_or("clipboard")?;
    unsafe {
        let mem = HGLOBAL(GetClipboardData(png).map_err(|_| "clipboard")?.0);
        let len = GlobalSize(mem);
        if len > MAX_BYTES {
            return Err("too_large");
        }
        let mut bytes = buffer(len)?;
        let p = GlobalLock(mem).cast::<u8>();
        if p.is_null() {
            return Err("clipboard");
        }
        bytes.copy_from_slice(std::slice::from_raw_parts(p, len));
        let _ = GlobalUnlock(mem);
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("clipboard");
        }
        Ok(Image::Png(bytes))
    }
}

fn read_bitmap() -> Result<Image> {
    unsafe {
        // The system also synthesizes CF_BITMAP from DIB and DIBV5.
        // Ask GDI for one known pixel layout instead of trusting offsets
        // or palette lengths inside a clipboard owner's bitmap header.
        let bitmap = HBITMAP(GetClipboardData(BITMAP).map_err(|_| "clipboard")?.0);
        let mut description = BITMAP::default();
        let n = size_of::<BITMAP>() as i32;
        if GetObjectW(HGDIOBJ(bitmap.0), n, Some((&raw mut description).cast())) != n {
            return Err("clipboard");
        }
        let (w, h) = (description.bmWidth, description.bmHeight);
        if w <= 0 || h <= 0 {
            return Err("clipboard");
        }
        let bytes = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n <= MAX_BYTES)
            .ok_or("too_large")?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: 40,
                biWidth: w,
                biHeight: h,
                biPlanes: 1,
                biBitCount: 32,
                biSizeImage: bytes as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bmp = buffer(54 + bytes)?;
        bmp[..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&(54 + bytes as u32).to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        // BITMAPINFOHEADER is a 40-byte, padding-free little-endian header.
        std::ptr::copy_nonoverlapping(
            (&raw const info.bmiHeader).cast(),
            bmp[14..].as_mut_ptr(),
            40,
        );
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("clipboard");
        }
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            Some(bmp[54..].as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        if rows != h {
            return Err("clipboard");
        }
        Ok(Image::Bmp(bmp))
    }
}
