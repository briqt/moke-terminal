// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

// A menu belongs to the binding which opened it. Do not leave changed
// targets in a hidden popover after a menu is dismissed.
pub(super) struct Launcher {
    popup: gtk::PopoverMenu,
    origin: Focus,
    actions: gio::SimpleActionGroup,
    sections: [gio::Menu; 2],
    more: gtk::Button,
    requests: [Option<u64>; 2],
}

fn selected_host(data: &Value, target: &Value) -> Option<Value> {
    let (cards, field, id) = if let Some(id) = target["host"].as_str() {
        (&data["hosts"], "id", id)
    } else {
        (&data["config"], "name", target["sshConfig"].as_str()?)
    };
    let mut matches = cards.as_array()?.iter().filter(|c| c[field] == id);
    let host = matches.next()?;
    if matches.next().is_some() || (field == "name" && !defaults::configured(host)) {
        return None;
    }
    Some(host.clone())
}

enum Target {
    Shell(String),
    Host(Value),
}

impl Window {
    pub(super) fn launcher(self: &Rc<Self>) -> adw::SplitButton {
        let button = adw::SplitButton::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(tr("New session", "新建会话"))
            .build();
        button.set_has_tooltip(true);
        button.connect_query_tooltip(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[upgrade_or]
            false,
            move |_, _, _, _, tooltip| {
                let data = ui.settings.values.borrow();
                let automatic = ui.settings.automatic_shell();
                let name = data["defaultHostName"]
                    .as_str()
                    .filter(|s| !s.is_empty() && !data["defaultShell"].is_null())
                    .or_else(|| {
                        data["defaultShell"]
                            .as_str()
                            .and_then(|s| s.rsplit('/').next())
                    })
                    .or(automatic.as_deref());
                let text = name.map_or_else(
                    || tr("New session", "新建会话").to_owned(),
                    |n| tr("New {}", "新建 {}").replace("{}", n),
                );
                tooltip.set_text(Some(&text));
                true
            }
        ));
        button.set_dropdown_tooltip(tr("Choose a shell or host", "选择 Shell 或主机"));
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.open_pane(None)
        ));
        let model = gio::Menu::new();
        let shells = gio::Menu::new();
        let hosts = gio::Menu::new();
        model.append_section(Some(tr("Local shells", "本机 Shell")), &shells);
        model.append_section(Some(tr("Hosts", "主机")), &hosts);
        let more = gio::Menu::new();
        let last = gio::MenuItem::new(None, None);
        last.set_attribute_value("custom", Some(&"all-hosts".to_variant()));
        more.append_item(&last);
        if self.deck.is_some() {
            more.append(
                Some(tr(
                    "Alt-click an item to split right",
                    "按住 Alt 单击一项，向右拆分",
                )),
                None,
            );
        }
        model.append_section(None, &more);
        let popup = gtk::PopoverMenu::from_model(Some(&model));
        let more = gtk::Button::builder()
            .label(tr("All hosts…", "全部主机…"))
            .action_name("launcher.hosts")
            .css_classes(["flat"])
            .build();
        if let Some(label) = more.child().and_downcast::<gtk::Label>() {
            label.set_xalign(0.);
        }
        popup.add_child(&more, "all-hosts");
        popup.connect_map(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |menu| {
                ui.dismiss_launcher();
                let actions = gio::SimpleActionGroup::new();
                let show = gio::SimpleAction::new("hosts", None);
                show.connect_activate(glib::clone!(
                    #[weak]
                    ui,
                    #[weak]
                    menu,
                    move |_, _| {
                        menu.popdown();
                        ui.launch_hosts(false);
                    }
                ));
                let create = gio::SimpleAction::new("add", None);
                create.connect_activate(glib::clone!(
                    #[weak]
                    ui,
                    #[weak]
                    menu,
                    move |_, _| {
                        menu.popdown();
                        ui.launch_hosts(true);
                    }
                ));
                actions.add_action(&create);
                actions.add_action(&show);
                menu.insert_action_group("launcher", Some(&actions));
                let requests = [
                    ui.request(json!({"op":"shells","refresh":true})),
                    ui.request(json!({"op":"hosts"})),
                ];
                ui.launcher.replace(Some(Launcher {
                    popup: menu.clone(),
                    origin: ui.pane().focus.get(),
                    actions,
                    sections: [shells.clone(), hosts.clone()],
                    more: more.clone(),
                    requests,
                }));
            }
        ));
        popup.connect_unmap(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |menu| {
                let current = ui
                    .launcher
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| p.popup == *menu);
                if current {
                    ui.dismiss_launcher();
                }
            }
        ));
        button.set_popover(Some(&popup));
        button
    }

    pub(super) fn launch_hosts(self: &Rc<Self>, add: bool) {
        if self.guard_editor(false, move |ui| ui.launch_hosts(add)) {
            return;
        }
        self.show_hosts();
        let h = &self.controls.hosts;
        h.from_pane.take();
        h.reveal_host.take();
        if h.editing_page() {
            self.show_browse_page();
        }
        if add {
            self.open_editor(None);
        } else {
            h.filter.set_text("");
            h.filter.grab_focus();
            if let Some(list) = h
                .pages
                .child_by_name("list")
                .and_downcast::<gtk::ScrolledWindow>()
            {
                list.vadjustment().set_value(0.);
            }
        }
    }

    fn dismiss_launcher(&self) {
        if let Some(launcher) = self.launcher.take() {
            for id in launcher.requests.into_iter().flatten() {
                self.retire(id);
            }
            for section in launcher.sections {
                section.remove_all();
            }
            launcher
                .popup
                .insert_action_group("launcher", gio::ActionGroup::NONE);
        }
    }

    pub(super) fn launcher_result(self: &Rc<Self>, id: u64, reply: &Value) -> bool {
        let mut slot = self.launcher.borrow_mut();
        let Some(p) = slot.as_mut() else { return false };
        let Some(group) = p.requests.iter().position(|n| *n == Some(id)) else {
            return false;
        };
        p.requests[group] = None;
        let origin = p.origin;
        if origin != self.pane().focus.get() || reply["status"] != "ok" {
            return true;
        }
        let data = &reply["data"];
        if group == 0 {
            self.settings.remember_shells(data);
        }
        if group == 1 {
            let (label, action) = if data["menuAdd"] == true {
                (tr("Add host…", "添加主机…"), "launcher.add")
            } else {
                (tr("All hosts…", "全部主机…"), "launcher.hosts")
            };
            p.more.set_label(label);
            p.more.set_action_name(Some(action));
        }
        let section = p.sections[group].clone();
        let actions = p.actions.clone();
        let popup = p.popup.clone();
        drop(slot);
        let add = |label: &str, target: Target, clean: bool| {
            let key = match &target {
                Target::Shell(id) => json!(id),
                Target::Host(card) => defaults::target(card),
            };
            let title = if data["default"] == key {
                format!("{label} · {}", tr("Default", "默认"))
            } else {
                label.to_owned()
            };
            let name = format!("item-{group}-{}", section.n_items());
            let action = gio::SimpleAction::new(&name, None);
            let split = Rc::new(Cell::new(false));
            let alt = split.clone();
            action.connect_activate(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                popup,
                move |_, _| {
                    popup.popdown();
                    if ui.pane().focus.get() != origin || ui.closing.get() {
                        return;
                    }
                    if alt.replace(false) {
                        if let Some(req) = ui.split_request(origin.view, "right") {
                            match &target {
                                Target::Host(card) => ui.open_in(
                                    Some(card.clone()),
                                    None,
                                    None,
                                    false,
                                    None,
                                    Some(req),
                                ),
                                Target::Shell(id) => {
                                    ui.open_in(None, Some(id), None, clean, None, Some(req))
                                }
                            }
                        }
                        return;
                    }
                    match &target {
                        Target::Host(card) => ui.open_pane(Some(card.clone())),
                        Target::Shell(id) => ui.open_target(None, Some(id)),
                    }
                }
            ));
            actions.add_action(&action);
            let entry = gio::MenuItem::new(None, None);
            entry.set_attribute_value("custom", Some(&name.to_variant()));
            section.append_item(&entry);
            let button = gtk::Button::builder()
                .label(title)
                .action_name(format!("launcher.{name}"))
                .css_classes(["flat"])
                .build();
            if let Some(text) = button.child().and_downcast::<gtk::Label>() {
                text.set_xalign(0.);
                text.set_ellipsize(gtk::pango::EllipsizeMode::End);
                text.set_max_width_chars(40);
            }
            if self.deck.is_some() {
                let input = gtk::EventControllerLegacy::new();
                input.set_propagation_phase(gtk::PropagationPhase::Capture);
                input.connect_event(move |_, event| {
                    if matches!(
                        event.event_type(),
                        gdk::EventType::ButtonPress | gdk::EventType::KeyPress
                    ) {
                        split.set(event.modifier_state().contains(gdk::ModifierType::ALT_MASK));
                    }
                    Propagation::Proceed
                });
                button.add_controller(input);
            }
            self.default_menu(&button, key, label.to_owned(), clean);
            popup.add_child(&button, &name);
        };
        if group == 0 {
            for id in data["menu"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(shell) = data["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|s| s["id"] == id)
                    && let Some(name) = shell["name"].as_str()
                {
                    add(name, Target::Shell(id.to_owned()), shell["clean"] == true);
                }
            }
        } else {
            for target in data["menu"].as_array().into_iter().flatten() {
                if let Some(card) = selected_host(data, target) {
                    add(&defaults::menu_label(&card), Target::Host(card), false);
                }
            }
        }
        true
    }
}

