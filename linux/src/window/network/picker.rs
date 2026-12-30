// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(in crate::window) struct Picker {
    row: adw::ComboRow,
    via: adw::ActionRow,
    manage: gtk::Button,
    devices: gtk::Button,
    generation: Cell<u64>,
    selected: RefCell<String>,
    records: RefCell<Vec<Value>>,
    loading: Cell<bool>,
}

impl Picker {
    pub(in crate::window) fn new(fields: &gtk::ListBox) -> Self {
        let row = adw::ComboRow::builder()
            .title(tr("Network", "网络"))
            .use_markup(false)
            .build();
        let tool = |icon: &str, title: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(title)
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build()
        };
        let devices = tool("computer-symbolic", tr("Choose device", "选择设备"));
        let manage = tool("emblem-system-symbolic", tr("Manage networks", "管理网络"));
        row.add_suffix(&devices);
        row.add_suffix(&manage);
        let via = adw::ActionRow::builder()
            .title(tr("Network", "网络"))
            .subtitle(tr("Uses the jump host’s network", "使用跳板机的网络"))
            .visible(false)
            .build();
        fields.append(&row);
        fields.append(&via);
        Self {
            row,
            via,
            manage,
            devices,
            generation: Default::default(),
            selected: Default::default(),
            records: Default::default(),
            loading: Cell::new(true),
        }
    }
    pub(in crate::window) fn field(&self) -> &adw::ComboRow {
        &self.row
    }
    pub(in crate::window) fn id(&self) -> String {
        self.selected.borrow().clone()
    }
    fn device_network(&self) -> Option<Value> {
        let id = self.id();
        self.records
            .borrow()
            .iter()
            .find(|r| r["id"] == id && r["kind"] == "TAILSCALE")
            .cloned()
    }
    fn display(&self, via_jump: bool) {
        self.row.set_visible(!via_jump);
        self.via.set_visible(via_jump);
        self.devices
            .set_visible(!via_jump && self.device_network().is_some());
    }
}

impl Window {
    pub(in crate::window) fn install_network_picker(self: &Rc<Self>) {
        let picker = &self.controls.network;
        picker.manage.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.show_networks(None)
        ));
        picker.devices.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                let picker = &ui.controls.network;
                if ui.controls.keys.has_jump() || picker.loading.get() {
                    return;
                }
                if let Some(row) = picker.device_network() {
                    ui.show_networks(Some(row));
                }
            }
        ));
        self.controls
            .keys
            .jump
            .connect_selected_notify(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.controls.network.display(ui.controls.keys.has_jump())
            ));
        picker.row.connect_selected_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |row| {
                let c = &ui.controls;
                let picker = &c.network;
                if picker.loading.get() || c.keys.has_jump() {
                    return;
                }
                let id = match row.selected() {
                    0 => String::new(),
                    i => {
                        let records = picker.records.borrow();
                        let Some(value) = records.get(i as usize - 1) else {
                            return;
                        };
                        text(&value["id"]).to_owned()
                    }
                };
                picker.selected.replace(id);
                picker.display(false);
                ui.edited(row);
                ui.update_password_editor();
            }
        ));
    }

    pub(in crate::window) fn edit_network(&self, item: &Value) {
        self.controls
            .network
            .selected
            .replace(text(&item["networkId"]).to_owned());
        self.refresh_network_choices();
    }

    pub(super) fn refresh_network_choices(&self) {
        let picker = &self.controls.network;
        let generation = picker.generation.get() + 1;
        picker.generation.set(generation);
        picker.loading.set(true);
        picker.records.take();
        picker
            .row
            .set_model(Some(&gtk::StringList::new(&[tr("Loading…", "正在读取…")])));
        picker.display(self.controls.keys.has_jump());
        if !self.network_request(
            json!({"op":"networkList"}),
            None,
            Box::new(move |ui, reply| {
                let c = &ui.controls;
                let picker = &c.network;
                if picker.generation.get() != generation {
                    return;
                }
                let Some(rows) = reply["data"]["items"].as_array() else {
                    picker.row.set_model(Some(&gtk::StringList::new(&[tr(
                        "Couldn’t read saved networks",
                        "无法读取已保存的网络",
                    )])));
                    return;
                };
                let model = gtk::StringList::new(&[tr("Direct", "直连")]);
                let id = picker.id();
                let mut selected = 0;
                for (index, row) in rows.iter().enumerate() {
                    model.append(text(&row["name"]));
                    if row["id"] == id {
                        selected = index as u32 + 1;
                    }
                }
                if !id.is_empty() && selected == 0 {
                    model.append(tr("Deleted network", "已删除的网络"));
                    selected = rows.len() as u32 + 1;
                }
                picker.records.replace(rows.clone());
                picker.row.set_model(Some(&model));
                picker.row.set_selected(selected);
                picker.loading.set(false);
                picker.display(c.keys.has_jump());
            }),
        ) {
            picker.row.set_model(Some(&gtk::StringList::new(&[tr(
                "Couldn’t read saved networks",
                "无法读取已保存的网络",
            )])));
        }
    }

    pub(super) fn choose_device(&self, row: &Value, address: &str) -> bool {
        let c = &self.controls;
        if !c.hosts.editing_page()
            || c.keys.has_jump()
            || self.saving.get().is_some()
            || !c
                .network
                .device_network()
                .is_some_and(|r| r["id"] == row["id"] && r["stamp"] == row["stamp"])
        {
            return false;
        }
        c.address.set_text(address);
        self.update_password_editor();
        true
    }
}
