// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gdk::{Key, ModifierType as M};
use moke_desktop::file_panel::host::Content;
use presentation::Menu;

pub(super) struct Preview {
    pub page: gtk::Box,
    pub key: RefCell<Value>,
    pub revision: Cell<u64>,
    pub changed: Cell<bool>,
    pub wrapped: Cell<bool>,
    pub text: gtk::TextView,
    pub more: gtk::Button,
    breaks: RefCell<Vec<i32>>,
    id: Cell<Option<u64>>,
    generation: Cell<u64>,
    name: gtk::Label,
    detail: gtk::Label,
    back: gtk::Button,
    external: gtk::Button,
    reload: gtk::Button,
    pub(super) search: gtk::SearchEntry,
    image_scroll: gtk::ScrolledWindow,
    surface: gtk::Stack,
    pub(super) picture: gtk::Picture,
    decoding: RefCell<Option<std::sync::Arc<()>>>,
    pub(super) message: gtk::Label,
    open: gtk::Button,
    download: gtk::Button,
}

impl Preview {
    pub fn new() -> Self {
        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        let bar = gtk::Box::builder()
            .spacing(4)
            .margin_start(6)
            .margin_end(6)
            .build();
        let name = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .build();
        let back = tool("go-previous-symbolic", "back");
        let external = tool("adw-external-link-symbolic", "external");
        let more = tool("view-more-symbolic", "more");
        bar.append(&back);
        bar.append(&name);
        bar.append(&external);
        bar.append(&more);
        page.append(&bar);
        let row = gtk::Box::builder()
            .spacing(4)
            .margin_start(10)
            .margin_end(6)
            .build();
        let detail = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .build();
        let reload = tool("view-refresh-symbolic", "reload");
        row.append(&detail);
        row.append(&reload);
        page.append(&row);
        let search = gtk::SearchEntry::builder()
            .placeholder_text(label("find"))
            .margin_start(10)
            .margin_end(10)
            .visible(false)
            .build();
        page.append(&search);
        let surface = gtk::Stack::builder()
            .vexpand(true)
            .hhomogeneous(false)
            .vhomogeneous(false)
            .build();
        let text = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(true)
            .monospace(true)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(10)
            .right_margin(10)
            .build();
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .focusable(true)
            .build();
        picture.update_property(&[gtk::accessible::Property::Label(label("zoom"))]);
        let info = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .valign(gtk::Align::Center)
            .margin_start(12)
            .margin_end(12)
            .build();
        info.append(
            &gtk::Image::builder()
                .icon_name("text-x-generic-symbolic")
                .pixel_size(42)
                .build(),
        );
        let message = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        let open = gtk::Button::builder()
            .label(label("external"))
            .halign(gtk::Align::Center)
            .build();
        let download = gtk::Button::builder()
            .label(label("download"))
            .halign(gtk::Align::Center)
            .build();
        info.append(&message);
        info.append(&open);
        info.append(&download);
        surface.add_named(&info, Some("info"));
        let image_scroll = gtk::ScrolledWindow::builder().child(&picture).build();
        surface.add_named(&image_scroll, Some("image"));
        // TextView is itself scrollable. A viewport around the entire
        // stack would force it to lay out the whole document.
        let document = gtk::ScrolledWindow::builder().child(&text).build();
        surface.add_named(&document, Some("text"));
        page.append(&surface);
        Self {
            page,
            key: Default::default(),
            revision: Default::default(),
            changed: Default::default(),
            wrapped: Default::default(),
            text,
            more,
            breaks: Default::default(),
            id: Default::default(),
            generation: Default::default(),
            name,
            detail,
            back,
            external,
            reload,
            search,
            image_scroll,
            surface,
            picture,
            decoding: Default::default(),
            message,
            open,
            download,
        }
    }
    pub fn install(&self, p: &Rc<Files>) {
        for (button, op) in [
            (&self.external, "external"),
            (&self.open, "external"),
            (&self.download, "download"),
            (&self.reload, "reload"),
        ] {
            button.connect_clicked(glib::clone!(
                #[weak]
                p,
                move |_| p.action(op, &p.target(Menu::Preview))
            ));
        }
        self.back.connect_clicked(glib::clone!(
            #[weak]
            p,
            move |_| {
                p.send("back", json!({}));
            }
        ));
        self.more.connect_clicked(glib::clone!(
            #[weak]
            p,
            move |_| p.popup(Menu::Preview, None)
        ));
        self.search.connect_search_changed(glib::clone!(
            #[weak]
            p,
            move |_| p.preview.search_next(false)
        ));
        self.search.connect_activate(glib::clone!(
            #[weak]
            p,
            move |_| p.preview.search_next(true)
        ));
        self.search.connect_stop_search(glib::clone!(
            #[weak]
            p,
            move |_| p.preview.close_search()
        ));
        let tap = gtk::GestureClick::new();
        tap.connect_released(glib::clone!(
            #[weak]
            p,
            move |_, _, _, _| p.preview.zoom()
        ));
        self.picture.add_controller(tap);
    }
    pub fn reset(&self) {
        self.generation.set(self.generation.get() + 1);
        self.decoding.take();
        self.key.take();
        self.id.take();
        self.breaks.take();
        self.changed.set(false);
        self.search.set_visible(false);
        self.search.set_text("");
        self.text.buffer().set_text("");
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.fit(true);
        self.wrapped.set(false);
        self.text.set_wrap_mode(gtk::WrapMode::None);
        self.surface.set_visible_child_name("info");
    }
    pub fn active(&self) -> bool {
        !self.key.borrow().is_null()
    }
    pub(super) fn showing(&self, kind: &str) -> bool {
        self.surface.visible_child_name().as_deref() == Some(kind)
    }
    pub fn is_text(&self) -> bool {
        self.showing("text")
    }
    pub fn focus(&self) {
        if self.is_text() {
            self.text.grab_focus();
        } else if self.showing("image") {
            self.picture.grab_focus();
        } else {
            self.back.grab_focus();
        }
    }
    pub fn wrap(&self) {
        let wrap = !self.wrapped.get();
        self.wrapped.set(wrap);
        self.text.set_wrap_mode(if wrap {
            gtk::WrapMode::WordChar
        } else {
            gtk::WrapMode::None
        });
    }
    fn fit(&self, fit: bool) {
        let alignment = if fit {
            gtk::Align::Fill
        } else {
            gtk::Align::Center
        };
        self.picture.set_halign(alignment);
        self.picture.set_valign(alignment);
        self.picture.set_can_shrink(fit);
        self.image_scroll.vadjustment().set_value(0.);
        self.image_scroll.hadjustment().set_value(0.);
    }
    fn zoom(&self) {
        self.fit(!self.picture.can_shrink());
        self.picture.grab_focus();
    }
    pub fn find(&self) {
        self.search.set_visible(true);
        self.search.grab_focus();
        self.search.select_region(0, -1);
    }
    pub(super) fn close_search(&self) {
        self.search.set_visible(false);
        self.focus()
    }
    fn search_next(&self, next: bool) {
        let query = self.search.text();
        if query.is_empty() || !self.search.is_visible() {
            return;
        }
        let buffer = self.text.buffer();
        // GtkTextIter searches a paragraph at a time even for hidden
        // newlines. Search the original string and map the hit back.
        let breaks = self.breaks.borrow();
        let plain = if breaks.is_empty() {
            buffer.clone()
        } else {
            let source = gtk::TextBuffer::new(None);
            let (a, b) = buffer.bounds();
            source.set_text(&buffer.text(&a, &b, false));
            source
        };
        let from = buffer
            .selection_bounds()
            .filter(|_| next)
            .map_or(0, |(_, b)| {
                let end = b.offset();
                end - breaks.partition_point(|&at| at < end) as i32
            });
        let find = |at: gtk::TextIter| {
            at.forward_search(&query, gtk::TextSearchFlags::CASE_INSENSITIVE, None)
        };
        if let Some((a, b)) = find(plain.iter_at_offset(from)).or_else(|| find(plain.start_iter()))
        {
            let position = |it: gtk::TextIter, start: bool| {
                let mut pos = it.offset();
                for &at in breaks.iter() {
                    if at > pos || (at == pos && !start) {
                        break;
                    }
                    pos += 1;
                }
                buffer.iter_at_offset(pos)
            };
            let mut hit = position(a, true);
            buffer.select_range(&hit, &position(b, false));
            self.text.scroll_to_iter(&mut hit, 0.05, false, 0., 0.);
        }
    }

