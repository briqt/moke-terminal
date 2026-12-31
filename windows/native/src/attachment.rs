// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{image::Image, session::Result};
use moke_desktop::{
    local_shell::{PasteShell, PathError},
    paste::Target,
    remote::{
        InputText,
        upload::{local_batch, Goal, Uploads},
    },
    windows::storage::images,
};
use std::sync::Arc;

pub enum Attachment {
    Text(InputText),
    Files(Vec<String>),
    Image(Image),
}

pub enum Prepared {
    Text {
        text: InputText,
        image: Option<images::Pending>,
    },
    /// Sent to the server first, on a worker of its own.
    Upload(Attachment),
}

fn saved(image: Image, wanted: &dyn Fn() -> bool) -> Result<images::Pending> {
    images::save(image.into_png(wanted)?, wanted).map_err(|e| match e.kind() {
        std::io::ErrorKind::Interrupted => "cancelled",
        std::io::ErrorKind::OutOfMemory => "too_large",
        _ => "clipboard",
    })
}

fn path(image: &images::Pending) -> Result<String> {
    Ok(image.path().to_str().ok_or("clipboard")?.to_owned())
}

impl Attachment {
    /// Called after releasing the clipboard. Image I/O stays on its worker.
    pub fn prepare(self, target: &Target, current: impl Fn() -> bool) -> Result<Prepared> {
        let local = match (&self, target) {
            (Self::Text(_), _) => None,
            (_, Target::Local(shell)) => Some(shell),
            (_, Target::Remote) => return Ok(Prepared::Upload(self)),
            (_, Target::Text(code)) => return Err(code),
        };
        let quoted = |shell: Option<&PasteShell>, paths: &[String]| {
            shell
                .ok_or("stale")?
                .pasted_paths(paths)
                .map(InputText::from)
                .map_err(|e| match e {
                    PathError::UnknownShell => "path_quoting",
                    PathError::Invalid => "clipboard",
                })
        };
        let (text, image) = match self {
            Self::Text(text) => (text, None),
            Self::Files(paths) => (quoted(local, &paths)?, None),
            Self::Image(image) => {
                let image = saved(image, &current)?;
                (quoted(local, &[path(&image)?])?, Some(image))
            }
        };
        Ok(Prepared::Text { text, image })
    }

    /// A picture goes at once. Files are shown to the user first.
    pub fn upload(self, uploads: &Uploads, goal: Goal) -> Result<()> {
        match self {
            Self::Text(_) => Err("stale"),
            Self::Files(paths) => uploads.ask(move |_| local_batch(&paths)),
            Self::Image(image) => uploads.send(
                move |wanted| {
                    let image = saved(image, wanted)?;
                    let mut batch = local_batch(&[path(&image)?])?;
                    // Somebody reads and types beside it. A name in use gets a number.
                    batch.items[0]
                        .name
                        .replace_range("paste-01234567".len().., ".png");
                    batch.keep = Some(Arc::new(image));
                    Ok(batch)
                },
                goal,
            ),
        }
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
        choose_image(|| Err("clipboard"), || Ok(Image::Png(vec![1]))),
        Ok(Image::Png(_))
    ));
    assert!(matches!(
        choose_image(|| Err("too_large"), || panic!("no second allocation")),
        Err("too_large")
    ));
}

#[cfg(test)]
impl Prepared {
    pub fn text(&self) -> &str {
        match self {
            Self::Text { text, .. } => text,
            Self::Upload(_) => panic!("nothing to insert yet"),
        }
    }
    pub fn into_text(self) -> InputText {
        match self {
            Self::Text { text, .. } => text,
            Self::Upload(_) => panic!("nothing to insert yet"),
        }
    }
}
