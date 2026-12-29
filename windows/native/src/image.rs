// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pictures from the clipboard. Programs in a terminal read PNG, so a bitmap
//! is encoded once the clipboard is free again.
use crate::{attachment::buffer, session::Result};
use windows::{
    Win32::{
        Foundation::{E_POINTER, E_UNEXPECTED, RPC_E_CHANGED_MODE},
        Graphics::Imaging::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    },
    core::{HRESULT, Interface},
};

/// Encoding holds the pixels and a buffer for the largest possible result,
/// seven bytes a pixel together. That is half a gigabyte for this many, which
/// is more than a screen of 8K or the photo of a camera has.
const MAX_PIXELS: usize = 75_000_000;
/// Encoded between two looks at whether anybody still waits.
const BAND: usize = 1 << 20;

pub enum Image {
    Png(Vec<u8>),
    /// Rows from the top, four bytes a pixel, the last of which has no meaning.
    Pixels {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
}

/// The bytes of [`Image::Pixels`] of this size, and of the file at most.
fn sizes(width: u32, height: u32) -> Result<(usize, usize)> {
    let (width, height) = (width as usize, height as usize);
    let count = width.checked_mul(height).filter(|n| *n <= MAX_PIXELS);
    let count = count.ok_or("megapixels")?;
    // Three bytes a pixel and one a row, in case nothing gets smaller, with
    // room for the parts the encoder divides it into.
    let raw = count * 3 + height;
    Ok((count * 4, raw + raw / 100 + 64 * 1024))
}

/// The bytes that the pixels of a picture take, unless there are too many.
pub fn pixel_bytes(width: u32, height: u32) -> Result<usize> {
    sizes(width, height).map(|(pixels, _)| pixels)
}

impl Image {
    pub fn into_png(self, wanted: &dyn Fn() -> bool) -> Result<Vec<u8>> {
        let (width, height, mut pixels) = match self {
            Self::Png(bytes) => return Ok(bytes),
            Self::Pixels {
                width,
                height,
                pixels,
            } => (width, height, pixels),
        };
        let (expected, most) = sizes(width, height)?;
        if expected == 0 || pixels.len() != expected {
            return Err("clipboard");
        }
        let mut png = buffer(most)?;
        if !encode(width, &mut pixels, &mut png, wanted).map_err(|_| "clipboard")? {
            return Err("cancelled");
        }
        let length = length(&png).ok_or("clipboard")?;
        png.truncate(length);
        Ok(png)
    }
}

/// The encoder works in either kind of apartment. A thread which already is in
/// the other one keeps it.
struct Apartment {
    entered: bool,
}
impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        let entered = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if entered == RPC_E_CHANGED_MODE {
            return Ok(Self { entered: false });
        }
        entered.ok().map(|()| Self { entered: true })
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.entered {
            unsafe { CoUninitialize() }
        }
    }
}

type Pointer = *mut core::ffi::c_void;

/// A method by its place in the table of `object`. The bindings leave out two
/// which could take options.
///
/// # Safety
///
/// `F` must be the signature of that method.
unsafe fn method<F: Copy>(object: &impl Interface, place: usize) -> F {
    unsafe {
        let table = *object.as_raw().cast::<*const F>();
        *table.add(place)
    }
}

/// False once nobody waits for it any more. `png` is complete when this
/// returns, as everything that writes to it is gone by then.
fn encode(
    width: u32,
    pixels: &mut [u8],
    png: &mut [u8],
    wanted: &dyn Fn() -> bool,
) -> windows::core::Result<bool> {
    let (from, to) = (width as usize * 4, width as usize * 3);
    let height = (pixels.len() / from) as u32;
    unsafe {
        let _apartment = Apartment::enter()?;
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        // The binding takes a slice that nobody may write to. The stream
        // writes, so it gets the pointer of the exclusive one.
        let room = u32::try_from(png.len())?;
        (Interface::vtable(&stream).InitializeFromMemory)(stream.as_raw(), png.as_mut_ptr(), room)
            .ok()?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        // IWICBitmapEncoder::CreateNewFrame
        let create: unsafe extern "system" fn(Pointer, *mut Pointer, *mut Pointer) -> HRESULT =
            method(&encoder, 10);
        let mut frame = std::ptr::null_mut();
        create(encoder.as_raw(), &mut frame, std::ptr::null_mut()).ok()?;
        if frame.is_null() {
            return Err(E_POINTER.into());
        }
        let frame = IWICBitmapFrameEncode::from_raw(frame);
        // IWICBitmapFrameEncode::Initialize
        let initialize: unsafe extern "system" fn(Pointer, Pointer) -> HRESULT = method(&frame, 3);
        initialize(frame.as_raw(), std::ptr::null_mut()).ok()?;
        frame.SetSize(width, height)?;
        // Without the fourth byte, which would make the picture transparent.
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        if format != GUID_WICPixelFormat24bppBGR {
            return Err(E_UNEXPECTED.into());
        }
        let lines = (BAND / to).max(1);
        for rows in pixels.chunks_mut(from * lines) {
            if !wanted() {
                return Ok(false);
            }
            // Three bytes a pixel, where the four of it were.
            let count = rows.len() / 4;
            for pixel in 1..count {
                rows.copy_within(pixel * 4..pixel * 4 + 3, pixel * 3);
            }
            frame.WritePixels((rows.len() / from) as u32, to as u32, &rows[..count * 3])?;
        }
        frame.Commit()?;
        encoder.Commit()?;
    }
    Ok(true)
}