    pub fn handle(&self, p: &Rc<Files>, key: Key, mods: M) -> bool {
        if key.to_lower() == Key::f && mods == M::CONTROL_MASK && self.is_text() {
            self.find();
            return true;
        }
        if self.search.focus_child().is_some() {
            return false;
        }
        if mods.is_empty() && matches!(key, Key::Escape | Key::space) {
            if key == Key::space && !p.pressed(key) {
                return true;
            }
            if self.search.is_visible() {
                self.close_search()
            } else {
                p.send("back", json!({}));
            }
            return true;
        }
        if mods.is_empty() && key == Key::Return && self.picture.has_focus() {
            self.zoom();
            return true;
        }
        false
    }
    fn info(&self, note: &str, actions: bool, remote: bool) {
        self.surface.set_visible_child_name("info");
        self.message.set_label(note);
        self.open.set_visible(actions);
        self.download.set_visible(actions && remote);
    }
    pub fn receive(&self, p: &Rc<Files>, view: u64, data: Value) {
        let Some(ui) = p.ui.upgrade() else { return };
        let focus = p.inside();
        if data["closed"] == true {
            self.reset();
            p.pages.set_visible_child_name("browse");
            if focus {
                p.focus()
            }
            return;
        }
        let first = !self.active();
        if first {
            self.key.replace(data["key"].clone());
            self.revision.set(p.model.borrow().revision);
            p.pages.set_visible_child_name("preview");
            if focus {
                self.back.grab_focus();
            }
        }
        self.name.set_label(text(&data["name"]));
        self.name.set_tooltip_text(Some(text(&data["name"])));
        let changed = data["changed"] == true;
        self.changed.set(changed);
        let remote = p.model.borrow().location["source"] == "remote";
        let available = !p.model.borrow().disconnected();
        self.external.set_sensitive(available && !changed);
        self.open.set_sensitive(available && !changed);
        self.download.set_sensitive(available && !changed);
        self.reload.set_visible(available && changed);
        let line = &data["line"];
        let mut detail = vec![];
        for part in line["parts"].as_array().into_iter().flatten() {
            if let Some(value) = part["text"].as_str() {
                detail.push(value.to_owned())
            } else if let Some(date) = part["date"]
                .as_i64()
                .and_then(|n| glib::DateTime::from_unix_local(n).ok())
                .and_then(|d| d.format("%x %H:%M").ok())
            {
                detail.push(date.to_string())
            }
        }
        let info = detail.join(text(&line["separator"]));
        self.detail.set_label(&info);
        self.detail.set_tooltip_text(Some(&info));
        if data["confirm"].is_object() {
            p.answer_later(view, data["confirm"].clone())
        }
        let Some(id) = data["content"].as_u64() else {
            if let Some(error) = data["error"]["text"].as_str() {
                self.info(error, false, remote)
            } else if first {
                self.info(message("files.loading"), false, remote)
            }
            return;
        };
        if self.id.get() == Some(id) {
            return;
        }
        let Some(content) = ui.host.file_content(view, id) else {
            return;
        };
        self.id.set(Some(id));
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.decoding.take();

        match content {
            Content::Text {
                bytes, encoding, ..
            } => {
                self.surface.set_visible_child_name("text");
                let tag = gtk::TextTag::builder()
                    .font_desc(&crate::paint::text_font(
                        &self.text.pango_context(),
                        ui.pane().screen.grid().font_size,
                    ))
                    .build();
                self.breaks.take();
                let stops: Vec<usize> =
                    serde_json::from_value(data["breaks"].clone()).unwrap_or_default();
                let newline = gtk::TextTag::builder().invisible(true).build();
                let buffer = gtk::TextBuffer::new(None);
                buffer.tag_table().add(&newline);
                buffer.tag_table().add(&tag);
                self.text.set_buffer(Some(&buffer));
                if first && focus || self.back.has_focus() {
                    self.text.grab_focus();
                }
                let weak = Rc::downgrade(p);
                glib::spawn_future_local(async move {
                    let Ok(text) = gio::spawn_blocking(move || {
                        presentation::preview_text(&bytes, encoding).into_owned()
                    })
                    .await
                    else {
                        return;
                    };
                    let mut rest = text.as_str();
                    let mut stops = stops.into_iter().peekable();
                    while !rest.is_empty() {
                        let Some(p) = weak.upgrade().filter(|p| {
                            p.preview.generation.get() == generation && p.sent.get() == view
                        }) else {
                            return;
                        };
                        let n = rest.floor_char_boundary(rest.len().min(32768));
                        let end = text.len() - rest.len() + n;
                        let mut start = end - n;
                        // Hidden separators bound Pango's paragraph size
                        // but are omitted from both plain-text clipboards.
                        while let Some(stop) = stops.next_if(|&at| at <= end) {
                            buffer.insert_with_tags(
                                &mut buffer.end_iter(),
                                &text[start..stop],
                                &[&tag],
                            );
                            p.preview.breaks.borrow_mut().push(buffer.char_count());
                            buffer.insert_with_tags(&mut buffer.end_iter(), "\n", &[&newline]);
                            start = stop;
                        }
                        if start < end {
                            buffer.insert_with_tags(
                                &mut buffer.end_iter(),
                                &text[start..end],
                                &[&tag],
                            );
                        }
                        drop(p);
                        if rest.len() == text.len() {
                            buffer.place_cursor(&buffer.start_iter())
                        }
                        rest = &rest[n..];
                        if !rest.is_empty() {
                            glib::timeout_future(std::time::Duration::from_millis(1)).await
                        }
                    }
                });
            }
            Content::Info => self.info(text(&data["note"]), true, remote),
            other => self.picture(p, view, generation, other, remote),
        }
    }

