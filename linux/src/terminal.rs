// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{input, paint::Grid, window::PaneView};
use gtk::{gio, glib, prelude::*, subclass::prelude::*};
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
        pub(super) fonts: OnceCell<gio::Settings>,
        pub(super) owner: OnceCell<Weak<PaneView>>,
        pub(super) image: RefCell<Option<Image>>,
        pub(super) accepted: Cell<Option<Focus>>,
        pub(super) im: RefCell<Option<gtk::IMMulticontext>>,
        pub(super) preedit: RefCell<String>,
        pub(super) paste: RefCell<Vec<gio::Cancellable>>,
        pub(super) presented: Cell<Option<(Focus, u64)>>,
        pub(super) selection: Cell<Option<(u64, u64)>>,
        pub(super) crop: Cell<f64>,
        #[cfg(test)]
        pub(super) draws: Cell<u64>,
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
            #[cfg(test)]
            self.draws.set(self.draws.get() + 1);
            let widget = self.obj();
            let (w, h) = (widget.width(), widget.height());
            let slot = self.image.borrow();
            if let Some(image) = slot.as_ref() {
                let owner = widget.owner();
                let query = owner.as_ref().and_then(|w| w.find_query());
                let crop = f64::from(image.crop) / f64::from(widget.scale_factor());
                self.crop.set(crop);
                widget.grid().paint(
                    out,
                    image,
                    (w, h),
                    &widget.composed(),
                    crop,
                    (
                        query,
                        widget.has_focus()
                            && owner
                                .as_ref()
                                .is_some_and(|p| p.current() && p.window.is_active()),
                    ),
                );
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
            .property("accessible-role", gtk::AccessibleRole::Terminal)
            .property("focusable", true)
            .property("hexpand", true)
            .property("vexpand", true)
            .build();
        view.set_overflow(gtk::Overflow::Hidden);
        view.imp().grid.replace(Some(Rc::new(Grid::new(&view, 21))));
        view
    }
    pub(crate) fn install(&self, owner: &Rc<PaneView>) {
        self.imp().owner.set(Rc::downgrade(owner)).unwrap();
        self.connect_scale_factor_notify(|view| view.rebuild_grid(view.grid().font_size));
        if let Some(settings) = crate::paint::desktop_fonts() {
            settings.connect_changed(
                Some(crate::paint::MONOSPACE),
                glib::clone!(
                    #[weak(rename_to = view)]
                    self,
                    move |_, _| view.rebuild_grid(view.grid().font_size)
                ),
            );
            let _ = self.imp().fonts.set(settings);
        }
        self.connect_has_focus_notify(|view| {
            if view.has_focus()
                && let Some(owner) = view.owner()
            {
                owner.activate();
            }
            view.sync_im();
            view.queue_draw();
        });
        input::install(self);
    }
    pub fn grid(&self) -> Rc<Grid> {
        self.imp().grid.borrow().as_ref().unwrap().clone()
    }
    pub fn set_font(&self, size: i32) {
        if self.grid().font_size != size {
            self.rebuild_grid(size);
        }
    }
    fn rebuild_grid(&self, size: i32) {
        self.imp()
            .grid
            .replace(Some(Rc::new(Grid::new(self, size))));
        self.resize();
        self.cursor();
        self.queue_draw();
    }
    pub(crate) fn owner(&self) -> Option<Rc<PaneView>> {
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
    pub fn reading_clipboard(&self) -> bool {
        !self.imp().paste.borrow().is_empty()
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
    #[cfg(test)]
    pub fn draws(&self) -> u64 {
        self.imp().draws.get()
    }

    pub(crate) fn paper(&self) -> Option<[u8; 3]> {
        self.imp()
            .image
            .borrow()
            .as_ref()
            .map(|image| crate::paint::paper(&image.frame))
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
    /// Whether a strip that reaches so far belongs at the bottom, out of the way of the line that
    /// somebody follows. `was` is its place while it is shown. None before there is a picture.
    pub fn strip_below(&self, reach: i32, was: Option<bool>, prefer_bottom: bool) -> Option<bool> {
        use moke_desktop::notice::{Rows, Watched, below};
        let slot = self.imp().image.borrow();
        let scale = self.scale_factor();
        let crop = slot.as_ref().map_or(0, |i| i32::from(i.crop));
        let watched = match slot.as_ref() {
            Some(i) => Watched::new(&i.frame, crop > 0),
            None if prefer_bottom => Watched::default(),
            None => return None,
        };
        let rows = Rows {
            height: self.height() * scale,
            top: crate::paint::PAD * scale - crop,
            cell: self.grid().height * scale,
        };
        Some(below(watched, rows, reach * scale, was, prefer_bottom))
    }
    pub fn cursor_rect(&self) -> Option<gtk::gdk::Rectangle> {
        let slot = self.imp().image.borrow();
        let image = slot.as_ref()?;
        let mut cursor = self.grid().cursor(&image.frame);
        cursor.set_y(cursor.y() - i32::from(image.crop) / self.scale_factor());
        Some(cursor)
    }
    fn cursor(&self) {
        if let Some(im) = self.context()
            && let Some(cursor) = self.cursor_rect()
        {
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
        if let Some(owner) = self.owner()
            && let Some(f) = self.focus()
            && f.question == 0
        {
            owner.host.composing(f, !text.is_empty());
        }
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
        if let Some(owner) = self.owner() {
            owner.clipboard_changed();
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
        if self.composing() {
            self.discard();
            self.sync_im();
        }
        let Some(owner) = self.owner() else { return };
        let Some(ticket) = owner.start_read(focus) else {
            return;
        };
        let cancel = gio::Cancellable::new();
        self.imp().paste.borrow_mut().push(cancel.clone());
        let timeout = cancel.downgrade();
        glib::timeout_add_local_once(std::time::Duration::from_secs(9), move || {
            if let Some(request) = timeout.upgrade() {
                request.cancel();
            }
        });
        let changed = clipboard.connect_changed(glib::clone!(
            #[weak]
            cancel,
            move |_| cancel.cancel()
        ));
        let view = self.downgrade();
        let source = clipboard.clone();
        let request = cancel.clone();
        let finish = move |offer: Option<crate::window::content::Offer>| {
            source.disconnect(changed);
            let Some(view) = view.upgrade() else {
                return;
            };
            view.imp().paste.borrow_mut().retain(|c| *c != request);
            let Some(window) = view.owner() else { return };
            let value = if !request.is_cancelled()
                && view.focus() == Some(focus)
                && (primary.is_none() || primary == view.presented())
            {
                offer.ok_or("no_text").and_then(|o| o.data())
            } else {
                Err("cancelled")
            };
            window.host.finish_read(ticket, value);
        };
        crate::window::content::read(&clipboard, &cancel, finish);
    }

    pub(crate) fn discard(&self) {
        for cancel in self.imp().paste.take() {
            cancel.cancel();
        }
        self.discard_composition();
    }
    fn discard_composition(&self) {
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
            || self
                .owner()
                .is_none_or(|w| !w.window.is_active() || !w.current())
            || self.focus().is_none()
        {
            self.discard_composition();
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
