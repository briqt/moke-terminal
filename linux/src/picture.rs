// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Only raw pixel rows cross back from the restricted decoder. Keep the
//! display process, terminal environment and stored settings out of it.

use gtk::gdk_pixbuf::{PixbufLoader, prelude::*};
use gtk::glib;
use moke_desktop::paste::MAX_PIXELS;
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
};

pub enum Source {
    Memory(Arc<[u8]>),
    Stored(PathBuf),
}
pub struct Pixels {
    pub width: i32,
    pub height: i32,
    pub alpha: bool,
    pub bytes: Vec<u8>,
}

fn layout(width: i32, height: i32, channels: i32) -> Option<(usize, usize)> {
    if width < 1
        || height < 1
        || !matches!(channels, 3 | 4)
        || width as usize > MAX_PIXELS / height as usize
    {
        return None;
    }
    let stride = width as usize * channels as usize;
    Some((stride, stride * height as usize))
}

const OPTION: &str = "--decode-preview";

pub fn worker() -> Option<glib::ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.to_str() != Some(OPTION) {
        return None;
    }
    let ok = args
        .next()
        .and_then(|format| decode(format.to_str()?))
        .is_some();
    Some(if ok {
        glib::ExitCode::SUCCESS
    } else {
        glib::ExitCode::FAILURE
    })
}

fn decode(format: &str) -> Option<()> {
    if !matches!(
        format,
        "png" | "jpeg" | "gif" | "bmp" | "tiff" | "webp" | "ico"
    ) {
        return None;
    }
    let loader =
        moke_desktop::unix::image_worker::prepare(|| PixbufLoader::with_type(format).ok())?;
    // Close even a rejected image. A system decoder may own a
    // temporary stream which it removes only at the end of the load.
    let rejected = std::rc::Rc::new(std::cell::Cell::new(false));
    loader.connect_size_prepared(glib::clone!(
        #[strong]
        rejected,
        move |loader, w, h| {
            if layout(w, h, 4).is_none() {
                rejected.set(true);
                loader.set_size(1, 1);
            }
        }
    ));
    let mut input = std::io::stdin().lock();
    let mut chunk = [0u8; 32768];
    loop {
        match input.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) if loader.write(&chunk[..n]).is_ok() && !rejected.get() => (),
            _ => {
                let _ = loader.close();
                return None;
            }
        }
    }
    loader.close().ok()?;
    if rejected.get() {
        return None;
    }
    let image = loader.pixbuf()?;
    let w = image.width();
    let h = image.height();
    let channels = image.n_channels();
    let (stride, _) = layout(w, h, channels)?;
    if image.bits_per_sample() != 8 || image.rowstride() < stride as i32 {
        return None;
    }
    let mut out = std::io::stdout().lock();
    for n in [w, h, channels] {
        out.write_all(&n.to_le_bytes()).ok()?;
    }
    let bytes = image.read_pixel_bytes();
    for row in bytes.chunks(image.rowstride() as usize).take(h as usize) {
        out.write_all(row.get(..stride)?).ok()?;
    }
    out.flush().ok()
}

pub fn load(source: Source, current: std::sync::Weak<()>) -> Option<Pixels> {
    // Bound simultaneous memory use. Superseded previews waiting for
    // the current decoder must not start another process.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE.lock().ok()?;
    current.upgrade()?;

    let mut input: Box<dyn Read> = match source {
        Source::Memory(bytes) => Box::new(std::io::Cursor::new(bytes)),
        Source::Stored(path) => Box::new(moke_desktop::unix::image_worker::open(&path)?),
    };
    let mut magic = [0; 12];
    input.read_exact(&mut magic).ok()?;
    let codec = match &magic {
        [137, 80, 78, 71, 13, 10, 26, 10, ..] => "png",
        [255, 216, 255, ..] => "jpeg",
        [71, 73, 70, 56, ..] => "gif",
        [66, 77, ..] => "bmp",
        [73, 73, 42, 0, ..] | [77, 77, 0, 42, ..] => "tiff",
        [82, 73, 70, 70, _, _, _, _, 87, 69, 66, 80] => "webp",
        [0, 0, 1, 0, ..] => "ico",
        _ => return None,
    };
    #[cfg(not(test))]
    let program = std::ffi::OsString::from("/proc/self/exe");
    #[cfg(test)]
    let program = std::env::var_os("MOKE_TEST_IMAGE_BIN")?;
    let mut child = Command::new(program)
        .args([OPTION, codec])
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let pixels = (|| {
        let mut sink = child.stdin.take()?;
        sink.write_all(&magic).ok()?;
        std::io::copy(&mut input, &mut sink).ok()?;
        drop(sink);
        let mut output = child.stdout.take()?;
        let mut number = || {
            let mut field = [0; 4];
            output.read_exact(&mut field).ok()?;
            Some(i32::from_le_bytes(field))
        };
        let (width, height, channels) = (number()?, number()?, number()?);
        let (_, size) = layout(width, height, channels)?;
        let mut bytes = vec![0; size];
        output.read_exact(&mut bytes).ok()?;
        Some(Pixels {
            width,
            height,
            alpha: channels == 4,
            bytes,
        })
    })();
    if pixels.is_none() {
        let _ = child.kill();
    }
    if !child.wait().ok()?.success() {
        return None;
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dimensions_are_bounded_before_allocation() {
        assert_eq!(layout(480, 240, 3), Some((1440, 345600)));
        assert!(layout(i32::MAX, 5000, 4).is_none());
        assert!(layout(12, 0, 3).is_none());
        assert!(layout(12, 20, 5).is_none());
    }
}
