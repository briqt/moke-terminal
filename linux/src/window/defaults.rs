// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) fn target(card: &Value) -> Value {
    if card["source"] == "config" {
        json!({"sshConfig":card["name"]})
    } else {
        json!({"host":card["id"]})
    }
}

pub(super) fn label(card: &Value) -> String {
    let name = card["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| format!("{s} · "))
        .unwrap_or_default();
    format!(
        "{name}{}@{} · {}",
        card["user"].as_str().unwrap_or_default(),
        card["address"].as_str().unwrap_or_default(),
        card["port"]
    )
}

impl Window {
    pub(super) fn default_menu(
        self: &Rc<Self>,
        row: &impl IsA<gtk::Widget>,
        id: Value,
        name: String,
        clean: bool,
    ) {
        let widget = row.clone().upcast::<gtk::Widget>();
        let gesture = gtk::GestureClick::builder()
            .button(3)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        gesture.connect_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            widget,
            move |gesture, _, x, y| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                let menu = gtk::Popover::new();
                // A directory refresh may replace the card as the menu takes focus.
                let anchor = if widget.is_ancestor(&ui.controls.form) {
                    ui.controls.form.upcast_ref::<gtk::Widget>()
                } else {
                    &widget
                };
                let Some(point) =
                    widget.compute_point(anchor, &gtk::graphene::Point::new(x as f32, y as f32))
                else {
                    return;
                };
                let (x, y) = (point.x(), point.y());
                menu.set_parent(anchor);
                menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
                let make = gtk::Button::with_label(tr("Set as default", "设为默认"));
                make.add_css_class("flat");
                let launcher = widget
                    .ancestor(gtk::Popover::static_type())
                    .and_downcast::<gtk::Popover>();
                make.connect_clicked(glib::clone!(
                    #[weak]
                    ui,
                    #[weak]
                    menu,
                    #[strong]
                    id,
                    #[strong]
                    name,
                    #[strong]
                    launcher,
                    move |_| {
                        menu.popdown();
                        if let Some(p) = &launcher {
                            p.popdown();
                        }
                        ui.patch(json!({"defaultShell":id,"defaultHostName":name}));
                    }
                ));
                list.append(&make);
                if clean && let Some(shell) = id.as_str().map(str::to_owned) {
                    let start =
                        gtk::Button::with_label(tr("Start without profiles", "不加载配置文件启动"));
                    start.add_css_class("flat");
                    start.connect_clicked(glib::clone!(
                        #[weak]
                        ui,
                        #[weak]
                        menu,
                        move |_| {
                            menu.popdown();
                            if let Some(p) = &launcher {
                                p.popdown();
                            }
                            ui.open_from(None, Some(&shell), None, true);
                        }
                    ));
                    list.append(&start);
                }
                menu.set_child(Some(&list));
                menu.connect_closed(|menu| menu.unparent());
                menu.popup();
            }
        ));
        widget.add_controller(gesture);
    }

    pub(super) fn launch_notice(self: &Rc<Self>, view: u64, kind: &str, data: &Value) -> bool {
        match kind {
            "resolvedHost" => {
                if let Some(p) = self.panes.borrow_mut().iter_mut().find(|p| p.view == view) {
                    p.group = Some(data["id"].as_str().unwrap_or_default().to_owned());
                    p.address = data["address"].as_str().unwrap_or_default().to_owned();
                }
                self.arrange();
            }
            "fallback" => {
                let text = if data["remote"] == true {
                    tr(
                        "Default host not found. Opened {}.",
                        "未找到默认主机，已打开 {}。",
                    )
                } else {
                    tr(
                        "Default shell not found. Opened {}.",
                        "未找到默认 Shell，已打开 {}。",
                    )
                };
                let toast = adw::Toast::builder()
                    .title(text.replace("{}", data["name"].as_str().unwrap_or_default()))
                    .use_markup(false)
                    .button_label(tr("Change default", "更改默认"))
                    .build();
                toast.connect_button_clicked(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |_| ui.show_settings()
                ));
                self.toast.add_toast(toast);
            }
            _ => return false,
        }
        true
    }
}