    fn picture(&self, p: &Rc<Files>, view: u64, generation: u64, content: Content, remote: bool) {
        use crate::picture::{Source, load};
        let source = match content {
            Content::Image(data) => Some(Source::Memory(data)),
            Content::Stored(token) => {
                p.ui.upgrade()
                    .and_then(|ui| ui.host.file_copy(view, token))
                    .map(Source::Stored)
            }
            _ => None,
        };
        let weak = Rc::downgrade(p);
        let ticket = std::sync::Arc::new(());
        let current = std::sync::Arc::downgrade(&ticket);
        self.decoding.replace(Some(ticket));
        glib::spawn_future_local(async move {
            let pixels =
                gio::spawn_blocking(move || source.and_then(|source| load(source, current)))
                    .await
                    .ok()
                    .flatten();
            let Some(p) = weak
                .upgrade()
                .filter(|p| p.sent.get() == view && p.preview.generation.get() == generation)
            else {
                return;
            };
            let this = &p.preview;
            this.decoding.take();
            let Some(frame) = pixels else {
                this.info(label("imageError"), true, remote);
                return;
            };
            let (channels, format) = if frame.alpha {
                (4, gdk::MemoryFormat::R8g8b8a8)
            } else {
                (3, gdk::MemoryFormat::R8g8b8)
            };
            let bytes = glib::Bytes::from_owned(frame.bytes);
            let texture = gdk::MemoryTexture::new(
                frame.width,
                frame.height,
                format,
                &bytes,
                frame.width as usize * channels,
            );
            this.picture.set_paintable(Some(&texture));
            this.fit(true);
            this.surface.set_visible_child_name("image");
            if this.back.has_focus() {
                this.focus()
            }
        });
    }
}
