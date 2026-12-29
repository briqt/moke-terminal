// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{input, paint::Grid, window::Window};
use gtk::{gdk, gio, glib, prelude::*, subclass::prelude::*};
use moke_desktop::unix::host::{Focus, Image};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::{Rc, Weak},
};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Terminal {
        pub(super) grid: RefCell<Option<Rc<Grid>>>,
        pub(super) owner: OnceCell<Weak<Window>>,
        pub(super) image: RefCell<Option<Image>>,
        pub(super) accepted: Cell<Option<Focus>>,
        pub(super) im: RefCell<Option<gtk::IMMulticontext>>,
        pub(super) preedit: RefCell<String>,
        pub(super) paste: RefCell<Option<gio::Cancellable>>,
        pub(super) presented: Cell<Option<(Focus, u64)>>,
        pub(super) selection: Cell<Option<(u64, u64)>>,
        pub(super) crop: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Terminal {
        const NAME: &'static str = "MokeTerminal";
        type Type = super::Terminal;
        type ParentType = gtk::Widget;
    }
    impl ObjectImpl for Terminal {
        fn dispose(&self) {
            self.obj().discard();
        }
    }
    impl WidgetImpl for Terminal {
        fn snapshot(&self, out: &gtk::Snapshot) {
            let widget = self.obj();
            let (w, h) = (widget.width(), widget.height());
            let slot = self.image.borrow();
            if let Some(image) = slot.as_ref() {
                let owner = widget.owner();
                let query = owner.as_ref().and_then(|w| w.find_query());
                let crop = f64::from(image.crop) / f64::from(widget.scale_factor());
                self.crop.set(crop);
                widget
                    .grid()
                    .paint(out, image, (w, h), &widget.composed(), crop, query);
                let focus = Focus {
                    view: image.view,
                    binding: image.binding,
                    attempt: image.attempt,
                    question: widget.focus().map_or(0, |f| f.question),
                };
                let stamp = Some((focus, image.serial));
                if self.presented.replace(stamp) != stamp
                    && let Some(owner) = owner
                {
                    self.selection.set(image.selection);
                    owner.retire_selection(image.selection);
                    owner.host.presented(image.binding, image.serial);
                }
            } else {
                out.append_color(
                    &gtk::gdk::RGBA::BLACK,
                    &gtk::graphene::Rect::new(0., 0., w as f32, h as f32),
                );
            }
        }
    }
}
glib::wrapper! {
    pub struct Terminal(ObjectSubclass<imp::Terminal>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Terminal {
    pub fn new() -> Self {
        let view: Self = glib::Object::builder()
            .property("focusable", true)
            .property("hexpand", true)
            .property("vexpand", true)
            .build();
        view.set_overflow(gtk::Overflow::Hidden);
        view.imp().grid.replace(Some(Rc::new(Grid::new(&view, 21))));
        view
    }
    pub fn install(&self, owner: &Rc<Window>) {
        self.imp().owner.set(Rc::downgrade(owner)).unwrap();
        self.connect_scale_factor_notify(Self::resize);
        self.connect_has_focus_notify(|view| view.sync_im());
        input::install(self);
    }
    pub fn grid(&self) -> Rc<Grid> {
        self.imp().grid.borrow().as_ref().unwrap().clone()
    }
    pub fn set_font(&self, size: i32) {
        if self.grid().font_size != size {
            self.imp()
                .grid
                .replace(Some(Rc::new(Grid::new(self, size))));
            self.resize();
            self.cursor();
            self.queue_draw();
        }
    }
    pub fn owner(&self) -> Option<Rc<Window>> {
        self.imp().owner.get()?.upgrade()
    }
    pub fn resize(&self) {
        if self.width() > 0
            && self.height() > 0
            && let Some(owner) = self.owner()
        {
            owner.resize(
                self.grid()
                    .size(self.width(), self.height(), self.scale_factor()),
            );
        }
    }
    #[cfg(test)]
    pub fn has_colors(&self, id: &str, high: bool) -> bool {
        let table = moke_desktop::colors::palette(id, "").table();
        self.imp()
            .image
            .borrow()
            .as_ref()
            .is_some_and(|i| i.high_contrast == high && i.frame.colors == table)
    }
    #[cfg(test)]
    pub fn reading_clipboard(&self) -> bool {
        self.imp().paste.borrow().is_some()
    }
    #[cfg(test)]
    pub fn fitted(&self) -> bool {
        let size = self
            .grid()
            .size(self.width(), self.height(), self.scale_factor());
        self.imp()
            .image
            .borrow()
            .as_ref()
            .is_some_and(|i| i.frame.size.cols == size.cols && i.frame.size.rows == size.rows)
    }
    pub fn clear(&self) {
        self.accept(None);
        self.imp().presented.take();
        self.imp().selection.take();
        self.imp().crop.set(0.);
        self.imp().image.take();
        self.queue_draw();
    }
    pub fn set_image(&self, image: Image) {
        self.imp().image.replace(Some(image));
        self.cursor();
        self.queue_draw();
    }
    pub fn history_page(&self) -> Option<i32> {
        let slot = self.imp().image.borrow();
        let image = slot.as_ref()?;
        (!image.frame.alternate).then_some(i32::from(image.frame.size.rows))
    }
    pub fn top_occupied(&self, top: i32, bottom: i32) -> bool {
        let slot = self.imp().image.borrow();
        let Some(image) = slot.as_ref() else {
            return false;
        };
        let frame = &image.frame;
        let h = self.grid().height;
        let offset = crate::paint::PAD - i32::from(image.crop) / self.scale_factor();
        let overlaps = |row: i32| {
            let y = offset + row * h;
            y < bottom && y + h > top
        };
        if frame.visible && overlaps(frame.cursor.row - frame.first) {
            return true;
        }
        frame
            .rows
            .iter()
            .rposition(|row| row.cells.iter().any(|c| !c.text.trim().is_empty()))
            .is_some_and(|n| overlaps(n as i32))
    }
    fn cursor(&self) {
        if let Some(im) = self.context()
            && let Some(image) = self.imp().image.borrow().as_ref()
        {
            let mut cursor = self.grid().cursor(&image.frame);
            cursor.set_y(cursor.y() - (i32::from(image.crop) / self.scale_factor()));
            im.set_cursor_location(&cursor);
        }
    }
    pub fn focus(&self) -> Option<Focus> {
        self.imp().accepted.get()
    }
    pub fn accept(&self, f: Option<Focus>) {
        if self.focus() != f {
            self.discard();
            self.imp().accepted.set(f);
        }
        self.sync_im();
    }
    pub fn context(&self) -> Option<gtk::IMMulticontext> {
        self.imp().im.borrow().clone()
    }
    /// A server asks here. Nothing that is typed may be seen, nor learned by an input method.
    pub fn asked(&self) -> bool {
        self.focus().is_some_and(|f| f.question != 0)
    }
    /// What an input method holds back, as far as it may be seen.
    pub fn composed(&self) -> String {
        if self.asked() {
            return String::new();
        }
        self.imp().preedit.borrow().clone()
    }
    pub fn composing(&self) -> bool {
        !self.imp().preedit.borrow().is_empty()
    }
    pub fn preedit(&self, text: &str) {
        self.imp().preedit.replace(text.to_owned());
        self.cursor();
        self.queue_draw();
    }
    pub fn presented(&self) -> Option<u64> {
        let (focus, serial) = self.imp().presented.get()?;
        (focus == self.focus()?).then_some(serial)
    }
    pub fn crop(&self) -> f64 {
        self.imp().crop.get()
    }
    pub fn tracks_motion(&self) -> bool {
        self.imp()
            .image
            .borrow()
            .as_ref()
            .is_some_and(|i| i.frame.modes.any_motion)
    }
    pub fn selection(&self) -> Option<(u64, u64)> {
        self.imp().selection.get()
    }

    // Only the host can authorize a primary paste, against a displayed frame.
    pub fn paste(&self, primary: Option<u64>) {
        let Some(focus) = self.focus() else {
            return;
        };
        if !self.has_focus() {
            return;
        }
        let clipboard = match primary {
            None => self.clipboard(),
            Some(_)
                if primary == self.presented() && self.settings().is_gtk_enable_primary_paste() =>
            {
                self.primary_clipboard()
            }
            _ => return,
        };
        let remote = self.owner().is_some_and(|w| w.remote_session(focus));
        let formats = clipboard.formats();
        if remote
            && (formats.contain_mime_type("x-special/gnome-copied-files")
                || formats.contain_mime_type("application/vnd.portal.filetransfer"))
        {
            return;
        }
        self.discard();
        self.sync_im();
        let Some(context) = self.context() else {
            return;
        };
        let cancel = gio::Cancellable::new();
        self.imp().paste.replace(Some(cancel.clone()));
        let changed = clipboard.connect_changed(glib::clone!(
            #[weak]
            cancel,
            move |_| cancel.cancel()
        ));
        let view = self.downgrade();
        let source = clipboard.clone();
        let request = cancel.clone();
        let finish = move |text: Option<glib::GString>| {
            source.disconnect(changed);
            let Some(view) = view.upgrade() else {
                return;
            };
            if view.imp().paste.borrow().as_ref() != Some(&request) {
                return;
            }
            view.imp().paste.take();
            if !request.is_cancelled()
                && view.focus() == Some(focus)
                && view.context().as_ref() == Some(&context)
                && (primary.is_none() || primary == view.presented())
                && let Some(text) = text
                && let Some(window) = view.owner()
            {
                window.text(focus, &text, true);
            }
        };
        // File managers may also advertise local paths as plain text.
        // Inspect the typed offer before allowing its text onto a remote PTY.
        if remote
            && (formats.contains_type(gdk::FileList::static_type())
                || formats.contain_mime_type("text/uri-list"))
        {
            let board = clipboard.clone();
            let request = cancel.clone();
            clipboard.read_value_async(
                gdk::FileList::static_type(),
                glib::Priority::DEFAULT,
                Some(&cancel),
                move |value| {
                    let urls = value
                        .ok()
                        .and_then(|v| v.get::<gdk::FileList>().ok())
                        .is_some_and(|list| {
                            let files = list.files();
                            !files.is_empty()
                                && files
                                    .iter()
                                    .all(|f| !f.is_native() && !f.has_uri_scheme("file"))
                        });
                    if urls && !request.is_cancelled() {
                        board.read_text_async(Some(&request), move |result| {
                            finish(result.ok().flatten())
                        });
                    } else {
                        finish(None);
                    }
                },
            );
        } else {
            clipboard.read_text_async(Some(&cancel), move |result| finish(result.ok().flatten()));
        }
    }

    fn discard(&self) {
        if let Some(cancel) = self.imp().paste.take() {
            cancel.cancel();
        }
        // A reset can synchronously commit. Retire the context before calling it.
        if let Some(im) = self.imp().im.take() {
            im.focus_out();
            im.reset();
            im.set_client_widget(gtk::Widget::NONE);
        }
        self.preedit("");
    }
    pub fn sync_im(&self) {
        if !self.has_focus()
            || self.owner().is_none_or(|w| !w.window.is_active())
            || self.focus().is_none()
        {
            self.discard();
            return;
        }
        if self.context().is_some() {
            return;
        }
        let im = gtk::IMMulticontext::new();
        if self.asked() {
            im.set_input_purpose(gtk::InputPurpose::Password);
        }
        im.set_client_widget(Some(self));
        im.connect_preedit_changed(glib::clone!(
            #[weak(rename_to=view)]
            self,
            move |im| {
                if view.context().as_ref() == Some(im) {
                    view.preedit(&im.preedit_string().0);
                }
            }
        ));
        im.connect_commit(glib::clone!(
            #[weak(rename_to=view)]
            self,
            move |im, text| {
                if view.context().as_ref() == Some(im)
                    && let (Some(w), Some(f)) = (view.owner(), view.focus())
                {
                    view.preedit("");
                    w.text(f, text, false);
                }
            }
        ));
        self.imp().im.replace(Some(im.clone()));
        im.focus_in();
        self.cursor();
    }

    #[cfg(test)]
    pub fn output(&self) -> String {
        self.imp()
            .image
            .borrow()
            .iter()
            .flat_map(|i| &i.frame.rows)
            .flat_map(|r| &r.cells)
            .map(|c| c.text.as_str())
            .collect()
    }
}
