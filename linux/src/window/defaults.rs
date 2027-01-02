// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) fn connectable(card: &Value) -> bool {
    card["source"] != "config" || configured(card)
}

pub(super) fn configured(card: &Value) -> bool {
    card["mode"] == "native" || (card["mode"] == "local" && card["localSsh"] == true)
}

pub(super) fn menu_label(card: &Value) -> String {
    if card["menuShowAddress"] == true || card["name"].as_str().is_none_or(str::is_empty) {
        label(card)
    } else {
        hosts::host_name(card).to_owned()
    }
}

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
        let menu = context::Menu::new();
        let section = menu.section();
        let close_launcher = glib::clone!(
            #[weak]
            widget,
            move || {
                if let Some(popup) = widget
                    .ancestor(gtk::Popover::static_type())
                    .and_downcast::<gtk::Popover>()
                {
                    popup.popdown();
                }
            }
        );
        let shell = id.as_str().map(str::to_owned);
        menu.item(
            &section,
            "default",
            tr("Set as default", "设为默认"),
            true,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[strong]
                close_launcher,
                move || {
                    close_launcher();
                    ui.patch(json!({"defaultShell":id,"defaultHostName":name}));
                }
            ),
        );
        if clean && let Some(shell) = shell {
            menu.item(
                &section,
                "clean",
                tr("Start without profiles", "不加载配置文件启动"),
                true,
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || {
                        close_launcher();
                        ui.open_from(None, Some(&shell), None, true, None);
                    }
                ),
            );
        }
        let menu = Rc::new(menu);
        context::shortcuts(
            &widget,
            glib::clone!(
                #[weak]
                widget,
                #[strong]
                menu,
                move || menu.show(&widget, 0., f64::from(widget.height()))
            ),
        );
        context::clicks(
            &widget,
            glib::clone!(
                #[weak]
                widget,
                move |x, y| menu.show(&widget, x, y)
            ),
        );
    }

    pub(super) fn launch_notice(self: &Rc<Self>, view: u64, kind: &str, data: &Value) -> bool {
        match kind {
            "resolvedHost" => {
                if let Some(p) = self.panes.borrow_mut().iter_mut().find(|p| p.view == view) {
                    let name = data["name"]
                        .as_str()
                        .filter(|n| !n.is_empty())
                        .or_else(|| data["address"].as_str())
                        .unwrap_or(tr("Unavailable host", "主机不可用"));
                    p.group = Some(data["id"].as_str().unwrap_or_default().to_owned());
                    p.config = data["source"] == "config";
                    p.address = data["address"].as_str().unwrap_or(name).to_owned();
                    if p.session["attempt"].as_u64().unwrap_or_default() == 0
                        && p.session["userTitle"].as_str().is_none_or(str::is_empty)
                    {
                        p.session["title"] = name.into();
                        p.row.set_title(name);
                    }
                }
                self.arrange();
            }
            "fallback" => {
                let missing = data["missing"].as_str().unwrap_or_default();
                let opened = data["name"].as_str().unwrap_or_default();
                let kind = if data["remote"] == true {
                    tr("Default host", "默认主机")
                } else {
                    tr("Shell", " Shell")
                };
                let subject = if missing.is_empty() {
                    kind.to_owned()
                } else {
                    format!("{kind} {missing}")
                };
                let text = if chinese() {
                    format!("未找到{subject}，已打开 {opened}。")
                } else {
                    format!("{subject} not found. Opened {opened}.")
                };
                let toast = adw::Toast::builder()
                    .title(text)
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
