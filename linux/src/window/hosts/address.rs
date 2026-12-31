// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gtk::subclass::prelude::*;

const GAP: i32 = 10;

glib::wrapper! {
    pub struct AddressLine(ObjectSubclass<imp::AddressLine>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

pub(super) fn line(address: &str, route: &str) -> AddressLine {
    let line: AddressLine = glib::Object::new();
    for (label, value) in [(&line.imp().address, address), (&line.imp().route, route)] {
        label.set_text(value);
        label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        label.set_xalign(0.);
        label.set_single_line_mode(true);
        label.set_css_classes(&["caption", "dim-label"]);
        label.set_visible(!value.is_empty());
        label.set_parent(&line);
    }
    line
}

// Pango stretches the last ellipsis glyph to fill the line. Allocate only
// its natural advance so the suffix stays attached, keeping the label intact.
fn compact_width(label: &gtk::Label, width: i32) -> i32 {
    use gtk::pango::{ANALYSIS_FLAG_IS_ELLIPSIS, SCALE, prelude::FontExt};

    if width <= 0 || label.measure(Horizontal, -1).1 <= width {
        return width;
    }
    let layout = label.layout().copy();
    layout.set_width(width * SCALE);
    if let Some(line) = layout.line_readonly(0) {
        for run in line.runs() {
            let item = run.item();
            let analysis = item.analysis();
            if i32::from(analysis.flags()) & ANALYSIS_FLAG_IS_ELLIPSIS != 0
                && let Some(last) = run.glyph_string().glyph_info().last()
            {
                let natural = analysis.font().glyph_extents(last.glyph()).1.width();
                let extra = (last.geometry().width() - natural).max(0);
                return (width - extra / SCALE).max(0);
            }
        }
    }
    width
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct AddressLine {
        pub(super) address: gtk::Label,
        pub(super) route: gtk::Label,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AddressLine {
        const NAME: &'static str = "MokeAddressLine";
        type Type = super::AddressLine;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for AddressLine {
        fn dispose(&self) {
            self.address.unparent();
            self.route.unparent();
        }
    }

    impl AddressLine {
        fn layout(&self, width: i32) -> (bool, i32, i32, i32) {
            let address = self.address.measure(Horizontal, -1).1;
            let route = self.route.measure(Horizontal, -1).1;
            let below = width >= 0
                && moke_desktop::host_card::route_below(
                    width.into(),
                    address.into(),
                    route.into(),
                    GAP.into(),
                );
            let first = self.address.measure(Vertical, -1).1;
            let second = self.route.measure(Vertical, -1).1;
            (below, route, first, second)
        }
    }

    impl WidgetImpl for AddressLine {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, width: i32) -> (i32, i32, i32, i32) {
            if orientation == Horizontal {
                let (a, b, ..) = self.address.measure(Horizontal, -1);
                let (c, d, ..) = self.route.measure(Horizontal, -1);
                return (a.max(c), b + d + if d > 0 { GAP } else { 0 }, -1, -1);
            }
            let (below, _, first, second) = self.layout(width);
            let height = if below {
                first + 2 + second
            } else {
                first.max(second)
            };
            (height, height, -1, -1)
        }

        fn size_allocate(&self, width: i32, _: i32, _: i32) {
            let (below, route, first, second) = self.layout(width);
            let right = if below || route == 0 { 0 } else { route + GAP };
            if self.address.is_visible() {
                let available = compact_width(&self.address, (width - right).max(0));
                self.address
                    .size_allocate(&gtk::Allocation::new(0, 0, available, first), -1);
            }
            if self.route.is_visible() {
                let (x, y) = if below {
                    (0, first + 2)
                } else {
                    ((width - route).max(0), 0)
                };
                let available = compact_width(&self.route, width - x);
                self.route
                    .size_allocate(&gtk::Allocation::new(x, y, available, second), -1);
            }
        }
    }
}
