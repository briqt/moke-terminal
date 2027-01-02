// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) struct Target {
    view: u64,
    revision: u64,
    into: Value,
    row: Option<gtk::Widget>,
}

impl Files {
    pub(super) fn setup_drop(self: &Rc<Self>) {
        let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        target.connect_motion(glib::clone!(
            #[weak(rename_to=p)]
            self,
            #[upgrade_or]
            gdk::DragAction::empty(),
            move |_, x, y| p.drag_at(x, y)
        ));
        target.connect_enter(glib::clone!(
            #[weak(rename_to=p)]
            self,
            #[upgrade_or]
            gdk::DragAction::empty(),
            move |_, x, y| p.drag_at(x, y)
        ));
        target.connect_leave(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.finish_drag()
        ));
        target.connect_drop(glib::clone!(
            #[weak(rename_to=p)]
            self,
            #[upgrade_or]
            false,
            move |_, value, x, y| {
                let Ok(files) = value.get::<gdk::FileList>() else {
                    p.finish_drag();
                    return false;
                };
                if p.drag_at(x, y).is_empty() {
                    return false;
                }
                let paths = files
                    .files()
                    .iter()
                    .map(native::file_name)
                    .collect::<Option<Vec<_>>>();
                let Some(paths) = paths.filter(|paths| !paths.is_empty()) else {
                    p.finish_drag();
                    return false;
                };
                p.deliver(paths)
            }
        ));
        self.drop_area.add_controller(target);
    }

    pub(super) fn drag_at(&self, x: f64, y: f64) -> gdk::DragAction {
        let model = self.model.borrow();
        let loc = &model.location;
        if self.sent.get() == 0
            || self.editor.active()
            || self.preview.active()
            || loc["writable"] != true
            || model.disconnected()
        {
            drop(model);
            self.finish_drag();
            return gdk::DragAction::empty();
        }
        let view = self.current.get();
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        let pos = self
            .drop_area
            .compute_point(&self.scroll, &point)
            .filter(|point| self.scroll.is_mapped() && point.y() >= 0.)
            .map(|point| self.at(f64::from(point.y())));
        // Local copies only support the displayed folder.
        let folder = pos
            .and_then(|pos| model.row(pos))
            .filter(|item| loc["source"] == "remote" && item["directory"] == true);
        let into = folder.map(|r| r["key"].clone()).unwrap_or_default();
        if self
            .drag
            .borrow()
            .as_ref()
            .is_some_and(|target| target.into == into && target.view == view)
        {
            return gdk::DragAction::COPY;
        }
        if self.drag.borrow().is_none()
            && self
                .send("interaction", json!({"reason":"drag","active":true}))
                .is_none()
        {
            return gdk::DragAction::empty();
        }
        let revision = self.clear_drag().map_or(model.revision, |t| t.revision);
        let row = folder.and(pos).and_then(|pos| {
            self.bound
                .borrow()
                .keys()
                .find(|it| it.position() == pos)
                .and_then(|it| it.child())
        });
        row.as_ref()
            .unwrap_or(self.drop_area.upcast_ref())
            .add_css_class("files-drop");
        let message = presentation::drop_label(
            loc["source"] == "remote",
            text(&loc["host"]),
            text(&loc["short"]),
            folder.map(|r| text(&r["name"])),
            chinese(),
        );
        self.activity.drag.set_label(&message);
        self.activity.drag.set_visible(true);
        self.drag.replace(Some(Target {
            view,
            revision,
            into,
            row,
        }));
        gdk::DragAction::COPY
    }
    fn clear_drag(&self) -> Option<Target> {
        let old = self.drag.take()?;
        self.activity.drag.set_visible(false);
        self.drop_area.remove_css_class("files-drop");
        if let Some(row) = &old.row {
            row.remove_css_class("files-drop")
        }
        Some(old)
    }
    pub(super) fn finish_drag(&self) {
        if let Some(old) = self.clear_drag() {
            self.end_drag(old.view)
        }
    }
    pub(super) fn end_drag(&self, view: u64) {
        self.issue(view, "interaction", json!({"reason":"drag","active":false}));
    }
    pub(super) fn deliver(&self, paths: Vec<Value>) -> bool {
        let Some(target) = self.clear_drag() else {
            return false;
        };
        if self.sent.get() == target.view
            && self
                .issue(
                    target.view,
                    "drop",
                    json!({"revision":target.revision,"paths":paths,"into":target.into}),
                )
                .is_some()
        {
            return true;
        }
        self.end_drag(target.view);
        false
    }
}
