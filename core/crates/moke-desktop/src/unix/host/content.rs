// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::local_shell::PathError;
use crate::transfer::Delivery;
use crate::unix::images;
use std::path::Path;

pub(super) type Picture = Box<dyn FnOnce() -> Result<Vec<u8>> + Send>;
pub(super) enum Attachment {
    Files(Vec<String>),
    Picture(Picture),
}

pub(super) enum Content {
    Text(InputText),
    Local(crate::local_shell::PasteShell, Attachment, Option<PathBuf>),
}

impl Content {
    pub(super) async fn prepare(
        self,
        cancel: Flag,
    ) -> Result<(InputText, Option<images::Pending>)> {
        match self {
            Self::Text(text) => Ok((text, None)),
            Self::Local(shell, attachment, home) => tokio::task::spawn_blocking(move || {
                let current = || !cancel.load(Ordering::Acquire);
                if !current() {
                    return Err("cancelled");
                }
                let (paths, image) = match attachment {
                    Attachment::Files(paths) => (paths, None),
                    Attachment::Picture(encode) => {
                        let file =
                            images::save(home, &encode()?, current).map_err(|e| match e {
                                "megapixels" => "paste.megapixels",
                                "cancelled" => "cancelled",
                                _ => "paste.clipboard",
                            })?;
                        (vec![file.path.clone()], Some(file))
                    }
                };
                let text = shell.unix_paths(&paths).map_err(|e| match e {
                    PathError::UnknownShell => "drop.path_quoting",
                    PathError::Invalid => "drop.clipboard",
                })?;
                Ok((text.into(), image))
            })
            .await
            .map_err(|_| "paste.clipboard")?,
        }
    }
}

impl<W: Wake + Send + Sync + 'static> Host<W> {
    /// Encoding may take time. Capture the original destination before starting it.
    pub fn picture(
        &self,
        focus: Focus,
        encode: impl FnOnce() -> Result<Vec<u8>> + Send + 'static,
    ) -> i32 {
        if focus.question != 0 || focus.view == 0 {
            return INVALID;
        }
        self.post(Work::Drop(focus, Attachment::Picture(Box::new(encode))))
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) async fn drop_files(&mut self, c: Command) -> Result<Reply> {
        let focus = Focus {
            view: c.view,
            binding: c.args["binding"].as_u64().ok_or("invalid")?,
            attempt: c.args["attempt"].as_u64().ok_or("invalid")?,
            question: 0,
        };
        let paths = c.args["paths"]
            .as_array()
            .ok_or("invalid")?
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|p| Path::new(p).is_absolute() && !p.contains('\0'))
                    .map(str::to_owned)
                    .ok_or("invalid")
            })
            .collect::<Result<Vec<_>>>()?;
        self.input_target(focus)?;
        let _ = self
            .typed(Work::Drop(focus, Attachment::Files(paths)))
            .await;
        Ok(Reply::Now(None))
    }

    pub(super) async fn attachment(&mut self, f: Focus, item: Attachment) -> Result<Delivery> {
        let pane = self.input_target(f)?;
        if pane.transfer.is_some() {
            return Err("busy");
        }
        if pane.remote.is_some() {
            return self.offer_upload(f, item).await.map(|()| Delivery::Upload);
        }
        let local = pane.paste_shell.clone().ok_or("stale")?;
        let cancel = self.shared.paste(f);
        self.paste(
            f,
            Content::Local(local, item, self.isolated_home.clone()),
            cancel,
        )
        .map(|()| Delivery::Inline)
    }
}
