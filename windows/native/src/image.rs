// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pictures from the clipboard. Programs in a terminal read PNG, so a bitmap
//! is encoded once the clipboard is free again.
use crate::{attachment::buffer, session::Result};
use windows::{
    Win32::{
        Graphics::Imaging::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
    },
    core::{HRESULT, Interface},
};

pub enum Image {
    Png(Vec<u8>),
    /// Rows from the top, four bytes a pixel, the last of which has no meaning.
    Pixels {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
}

impl Image {
    pub fn into_png(self) -> Result<Vec<u8>> {
        let (width, height, pixels) = match self {
            Self::Png(bytes) => return Ok(bytes),
            Self::Pixels {
                width,
                height,
                pixels,
            } => (width, height, pixels),
        };
        // Three bytes a pixel and one a row, in case nothing gets smaller,
        // with room for the parts the encoder divides it into.
        let raw = (width as usize * 3 + 1) * height as usize;
        let mut png = buffer(raw + raw / 100 + 64 * 1024)?;
        encode(width, height, &pixels, &mut png).map_err(|_| "clipboard")?;
        let length = length(&png).ok_or("clipboard")?;
        png.truncate(length);
        Ok(png)
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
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

fn encode(width: u32, height: u32, pixels: &[u8], png: &mut [u8]) -> windows::core::Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apartment = Apartment;
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(png)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        // IWICBitmapEncoder::CreateNewFrame
        let create: unsafe extern "system" fn(Pointer, *mut Pointer, *mut Pointer) -> HRESULT =
            method(&encoder, 10);
        let mut frame = std::ptr::null_mut();
        create(encoder.as_raw(), &mut frame, std::ptr::null_mut()).ok()?;
        let frame = IWICBitmapFrameEncode::from_raw(frame);
        // IWICBitmapFrameEncode::Initialize
        let initialize: unsafe extern "system" fn(Pointer, Pointer) -> HRESULT = method(&frame, 3);
        initialize(frame.as_raw(), std::ptr::null_mut()).ok()?;
        frame.SetSize(width, height)?;
        let source = factory.CreateBitmapFromMemory(
            width,
            height,
            &GUID_WICPixelFormat32bppBGR,
            width * 4,
            pixels,
        )?;
        // Without the fourth byte, which would make the picture transparent.
        let opaque = WICConvertBitmapSource(&GUID_WICPixelFormat24bppBGR, &source)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        frame.WriteSource(&opaque, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()
    }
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

#[test]
fn a_bitmap_becomes_an_opaque_picture_with_its_first_row_on_top() {
    // One red pixel in the upper left corner. The clipboard leaves the last
    // byte of each at zero.
    let mut pixels = vec![0; 64 * 48 * 4];
    pixels[..4].copy_from_slice(&[0, 0, 255, 0]);
    let image = Image::Pixels {
        width: 64,
        height: 48,
        pixels,
    };
    let png = image.into_png().unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(png.ends_with(b"IEND\xaeB`\x82"));
    assert_eq!(png[16..24], [0, 0, 0, 64, 0, 0, 0, 48]);
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let _apartment = Apartment;
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let stream = factory.CreateStream().unwrap();
        stream.InitializeFromMemory(&png).unwrap();
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .unwrap();
        let frame = decoder.GetFrame(0).unwrap();
        let shown = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame).unwrap();
        let mut row = [0; 64 * 4];
        let first = WICRect {
            X: 0,
            Y: 0,
            Width: 64,
            Height: 1,
        };
        shown.CopyPixels(&first, 64 * 4, &mut row).unwrap();
        assert_eq!(row[..8], [0, 0, 255, 255, 0, 0, 0, 255]);
    }
}
