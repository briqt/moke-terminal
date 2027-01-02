// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A virtual list of slots. GTK owns scrolling, focus and gestures. Keep
//! selection as ranges, so selecting all never instantiates every item.
use super::*;
use gtk::subclass::prelude::*;

glib::wrapper! {
    pub struct Rows(ObjectSubclass<imp::Rows>) @implements gio::ListModel, gtk::SelectionModel;
}

impl Rows {
    pub(super) fn resize(&self, count: usize, offset: usize) {
        let data = self.imp();
        let before = data.count.replace(count as u32);
        data.first.set(offset as u32);
        let start = before.min(count as u32);
        if before == count as u32 {
            return;
        }
        data.cache
            .borrow_mut()
            .retain(|&i, item| i < start && item.upgrade().is_some());
        data.marked
            .splice(start, before - start, count as u32 - start);
        self.items_changed(start, before - start, count as u32 - start);
    }
}

mod imp {
    use super::*;

    pub struct Rows {
        pub(super) count: Cell<u32>,
        pub(super) first: Cell<u32>,
        pub(super) marked: gtk::Bitset,
        pub(super) cache: RefCell<HashMap<u32, glib::WeakRef<glib::BoxedAnyObject>>>,
    }

    impl Default for Rows {
        fn default() -> Self {
            Self {
                count: Cell::new(0),
                first: Cell::new(0),
                marked: gtk::Bitset::new_empty(),
                cache: Default::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Rows {
        const NAME: &'static str = "MokeInspectorRows";
        type Type = super::Rows;
        type Interfaces = (gio::ListModel, gtk::SelectionModel);
    }
    impl ObjectImpl for Rows {}
    impl ListModelImpl for Rows {
        fn item_type(&self) -> glib::Type {
            glib::BoxedAnyObject::static_type()
        }
        fn n_items(&self) -> u32 {
            self.count.get()
        }
        fn item(&self, pos: u32) -> Option<glib::Object> {
            if pos >= self.count.get() {
                return None;
            }
            let mut cache = self.cache.borrow_mut();
            if let Some(item) = cache.get(&pos).and_then(|w| w.upgrade()) {
                return Some(item.upcast());
            }
            let item = glib::BoxedAnyObject::new(pos);
            cache.insert(pos, item.downgrade());
            Some(item.upcast())
        }
    }

    impl SelectionModelImpl for Rows {
        fn is_selected(&self, pos: u32) -> bool {
            self.marked.contains(pos)
        }
        fn selection_in_range(&self, start: u32, n: u32) -> gtk::Bitset {
            let range = gtk::Bitset::new_range(start, n);
            range.intersect(&self.marked);
            range
        }
        fn set_selection(&self, values: &gtk::Bitset, mask: &gtk::Bitset) -> bool {
            let old = self.marked.copy();
            let add = values.copy();
            add.intersect(mask);
            add.intersect(&gtk::Bitset::new_range(
                self.first.get(),
                self.count.get().saturating_sub(self.first.get()),
            ));
            self.marked.subtract(mask);
            self.marked.union(&add);
            old.difference(&self.marked);
            if !old.is_empty() {
                self.obj()
                    .selection_changed(old.minimum(), old.maximum() - old.minimum() + 1)
            }
            true
        }
        fn select_item(&self, pos: u32, clear: bool) -> bool {
            if pos < self.first.get() {
                return false;
            }
            self.select_range(pos, 1, clear)
        }
        fn select_range(&self, pos: u32, n: u32, clear: bool) -> bool {
            let range = gtk::Bitset::new_range(pos, n);
            let mask = if clear {
                gtk::Bitset::new_range(0, self.count.get())
            } else {
                range.clone()
            };
            self.set_selection(&range, &mask)
        }
        fn unselect_item(&self, pos: u32) -> bool {
            self.unselect_range(pos, 1)
        }
        fn unselect_range(&self, pos: u32, n: u32) -> bool {
            self.set_selection(&gtk::Bitset::new_empty(), &gtk::Bitset::new_range(pos, n))
        }
        fn select_all(&self) -> bool {
            self.select_range(0, self.count.get(), true)
        }
        fn unselect_all(&self) -> bool {
            self.unselect_range(0, self.count.get())
        }
    }
}