#[cfg(test)]
#[test]
fn menu_identity_never_falls_back_to_an_address_or_display_label() {
    let data = json!({"hosts":[{"id":"a","name":"lab","address":"example.invalid"}],
        "config":[{"name":"lab","source":"config","mode":"native","id":"b","address":"example.invalid"},
        {"name":"unsupported","source":"config","mode":"local","id":"c"}]});
    assert_eq!(
        selected_host(&data, &json!({"host":"a"})).unwrap()["id"],
        "a"
    );
    assert_eq!(
        selected_host(&data, &json!({"sshConfig":"lab"})).unwrap()["id"],
        "b"
    );
    assert!(selected_host(&data, &json!({"host":"lab"})).is_none());
    assert!(selected_host(&data, &json!({"sshConfig":"unsupported"})).is_none());
    let mut available = data.clone();
    let local = &mut available["config"][1];
    local["localSsh"] = true.into();
    local["user"] = "dev".into();
    local["address"] = "example.invalid".into();
    local["port"] = 22.into();
    assert_eq!(defaults::menu_label(local), "unsupported");
    local["menuShowAddress"] = true.into();
    assert!(defaults::menu_label(local).contains("example.invalid"));
    assert_eq!(
        selected_host(&available, &json!({"sshConfig":"unsupported"})).unwrap()["id"],
        "c"
    );
    let mut ambiguous = data.clone();
    ambiguous["config"][1] = data["config"][0].clone();
    assert!(selected_host(&ambiguous, &json!({"sshConfig":"lab"})).is_none());
}
