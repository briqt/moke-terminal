// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{input, paint::Grid, window::Window};
use gtk::{glib, prelude::*, subclass::prelude::*};
use moke_desktop::unix::host::{Focus, Image};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::{Rc, Weak},
};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Terminal {
        pub(super) grid: OnceCell<Grid>,
        pub(super) owner: OnceCell<Weak<Window>>,
        pub(super) image: RefCell<Option<Image>>,
        pub(super) accepted: Cell<Option<Focus>>,
        pub(super) im: RefCell<Option<gtk::IMMulticontext>>,
        pub(super) preedit: RefCell<String>,
        pub(super) presented: Cell<Option<(u64, u64)>>,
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
                widget
                    .grid()
                    .paint(out, &image.frame, w, h, &self.preedit.borrow());
                let stamp = Some((image.binding, image.serial));
                if self.presented.replace(stamp) != stamp
                    && let Some(owner) = widget.owner()
                {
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
        view.imp().grid.get_or_init(|| Grid::new(&view));
        view
    }
    pub fn install(&self, owner: &Rc<Window>) {
        self.imp().owner.set(Rc::downgrade(owner)).unwrap();
        self.connect_scale_factor_notify(Self::resize);
        self.connect_has_focus_notify(|view| view.sync_im());
        let click = gtk::GestureClick::new();
        click.connect_pressed(glib::clone!(
            #[weak(rename_to=view)]
            self,
            move |_, _, _, _| {
                view.grab_focus();
            }
        ));
        self.add_controller(click);
        input::install(self);
    }
    pub fn grid(&self) -> &Grid {
        self.imp().grid.get().unwrap()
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
        self.imp().image.take();
        self.queue_draw();
    }
    pub fn set_image(&self, image: Image) {
        self.imp().image.replace(Some(image));
        self.cursor();
        self.queue_draw();
    }
    fn cursor(&self) {
        if let Some(im) = self.context()
            && let Some(image) = self.imp().image.borrow().as_ref()
        {
            im.set_cursor_location(&self.grid().cursor(&image.frame));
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
    pub fn composing(&self) -> bool {
        !self.imp().preedit.borrow().is_empty()
    }
    pub fn preedit(&self, text: &str) {
        self.imp().preedit.replace(text.to_owned());
        self.cursor();
        self.queue_draw();
    }
    fn discard(&self) {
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
