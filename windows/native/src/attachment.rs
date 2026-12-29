// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::session::Result;
use moke_desktop::{
    local_shell::{PasteShell, PathError},
    remote::InputText,
    windows::storage::images::{self, Image},
};

pub enum Attachment {
    Text(InputText),
    Files(Vec<String>),
    Image(Image),
}

pub struct Prepared {
    pub text: InputText,
    pub image: Option<images::Pending>,
}

impl Attachment {
    /// Called after releasing the clipboard. Image I/O stays on its worker.
    pub fn prepare(
        self,
        local: Option<&PasteShell>,
        current: impl Fn() -> bool,
    ) -> Result<Prepared> {
        let mut image = None;
        let paths = match self {
            Self::Text(text) => return Ok(Prepared { text, image }),
            Self::Files(paths) => paths,
            Self::Image(data) => {
                local.ok_or("stale")?;
                let pending = images::save(data, current).map_err(|e| match e.kind() {
                    std::io::ErrorKind::Interrupted => "cancelled",
                    std::io::ErrorKind::OutOfMemory => "too_large",
                    _ => "clipboard",
                })?;
                let path = pending.path().to_str().ok_or("clipboard")?.to_owned();
                image = Some(pending);
                vec![path]
            }
        };
        let text = local
            .ok_or("stale")?
            .pasted_paths(&paths)
            .map_err(|e| match e {
                PathError::UnknownShell => "path_quoting",
                PathError::Invalid => "clipboard",
            })?;
        Ok(Prepared {
            text: text.into(),
            image,
        })
    }
}

pub fn buffer(bytes: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(bytes).map_err(|_| "too_large")?;
    data.resize(bytes, 0);
    Ok(data)
}

pub fn choose_image(
    png: impl FnOnce() -> Result<Image>,
    bitmap: impl FnOnce() -> Result<Image>,
) -> Result<Image> {
    match png() {
        Err("clipboard") => bitmap(),
        other => other,
    }
}

#[test]
fn image_buffers_fail_without_aborting_and_png_read_errors_try_bitmap() {
    assert_eq!(buffer(usize::MAX).unwrap_err(), "too_large");
    assert!(matches!(
        choose_image(|| Err("clipboard"), || Ok(Image::Bmp(vec![1]))),
        Ok(Image::Bmp(_))
    ));
    assert!(matches!(
        choose_image(|| Err("too_large"), || panic!("no second allocation")),
        Err("too_large")
    ));
}