/// Up to the end of the last chunk, which is always the one named IEND.
fn length(png: &[u8]) -> Option<usize> {
    let mut at = 8;
    loop {
        let head = png.get(at..at + 8)?;
        let size = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        at = at.checked_add(size)?.checked_add(12)?;
        if &head[4..] == b"IEND" {
            return (at <= png.len()).then_some(at);
        }
    }
}

#[cfg(test)]
fn decoded(png: &[u8], row: i32, width: usize) -> Vec<u8> {
    unsafe {
        let _apartment = Apartment::enter().unwrap();
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let stream = factory.CreateStream().unwrap();
        stream.InitializeFromMemory(png).unwrap();
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .unwrap();
        let frame = decoder.GetFrame(0).unwrap();
        let shown = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame).unwrap();
        let mut pixels = vec![0; width * 4];
        let part = WICRect {
            X: 0,
            Y: row,
            Width: width as i32,
            Height: 1,
        };
        shown
            .CopyPixels(&part, width as u32 * 4, &mut pixels)
            .unwrap();
        pixels
    }
}

#[test]
fn a_bitmap_becomes_an_opaque_picture_with_its_rows_in_order() {
    // Red at the start and green at the end, in more than one band. The
    // clipboard leaves the last byte of each pixel at zero.
    let (width, height) = (1000usize, 801usize);
    let mut pixels = vec![0; width * height * 4];
    pixels[..4].copy_from_slice(&[0, 0, 255, 0]);
    let last = pixels.len() - 4;
    pixels[last..].copy_from_slice(&[0, 255, 0, 0]);
    let image = Image::Pixels {
        width: width as u32,
        height: height as u32,
        pixels,
    };
    let png = image.into_png(&|| true).unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(png.ends_with(b"IEND\xaeB`\x82"));
    assert_eq!(png[16..24], [0, 0, 3, 232, 0, 0, 3, 33]);
    let first = decoded(&png, 0, width);
    assert_eq!(first[..8], [0, 0, 255, 255, 0, 0, 0, 255]);
    let end = decoded(&png, height as i32 - 1, width);
    assert_eq!(end[end.len() - 8..], [0, 0, 0, 255, 0, 255, 0, 255]);
}

#[test]
fn a_thread_of_the_other_apartment_encodes_as_well_and_keeps_it() {
    use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
    let encoded = std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .unwrap();
        let image = Image::Pixels {
            width: 1,
            height: 1,
            pixels: vec![0; 4],
        };
        let encoded = image.into_png(&|| true).map(|png| png.len());
        // Still in it: the other kind is refused.
        assert_eq!(
            CoInitializeEx(None, COINIT_MULTITHREADED),
            RPC_E_CHANGED_MODE
        );
        CoUninitialize();
        encoded
    });
    assert!(encoded.join().unwrap().is_ok());
}

#[test]
fn a_picture_that_cannot_be_right_or_nobody_waits_for_is_not_encoded() {
    use std::cell::Cell;
    let pixels = |width: u32, height: u32, bytes| Image::Pixels {
        width,
        height,
        pixels: vec![0; bytes],
    };
    // The photo of a camera and a screen fit, a picture beyond them does not,
    // however it is shaped.
    for (width, height, expected) in [
        (9504, 6336, Ok(9504 * 6336 * 4)),
        (7680, 4320, Ok(7680 * 4320 * 4)),
        (1, 75_000_001, Err("megapixels")),
        (u32::MAX, u32::MAX, Err("megapixels")),
    ] {
        assert_eq!(pixel_bytes(width, height), expected);
    }
    let shape = |image: Image| image.into_png(&|| true).err();
    assert_eq!(shape(pixels(u32::MAX, 2, 8)), Some("megapixels"));
    for (width, height, bytes) in [(4, 4, 63), (4, 4, 65), (0, 4, 0), (4, 0, 0)] {
        assert_eq!(shape(pixels(width, height, bytes)), Some("clipboard"));
    }
    // Two bands are done when the user cancels.
    let asked = Cell::new(0);
    let wanted = || {
        asked.set(asked.get() + 1);
        asked.get() <= 2
    };
    let large = pixels(4000, 3000, 4000 * 3000 * 4);
    assert_eq!(large.into_png(&wanted).err(), Some("cancelled"));
    assert_eq!(asked.get(), 3);
}
