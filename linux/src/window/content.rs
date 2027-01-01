// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::{
    paste::{Format, MAX_PIXELS, preferred},
    unix::host::ClipboardData,
};

pub(crate) enum Offer {
    InvalidFile,
    Text(glib::GString),
    Files(gdk::FileList),
    Picture(gdk::Texture),
}

/// A file manager can advertise its local names as text. Only a list
/// consisting entirely of non-file URIs may fall back to plain text.
pub(crate) fn read(
    board: &gdk::Clipboard,
    cancel: &gio::Cancellable,
    done: impl FnOnce(Option<Offer>) + 'static,
) {
    let formats = board.formats();
    let files = formats.contains_type(gdk::FileList::static_type())
        || [
            "text/uri-list",
            "x-special/gnome-copied-files",
            "application/vnd.portal.filetransfer",
        ]
        .iter()
        .any(|m| formats.contain_mime_type(m));
    let format = preferred(|format| match format {
        Format::Text => {
            !files
                && (formats.contains_type(String::static_type())
                    || formats
                        .mime_types()
                        .iter()
                        .any(|m| m.starts_with("text/plain")))
        }
        Format::Files => files,
        Format::Image => {
            formats.contains_type(gdk::Texture::static_type())
                || formats.mime_types().iter().any(|m| m.starts_with("image/"))
        }
    });
    match format {
        Some(Format::Text) => board.read_text_async(Some(cancel), move |v| {
            done(v.ok().flatten().map(Offer::Text))
        }),
        Some(Format::Image) => board.read_texture_async(Some(cancel), move |v| {
            done(v.ok().flatten().map(Offer::Picture))
        }),
        Some(Format::Files) => {
            let source = board.clone();
            let request = cancel.clone();
            board.read_value_async(
                gdk::FileList::static_type(),
                glib::Priority::DEFAULT,
                Some(cancel),
                move |v| {
                    let Some(list) = v.ok().and_then(|v| v.get::<gdk::FileList>().ok()) else {
                        done(Some(Offer::InvalidFile));
                        return;
                    };
                    let files = list.files();
                    if !files.is_empty()
                        && files
                            .iter()
                            .all(|f| !f.is_native() && !f.has_uri_scheme("file"))
                    {
                        source.read_text_async(Some(&request), move |text| {
                            done(text.ok().flatten().map(Offer::Text))
                        });
                    } else {
                        done(Some(Offer::Files(list)));
                    }
                },
            );
        }
        None => done(None),
    }
}

impl PaneView {
    pub(super) fn install_drop(self: &Rc<Self>) {
        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        target.set_types(&[gdk::FileList::static_type(), gdk::Texture::static_type()]);
        target.connect_drop(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            false,
            move |_, value, _, _| {
                let Some(f) = ui.screen.focus().filter(|f| f.question == 0) else {
                    return false;
                };
                let offer = value
                    .get::<gdk::FileList>()
                    .ok()
                    .map(Offer::Files)
                    .or_else(|| value.get::<gdk::Texture>().ok().map(Offer::Picture));
                let Some(offer) = offer else { return false };
                ui.activate();
                if !ui.current() || ui.screen.focus() != Some(f) {
                    return false;
                }
                ui.screen.grab_focus();
                ui.receive_offer(f, offer)
            }
        ));
        self.screen.add_controller(target);
    }

    pub(crate) fn start_read(&self, f: Focus) -> Option<u64> {
        let id = self.owner.upgrade()?.next();
        self.submitted(self.host.begin_read(f, id)).then_some(id)
    }

    pub(crate) fn receive_offer(&self, f: Focus, offer: Offer) -> bool {
        if self.screen.focus() != Some(f) || f.question != 0 {
            return false;
        }
        match offer.data() {
            Ok(ClipboardData::Files(paths))=>self.request(json!({"op":"dropFiles","view":f.view,"attempt":f.attempt,"binding":f.binding,"paths":paths})).is_some(),
            Ok(ClipboardData::Picture(encode))=>self.submitted(self.host.picture(f,encode)),
            Ok(ClipboardData::Text(_))=>false,
            Err(code)=>{self.report_session(f.view,code);false}
        }
    }
}

impl Offer {
    pub(crate) fn data(self) -> Result<ClipboardData, &'static str> {
        match self {
            Offer::InvalidFile => Err("drop.clipboard"),
            Offer::Text(text) => Ok(ClipboardData::Text(text.to_string().into())),
            Offer::Files(list) => {
                let paths: Option<Vec<_>> = list
                    .files()
                    .iter()
                    .map(|file| {
                        if !file.is_native() {
                            return None;
                        }
                        file.path()?.into_os_string().into_string().ok()
                    })
                    .collect();
                paths
                    .filter(|p| !p.is_empty())
                    .map(ClipboardData::Files)
                    .ok_or("drop.clipboard")
            }
            Offer::Picture(texture) => Ok(ClipboardData::Picture(Box::new(move || {
                let pixels = i64::from(texture.width()) * i64::from(texture.height());
                if pixels > MAX_PIXELS as i64 {
                    return Err("paste.megapixels");
                }
                Ok(texture.save_to_png_bytes().as_ref().to_vec())
            }))),
        }
    }
}
