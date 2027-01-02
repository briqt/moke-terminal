// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{layout::Layout, *};
use gtk::cairo::Context;

pub(super) struct Drag {
    index: usize,
    vertical: bool,
    delta: i32,
    pub(super) preview: Option<Layout>,
}

impl Window {
    pub(super) fn cancel_drag(&self) -> bool {
        if let Some(d) = &self.deck
            && d.drag.take().is_some()
        {
            d.lines.queue_draw();
            return true;
        }
        false
    }

    fn divider(&self, x: f64, y: f64) -> Option<(usize, bool)> {
        let d = self.deck.as_ref()?;
        let layout = d.layout.borrow();
        let l = layout.as_ref()?;
        if !l.lines.iter().any(|r| {
            x >= f64::from(r.x() - 4)
                && x < f64::from(r.x() + r.width() + 4)
                && y >= f64::from(r.y() - 4)
                && y < f64::from(r.y() + r.height() + 4)
        }) {
            return None;
        }
        let at = |p: f64| (p * f64::from(l.scale)).floor() as i32;
        let i = l.ask(json!({"ask":"divider","point":[at(x),at(y)]}))["divider"].as_u64()? as usize;
        let r = l.lines.get(i)?;
        Some((i, r.width() < r.height()))
    }

    pub(super) fn install_dividers(self: &Rc<Self>, d: &deck::Deck) {
        for (area, top) in [(&d.lines, false), (&d.edges, true)] {
            let weak = Rc::downgrade(self);
            area.set_draw_func(move |_, cr, _, h| {
                if let Some(ui) = weak.upgrade() {
                    ui.paint_lines(cr, h, top);
                }
            });
        }
        let hover = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        hover.connect_motion(move |_, x, y| {
            if let Some(ui) = weak.upgrade()
                && let Some(d) = &ui.deck
            {
                d.area.set_cursor_from_name(
                    ui.divider(x, y)
                        .map(|(_, vertical)| if vertical { "col-resize" } else { "row-resize" }),
                );
            }
        });
        d.area.add_controller(hover);
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |g, count, x, y| {
            if let Some(ui) = weak.upgrade()
                && ui.can_edit()
                && let Some((i, _)) = ui.divider(x, y)
            {
                g.set_state(gtk::EventSequenceState::Claimed);
                if count == 2 {
                    ui.cancel_drag();
                    ui.commit_line(i, None);
                }
            }
        });
        d.area.add_controller(click.clone());
        let drag = gtk::GestureDrag::new();
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |g, x, y| {
            if let Some(ui) = weak.upgrade()
                && ui.can_edit()
                && let Some((index, vertical)) = ui.divider(x, y)
            {
                ui.deck.as_ref().unwrap().drag.replace(Some(Drag {
                    index,
                    vertical,
                    delta: 0,
                    preview: None,
                }));
                g.set_state(gtk::EventSequenceState::Claimed);
            } else {
                g.set_state(gtk::EventSequenceState::Denied);
            }
        });
        for update in [true, false] {
            let weak = Rc::downgrade(self);
            let handle = move |_: &gtk::GestureDrag, x: f64, y: f64| {
                let Some(ui) = weak.upgrade() else { return };
                let d = ui.deck.as_ref().unwrap();
                let Some(mut moving) = d.drag.take() else {
                    return;
                };
                moving.delta = ((if moving.vertical { x } else { y })
                    * f64::from(d.area.scale_factor()))
                .round() as i32;
                if update {
                    moving.preview = d
                        .layout
                        .borrow()
                        .as_ref()
                        .and_then(|l| l.preview(moving.index, moving.delta));
                    d.drag.replace(Some(moving));
                } else if moving.delta != 0 {
                    ui.commit_line(moving.index, Some(moving.delta));
                }
                d.lines.queue_draw();
            };
            if update {
                drag.connect_drag_update(handle);
            } else {
                drag.connect_drag_end(handle);
            }
        }
        d.area.add_controller(drag.clone());
        click.group_with(&drag);
    }

    fn commit_line(&self, index: usize, delta: Option<i32>) {
        let Some(d) = &self.deck else { return };
        let Some(mut args) = d.layout.borrow().as_ref().map(|l| l.measurements.clone()) else {
            return;
        };
        args["divider"] = index.into();
        args["delta"] = delta.into();
        self.edit_layout(
            self.pane().focus.get().view,
            if delta.is_some() {
                "resize"
            } else {
                "equalizePair"
            },
            args,
        );
    }

    fn paint_lines(&self, cr: &Context, h: i32, top: bool) {
        let Some(d) = &self.deck else { return };
        let ink = d.area.color();
        let color =
            |a| cr.set_source_rgba(ink.red().into(), ink.green().into(), ink.blue().into(), a);
        let rect = |x: i32, y: i32, w: i32, height: i32| {
            cr.rectangle(x.into(), y.into(), w.into(), height.into());
            let _ = cr.fill();
        };
        for t in d.titles.borrow().iter() {
            let r = d.slot(t.id);
            if (r.y() < 0) != top {
                continue;
            }
            let y = if top { 0 } else { r.y() };
            if self.pane().focus.get().view == t.id {
                let ink = t.bar.color();
                cr.set_source_rgb(ink.red().into(), ink.green().into(), ink.blue().into());
                rect(r.x(), y, r.width(), 2);
            }
            if t.attention.get() {
                cr.set_source_rgb(0.84, 0.29, 0.19);
                let height = if top { h } else { layout::STRIP };
                for edge in [0, height - 1] {
                    rect(r.x(), y + edge, r.width(), 1);
                }
                for edge in [0, r.width() - 1] {
                    rect(r.x() + edge, y, 1, height);
                }
            }
        }
        let layout = d.layout.borrow();
        let Some(l) = layout.as_ref() else { return };
        let drag = d.drag.borrow();
        let preview = drag.as_ref().and_then(|v| v.preview.as_ref());
        for (i, r) in preview.unwrap_or(l).lines.iter().enumerate() {
            if top && r.y() >= 0 {
                continue;
            }
            color(
                if drag.as_ref().is_some_and(|v| v.index == i)
                    || adw::StyleManager::default().is_high_contrast()
                {
                    1.
                } else {
                    0.28
                },
            );
            rect(
                r.x(),
                if top { 0 } else { r.y() },
                r.width(),
                if top { h } else { r.height() },
            );
        }
        if top {
            return;
        }
        if let Some(next) = preview {
            let grid = self.pane().screen.grid();
            for (id, slot) in &next.panes {
                if Some(*slot) == l.slot(*id) {
                    continue;
                }
                let Some(old) = l.body(*id) else { continue };
                let size = next.size(&grid, *id).unwrap();
                let x = old.x() + old.width() / 2;
                let y = old.y() + old.height() / 2;
                cr.set_source_rgba(0.10, 0.10, 0.10, 0.94);
                rect(x - 45, y - 13, 90, 26);
                cr.set_source_rgb(1., 1., 1.);
                cr.set_font_size(13.);
                let label = format!("{} × {}", size.cols, size.rows);
                if let Ok(e) = cr.text_extents(&label) {
                    cr.move_to(f64::from(x) - e.width() / 2., f64::from(y + 5));
                    let _ = cr.show_text(&label);
                }
            }
        }
    }
}
