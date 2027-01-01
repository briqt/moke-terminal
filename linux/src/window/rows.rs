// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl Pane {
    pub(super) fn display(&self) {
        let session = &self.session;
        let stage = session["stage"].as_str().unwrap_or_default();
        // One that never got to be a session has no mark of its own.
        let mark = match (stage, session["mark"].as_str()) {
            ("ready" | "selecting" | "disconnected", Some(mark)) => mark,
            ("disconnected", None) if self.group.is_none() => "ended",
            ("disconnected", None) => "disconnected",
            _ => "",
        };
        self.mark.show(mark);
        for (class, on) in [
            ("news", session["bold"] == true && !mark.is_empty()),
            ("over", stage == "disconnected"),
        ] {
            if on {
                self.row.add_css_class(class);
            } else {
                self.row.remove_css_class(class);
            }
        }
        if gtk::prelude::WidgetExt::is_visible(&self.editor) {
            return;
        }
        let words = match stage {
            _ if self.deferred => tr("Not connected", "未连接").into(),
            "ready" | "selecting" => {
                let elapsed = self.told.get().elapsed().as_secs();
                moke_desktop::session::status::detail(session, elapsed, chinese())
            }
            "disconnected" if self.group.is_none() => tr("Ended", "已结束").into(),
            "disconnected" => tr("Disconnected", "已断开").into(),
            "asking" => tr("Sign in", "登录").into(),
            _ => tr("Connecting…", "连接中…").into(),
        };
        let part = |key: &str| session[key].as_str().unwrap_or_default();
        let subtitle = format!("{}{words}{}", part("detailBefore"), part("detailAfter"));
        let path = !self.deferred
            && matches!(stage, "ready" | "selecting")
            && session["detailPath"] == true;
        if self.path_detail.replace(path) != path
            || self.row.subtitle().as_deref() != Some(&*subtitle)
        {
            self.row.set_subtitle(&subtitle);
            // Preserve the leaf of a directory, and the start of a status message.
            each_label(self.row.upcast_ref(), &|label| {
                if label.has_css_class("subtitle") {
                    label.set_ellipsize(if path {
                        gtk::pango::EllipsizeMode::Start
                    } else {
                        gtk::pango::EllipsizeMode::End
                    });
                }
            });
        }
        let title = match part("title") {
            _ if stage == "selecting" => tr("Choose a remote session", "选择远端会话"),
            title => title,
        };
        let endpoint = part("endpoint");
        let labelled = (!endpoint.is_empty()).then(|| format!("{endpoint} · {title}"));
        let title = labelled.as_deref().unwrap_or(title);
        if !title.is_empty() && self.row.title() != title {
            self.row.set_title(title);
            self.row.set_tooltip_text(labelled.as_deref());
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
        context::clicks(
            row,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                row,
                #[weak]
                editor,
                move |x, y| {
                    if !gtk::prelude::WidgetExt::is_visible(&editor) {
                        ui.row_menu(view, &row, x, y);
                    }
                }
            ),
        );
        context::shortcuts(
            row,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                row,
                #[weak]
                editor,
                move || {
                    if !gtk::prelude::WidgetExt::is_visible(&editor) {
                        ui.row_menu(
                            view,
                            &row,
                            f64::from(row.width()) / 2.,
                            f64::from(row.height()) / 2.,
                        );
                    }
                }
            ),
        );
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

    pub(super) fn edit_title(self: &Rc<Self>, view: u64) -> bool {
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
        let inline = self.split.shows_sidebar() && row.is_mapped();
        if inline {
            pane.edit_attempt.set(Some(attempt));
        }
        drop(panes);
        if !inline {
            let dialog = adw::AlertDialog::new(Some(tr("Edit title", "修改标题")), None);
            let field = gtk::Entry::builder()
                .text(custom.as_str())
                .placeholder_text(automatic.as_str())
                .activates_default(true)
                .build();
            dialog.set_extra_child(Some(&field));
            dialog.add_response("cancel", tr("Cancel", "取消"));
            dialog.add_response("save", tr("Save", "保存"));
            dialog.set_default_response(Some("save"));
            dialog.set_close_response("cancel");
            dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
            let weak = Rc::downgrade(self);
            dialog.connect_response(None, move |_, action| {
                if action == "save"
                    && let Some(ui) = weak.upgrade()
                    && !ui.closing.get()
                    && ui.panes.borrow().iter().any(|p| p.view == view && p.session["attempt"] == attempt)
                {
                    ui.request(json!({"op":"rename","view":view,"attempt":attempt,"title":field.text().as_str()}));
                }
            });
            dialog.present(Some(&self.window));
            if let Some(input) = dialog.extra_child() {
                input.grab_focus();
            }
            return true;
        }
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
        if save && self.pane().focus.get().view == view {
            self.restore_page_focus();
        }
    }
}
