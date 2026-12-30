// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl Pane {
    pub(super) fn display(&self) {
        if gtk::prelude::WidgetExt::is_visible(&self.editor) {
            return;
        }
        let stage = self.session["stage"].as_str();
        let subtitle = match stage {
            Some("ready") => self.session["idle"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if self.group.is_none() {
                        tr("Running", "运行中")
                    } else {
                        tr("Connected", "已连接")
                    }
                }),
            Some("disconnected") if self.group.is_none() => tr("Ended", "已结束"),
            Some("disconnected") => tr("Disconnected", "已断开"),
            Some("asking") => tr("Sign in", "登录"),
            _ => tr("Connecting…", "连接中…"),
        };
        self.row.set_subtitle(subtitle);
        if stage == Some("selecting") {
            self.row
                .set_title(tr("Choose a remote session", "选择远端会话"));
        } else if let Some(title) = self.session["title"].as_str().filter(|s| !s.is_empty()) {
            self.row.set_title(title);
        }
    }
}

impl Window {
    pub(super) fn title_editor(
        self: &Rc<Self>,
        view: u64,
        row: &adw::ActionRow,
        close: &gtk::Button,
    ) -> gtk::Entry {
        let editor = gtk::Entry::builder()
            .visible(false)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .width_chars(8)
            .max_width_chars(16)
            .placeholder_text(tr("Automatic title", "自动标题"))
            .build();
        editor
            .bind_property("visible", close, "visible")
            .invert_boolean()
            .sync_create()
            .build();
        row.add_suffix(&editor);
        let click = gtk::GestureClick::new();
        click.set_button(1);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        click.connect_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            row,
            #[weak]
            close,
            move |click, count, x, y| {
                if count != 2
                    || row
                        .pick(x, y, gtk::PickFlags::DEFAULT)
                        .is_some_and(|hit| hit == close || hit.is_ancestor(&close))
                {
                    return;
                }
                if ui.edit_title(view) {
                    click.set_state(gtk::EventSequenceState::Claimed);
                }
            }
        ));
        row.add_controller(click);
        let context = gtk::GestureClick::new();
        context.set_button(gdk::BUTTON_SECONDARY);
        context.connect_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            row,
            #[weak]
            editor,
            move |gesture, _, x, y| {
                if gtk::prelude::WidgetExt::is_visible(&editor) {
                    return;
                }
                gesture.set_state(gtk::EventSequenceState::Claimed);
                ui.row_menu(view, &row, x, y);
            }
        ));
        row.add_controller(context);
        editor.connect_activate(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.finish_title(view, true)
        ));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, key, _, _| {
                if key != gdk::Key::Escape {
                    return Propagation::Proceed;
                }
                ui.finish_title(view, false);
                Propagation::Stop
            }
        ));
        editor.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.finish_title(view, false)
        ));
        editor.add_controller(focus);
        editor
    }

    pub(super) fn row_menu(self: &Rc<Self>, view: u64, row: &adw::ActionRow, x: f64, y: f64) {
        let menu = gtk::Popover::new();
        menu.set_parent(row);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let rename = gtk::Button::with_label(tr("Edit title", "修改标题"));
        rename.add_css_class("flat");
        rename.set_sensitive(self.panes.borrow().iter().any(|p| {
            p.view == view && p.session["title"].is_string() && p.session["stage"] != "selecting"
        }));
        rename.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            menu,
            move |_| {
                menu.popdown();
                ui.edit_title(view);
            }
        ));
        menu.set_child(Some(&rename));
        menu.connect_closed(|p| p.unparent());
        menu.popup();
    }

    pub(super) fn edit_title(&self, view: u64) -> bool {
        let panes = self.panes.borrow();
        let Some(pane) = panes.iter().find(|p| {
            p.view == view
                && !gtk::prelude::WidgetExt::is_visible(&p.editor)
                && p.session["stage"] != "selecting"
                && p.session["title"].is_string()
        }) else {
            return false;
        };
        let Some(attempt) = pane.session["attempt"].as_u64() else {
            return false;
        };
        pane.edit_attempt.set(Some(attempt));
        let custom = pane.session["userTitle"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        // The name of a remote session stays in front of what is typed here.
        let automatic = ["automaticTitle", "remoteName"]
            .into_iter()
            .filter_map(|key| pane.session[key].as_str())
            .find(|s| !s.is_empty())
            .unwrap_or(tr("Automatic title", "自动标题"))
            .to_owned();
        let row = pane.row.clone();
        let editor = pane.editor.clone();
        drop(panes);
        editor.set_text(&custom);
        editor.set_placeholder_text(Some(&automatic));
        row.set_title("");
        row.set_subtitle("");
        editor.set_visible(true);
        editor.grab_focus();
        editor.select_region(0, -1);
        true
    }

    fn finish_title(&self, view: u64, save: bool) {
        let panes = self.panes.borrow();
        let Some(pane) = panes
            .iter()
            .find(|p| p.view == view && gtk::prelude::WidgetExt::is_visible(&p.editor))
        else {
            return;
        };
        let text = pane.editor.text();
        let Some(attempt) = pane.edit_attempt.take() else {
            return;
        };
        let changed =
            pane.session["attempt"] == attempt && pane.session["userTitle"] != text.as_str();
        pane.editor.set_visible(false);
        pane.display();
        drop(panes);
        if save && changed {
            self.request(
                json!({"op":"rename","view":view,"attempt":attempt,"title":text.as_str()}),
            );
        }
        if save && self.focus.get().view == view {
            self.focus_input();
        }
    }
}
