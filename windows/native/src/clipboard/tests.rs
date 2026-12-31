// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The real clipboard, but one that nobody uses: every window station has
//! its own.
use super::*;
use crate::image::Image;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{PCWSTR, w};

type Handle = *mut core::ffi::c_void;
#[link(name = "user32")]
unsafe extern "system" {
    fn CreateWindowStationW(name: PCWSTR, flags: u32, access: u32, security: Handle) -> Handle;
    fn SetProcessWindowStation(station: Handle) -> i32;
    fn CreateDesktopW(
        name: PCWSTR,
        device: PCWSTR,
        mode: Handle,
        flags: u32,
        access: u32,
        security: Handle,
    ) -> Handle;
    fn SetThreadDesktop(desktop: Handle) -> i32;
}

/// A window on a station of its own, for this process and its later threads.
fn station() -> usize {
    const ALL: u32 = 0x1000_0000;
    unsafe {
        let none = std::ptr::null_mut();
        let station = CreateWindowStationW(PCWSTR::null(), 0, ALL, none);
        assert!(!station.is_null() && SetProcessWindowStation(station) != 0);
        let desktop = CreateDesktopW(w!("test"), PCWSTR::null(), none, 0, ALL, none);
        assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
        let class = w!("STATIC");
        let style = WINDOW_STYLE(0);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            class,
            style,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .unwrap()
        .0 as usize
    }
}

fn copy(format: u32, bytes: &[u8]) {
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
        GlobalLock(mem)
            .cast::<u8>()
            .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        let _ = GlobalUnlock(mem);
        SetClipboardData(format, Some(HANDLE(mem.0))).unwrap();
    }
}

fn wide(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

/// Two copied files, as the file manager offers them.
fn dropped(paths: &[&str]) -> Vec<u8> {
    let mut data = vec![0; 20];
    data[0] = 20;
    data[16] = 1;
    for path in paths {
        data.extend(wide(path));
    }
    data.extend([0, 0]);
    data
}

/// Three by two pixels, the first of them red.
fn picture() -> Vec<u8> {
    let mut data = vec![0; 40 + 24];
    for (at, value) in [(0, 40), (4, 3), (8, 2), (12, 1 | 32 << 16)] {
        data[at..at + 4].copy_from_slice(&i32::to_le_bytes(value));
    }
    // The rows come from the bottom.
    data[40 + 12..40 + 16].copy_from_slice(&[0, 0, 255, 0]);
    data
}

#[test]
#[ignore = "run alone, as it moves the process to another window station"]
fn every_kind_of_content_goes_where_the_terminal_can_use_it() {
    const DIB: u32 = 8;
    const HDROP: u32 = 15;
    let window = station();
    let put = |contents: &[(u32, Vec<u8>)]| {
        let _open = open(window, &|| true).unwrap();
        unsafe { EmptyClipboard().unwrap() };
        for (format, bytes) in contents {
            copy(*format, bytes);
        }
    };
    let runtime = moke_kernel::runtime();
    let paste = |target: Target| {
        let sequence = crate::clipboard_sequence();
        runtime.block_on(exchange(window, None, Default::default(), sequence, target))
    };
    let telnet = || Target::Text("telnet");

    // A browser offers a picture with its text. The text wins.
    put(&[(DIB, picture()), (UNICODE, wide("文 text"))]);
    for target in [Target::Remote, telnet()] {
        assert_eq!(paste(target).unwrap().text(), "文 text");
    }
    put(&[(DIB, picture())]);
    assert_eq!(paste(telnet()).err(), Some("telnet"));
    let Ok(Prepared::Upload(Attachment::Image(image))) = paste(Target::Remote) else {
        panic!("a picture");
    };
    let Image::Pixels {
        width: 3,
        height: 2,
        pixels,
    } = &image
    else {
        panic!("its pixels");
    };
    assert_eq!(pixels[..3], [0, 0, 255]);
    let png = image.into_png().unwrap();
    assert_eq!(png[16..24], [0, 0, 0, 3, 0, 0, 0, 2]);

    let paths = [r"C:\资料\截图 1.png", r"D:\b.txt"];
    put(&[(HDROP, dropped(&paths))]);
    let Ok(Prepared::Upload(Attachment::Files(files))) = paste(Target::Remote) else {
        panic!("files");
    };
    assert_eq!(files, paths);
    assert_eq!(paste(telnet()).err(), Some("telnet"));

    // Nothing, or nothing known.
    put(&[]);
    assert_eq!(paste(Target::Remote).err(), Some("no_text"));
    let unknown = unsafe { RegisterClipboardFormatW(w!("moke test")) };
    put(&[(unknown, vec![1])]);
    assert_eq!(paste(Target::Remote).err(), Some("no_text"));

    // Another program has it open, for a moment or for longer.
    put(&[(UNICODE, wide("later"))]);
    for (held, expected) in [(80, Ok("later")), (900, Err("busy"))] {
        let (opened, ready) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            unsafe { OpenClipboard(None).unwrap() };
            let _open = Open;
            opened.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(held));
        });
        ready.recv().unwrap();
        let result = paste(Target::Remote);
        assert_eq!(
            result.as_ref().map(Prepared::text).map_err(|e| *e),
            expected
        );
        holder.join().unwrap();
    }
}
