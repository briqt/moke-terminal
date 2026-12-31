// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gtk::Orientation::{Horizontal, Vertical};

// A sheet can still be opening when its question expires. Keep it inert
// and repeat the close on the sheet's own frames until it leaves the window.
pub(super) fn dismiss_dialog(dialog: &adw::AlertDialog) {
    dialog.set_sensitive(false);
    dialog.add_tick_callback(|dialog, _| {
        dialog.close();
        glib::ControlFlow::Continue
    });
    dialog.close();
}

pub(super) struct Controls {
    pub hosts: hosts::Hosts,
    pub news: marks::News,
    pub keys: keys::Keys,
    pub network: network::Picker,
    pub remote: remote::Remote,
    pub form: gtk::Box,
    pub group: adw::EntryRow,
    pub protocol: adw::ComboRow,
    pub was_telnet: Cell<bool>,
    pub telnet_warning: gtk::Label,
    pub mosh_jump_hint: gtk::Label,
    pub address: adw::EntryRow,
    pub user: adw::EntryRow,
    pub name: adw::EntryRow,
    pub startup_command: adw::EntryRow,
    pub telnet_charset: adw::ComboRow,
    pub telnet_backspace: adw::ComboRow,
    pub login_command: gtk::TextView,
    pub forward_ports: adw::EntryRow,
    pub forward_ports_hint: gtk::Label,
    pub conflict_box: gtk::Box,
    pub conflict_blocked: Cell<bool>,
    pub conflict_refreshing: Cell<bool>,
    pub save: gtk::Button,
    pub hint: hint::Hint,
    pub details: gtk::Button,
    pub remember: gtk::CheckButton,
    pub change: adw::PasswordEntryRow,
    pub clear: adw::SwitchRow,
    again: gtk::Label,
    pub editing: RefCell<Option<Value>>,
    pub cards: RefCell<Vec<Value>>,
    pub configured: RefCell<Vec<Value>>,
    pub port: adw::EntryRow,
    pub connect: gtk::Button,
    notice: gtk::Label,
    pub invalid: gtk::Label,
    /// Where it stands below a field.
    below: gtk::ListBoxRow,
    fields: gtk::ListBox,
    buttons: gtk::Box,
    revealing: RefCell<Option<gtk::TickCallbackId>>,
    /// The field that it is about, and what was wrong in it.
    pub refused: RefCell<Option<(gtk::Widget, String)>>,
    pub ask: gtk::Box,
    pub question: Cell<Option<(u64, u64, u64)>>,
    pub detail: gtk::Label,
    pub identity: gtk::Label,
    pub password: gtk::PasswordEntry,
    pub answer: gtk::Button,
    pub cancel_login: gtk::Button,
}

fn button(label: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(label)
        .css_classes(["suggested-action"])
        .build()
}
fn center() -> gtk::Box {
    gtk::Box::builder()
        .orientation(Vertical)
        .spacing(16)
        .width_request(320)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .visible(false)
        .build()
}
fn line() -> gtk::Label {
    let label = gtk::Label::builder()
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::Char)
        .max_width_chars(36)
        .selectable(true)
        .build();
    unhyphenated(label)
}
impl Controls {
    pub fn new() -> Self {
        let name = adw::EntryRow::builder().title(tr("Name", "名称")).build();
        let group = adw::EntryRow::builder().title(tr("Group", "分组")).build();
        let protocol = adw::ComboRow::builder()
            .title(tr("Protocol", "连接方式"))
            .model(&gtk::StringList::new(&["SSH", "mosh", "Telnet"]))
            .build();
        let address = adw::EntryRow::builder()
            .title(tr("Host address", "主机地址"))
            .input_purpose(gtk::InputPurpose::Terminal)
            .build();
        let user = adw::EntryRow::builder()
            .title(tr("Username", "用户名"))
            .input_purpose(gtk::InputPurpose::Terminal)
            .build();
        // A row that counts would turn anything that is typed into some port.
        let port = adw::EntryRow::builder()
            .title(tr("Port", "端口"))
            .input_purpose(gtk::InputPurpose::Digits)
            .text("22")
            .build();
        let fields = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        fields.append(&name);
        fields.append(&group);
        fields.append(&protocol);
        fields.append(&address);
        fields.append(&port);
        fields.append(&user);
        let keys = keys::Keys::new(&fields);
        let change = adw::PasswordEntryRow::builder().visible(true).build();
        let clear = adw::SwitchRow::builder()
            .title(tr("Clear saved password", "清除已保存的密码"))
            .visible(false)
            .build();
        fields.append(&change);
        fields.append(&clear);
        fields.append(&keys.jump);
        let network = network::Picker::new(&fields);
        let remote = remote::Remote::new();
        fields.append(&remote.enable);
        let startup_command = adw::EntryRow::builder()
            .title(tr("Startup command", "启动命令"))
            .input_purpose(gtk::InputPurpose::Terminal)
            .build();
        fields.append(&startup_command);
        let telnet_charset = adw::ComboRow::builder()
            .title(tr("Character encoding", "字符编码"))
            .model(&gtk::StringList::new(&["UTF-8", "GB18030 / GBK"]))
            .visible(false)
            .build();
        let telnet_backspace = adw::ComboRow::builder()
            .title(tr("Backspace key", "退格键"))
            .model(&gtk::StringList::new(&[
                tr("Standard (DEL)", "标准（DEL）"),
                tr("Ctrl+H (^H)", "Ctrl+H（^H）"),
            ]))
            .visible(false)
            .build();
        fields.append(&telnet_charset);
        fields.append(&telnet_backspace);
        let forward_ports = adw::EntryRow::builder()
            .title(tr("Forward ports", "转发端口"))
            .tooltip_text("5173, 8080")
            .input_purpose(gtk::InputPurpose::Terminal)
            .build();
        fields.append(&forward_ports);

        let telnet_warning = gtk::Label::builder()
            .label(tr(
                "Telnet sends everything, including passwords, in plain text.",
                "Telnet 以明文传输全部内容，包括密码。",
            ))
            .wrap(true)
            .xalign(0.)
            .css_classes(["caption", "dim-label"])
            .visible(false)
            .build();
        let mosh_jump_hint = gtk::Label::builder()
            .label(tr(
                "The jump host only starts mosh. After that, this device talks to the host directly. If this device can't reach the host directly, use SSH.",
                "跳板机仅用于启动 mosh，之后本机直接与此主机通信。本机无法直接访问此主机时，请改用 SSH。",
            ))
            .wrap(true)
            .xalign(0.)
            .css_classes(["caption", "dim-label"])
            .visible(false)
            .build();
        let forward_ports_hint = gtk::Label::builder()
            .label(tr(
                "Forward ports example: 5173, 8080",
                "转发端口示例：5173, 8080",
            ))
            .wrap(true)
            .xalign(0.)
            .css_classes(["caption", "dim-label"])
            .build();

        let login_box = gtk::Box::new(Vertical, 6);
        let login_label = gtk::Label::builder()
            .label(tr("Post-login command", "登录后命令"))
            .xalign(0.)
            .css_classes(["heading"])
            .build();
        let login_command = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .input_purpose(gtk::InputPurpose::Terminal)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(10)
            .right_margin(10)
            .build();
        let login_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(68)
            .max_content_height(140)
            .child(&login_command)
            .css_classes(["card"])
            .build();
        login_box.append(&login_label);
        login_box.append(&login_scroll);

        let conflict_box = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(8)
            .margin_top(4)
            .margin_bottom(4)
            .css_classes(["card"])
            .visible(false)
            .build();

        let editor_body = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(12)
            .build();
        let invalid = line();
        invalid.add_css_class("error");
        invalid.set_xalign(0.);
        invalid.set_visible(false);
        let below = gtk::ListBoxRow::builder()
            .activatable(false)
            .selectable(false)
            .focusable(false)
            .child(&adw::Bin::builder().build())
            .build();
        invalid
            .bind_property("visible", &below, "visible")
            .sync_create()
            .build();
        editor_body.append(&fields);
        editor_body.append(&telnet_warning);
        editor_body.append(&mosh_jump_hint);
        editor_body.append(&forward_ports_hint);
        editor_body.append(&login_box);
        let notice = line();
        notice.add_css_class("dim-label");
        notice.set_visible(false);
        editor_body.append(&notice);
        editor_body.append(&conflict_box);
        let hosts = hosts::Hosts::new(editor_body);
        let form = gtk::Box::builder()
            .css_classes(["host-page"])
            .orientation(Vertical)
            .hexpand(true)
            .vexpand(true)
            .visible(false)
            .build();
        form.append(&hosts.pages);
        let ask = center();
        let identity = line();
        identity.add_css_class("title-3");
        let detail = line();
        let password = gtk::PasswordEntry::builder()
            .placeholder_text(tr("Password", "密码"))
            .show_peek_icon(true)
            .build();
        ask.append(&identity);
        ask.append(&detail);
        let remember = gtk::CheckButton::with_label(tr("Save password", "保存密码"));
        let again = line();
        again.add_css_class("error");
        ask.append(&again);
        ask.append(&password);
        ask.append(&remember);
        Self {
            hosts,
            news: marks::News::new(),
            form,
            group,
            protocol,
            was_telnet: Cell::default(),
            telnet_warning,
            mosh_jump_hint,
            startup_command,
            telnet_charset,
            telnet_backspace,
            login_command,
            forward_ports,
            forward_ports_hint,
            conflict_box,
            conflict_blocked: Cell::default(),
            conflict_refreshing: Cell::default(),
            remember,
            again,
            change,
            clear,
            details: gtk::Button::builder()
                .label(tr("Details", "详情"))
                .visible(false)
                .valign(gtk::Align::Center)
                .build(),
            keys,
            network,
            remote,
            name,
            editing: RefCell::default(),
            cards: RefCell::default(),
            configured: RefCell::default(),
            save: gtk::Button::with_label(tr("Save", "保存")),
            hint: hint::Hint::new(),
            notice,
            invalid,
            below,
            fields,
            buttons: gtk::Box::new(Horizontal, 8),
            revealing: RefCell::default(),
            refused: RefCell::default(),
            address,
            user,
            port,
            connect: button(tr("Save and connect", "保存并连接")),
            ask,
            identity,
            detail,
            password,
            answer: button(""),
            cancel_login: gtk::Button::with_label(tr("Cancel", "取消")),
            question: Cell::default(),
        }
    }
}

impl Controls {
    fn place_error(&self, field: Option<&gtk::ListBoxRow>) {
        let holder = self.below.child().and_downcast::<adw::Bin>().unwrap();
        if self.below.parent().is_some() {
            self.fields.remove(&self.below);
            holder.set_child(gtk::Widget::NONE);
        } else if self.invalid.parent().is_some() {
            self.hosts.editor_body.remove(&self.invalid);
        }
        let margin = if field.is_some() { 12 } else { 0 };
        self.invalid.set_margin_start(margin);
        self.invalid.set_margin_end(margin);
        self.invalid.set_margin_top(margin);
        self.invalid.set_margin_bottom(margin);
        if let Some(field) = field {
            holder.set_child(Some(&self.invalid));
            self.fields.insert(&self.below, field.index() + 1);
        } else {
            let body = &self.hosts.editor_body;
            body.insert_child_after(&self.invalid, Some(&self.conflict_box));
        }
    }

    /// Scrolls the form until everything from the one to the other is in sight.
    pub(super) fn reveal(&self, first: &impl IsA<gtk::Widget>, last: &impl IsA<gtk::Widget>) {
        const MARGIN: f64 = 12.;
        let first = first.upcast_ref().downgrade();
        let last = last.upcast_ref().downgrade();
        let laid_out = Cell::new(false);
        let step = self.hosts.editor_body.add_tick_callback(move |body, _| {
            // What has just come in only gets its place with this frame.
            if !laid_out.replace(true) {
                return ControlFlow::Continue;
            }
            let page = body.ancestor(gtk::ScrolledWindow::static_type());
            if let Some(page) = page.and_downcast::<gtk::ScrolledWindow>()
                && let Some(first) = first.upgrade().and_then(|w| w.compute_bounds(&page))
                && let Some(last) = last.upgrade().and_then(|w| w.compute_bounds(&page))
            {
                let scroll = page.vadjustment();
                let top = scroll.value() + f64::from(first.y());
                let end = scroll.value() + f64::from(last.y() + last.height());
                let low = end + MARGIN - scroll.page_size();
                // This also ends the way on which GTK follows the keyboard.
                scroll.set_value(scroll.value().max(low).min(top - MARGIN));
            }
            ControlFlow::Break
        });
        if let Some(earlier) = self.revealing.replace(Some(step)) {
            earlier.remove();
        }
    }
}

/// Why an entry can't be opened here. A setting has no words but its own name.
pub(super) fn config_reason(card: &Value) -> String {
    let reason = card["reason"].as_str().unwrap_or_default();
    let text = moke_desktop::message::text(&format!("config.{reason}"), chinese());
    let text = text.unwrap_or(reason);
    match card["reasonJump"].as_str().filter(|s| !s.is_empty()) {
        Some(jump) => {
            let hop = tr("Jump host", "跳板机");
            format!("{hop} {jump}{}{text}", tr(": ", "："))
        }
        None => text.to_owned(),
    }
}

impl Window {
    pub(super) fn setup(self: &Rc<Self>) {
        self.install_keys();
        self.install_hosts();
        self.install_network_picker();
        let side = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new(tr("Sessions", "会话"), "")));
        side.add_top_bar(&header);
        let bar = adw::HeaderBar::new();
        self.install_settings(&bar);
        bar.set_title_widget(Some(&self.title));
        let menu = self.controls.news.button.clone();
        menu.set_tooltip_text(Some(tr("Show sessions", "显示会话")));
        menu.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.split.set_show_sidebar(true)
        ));
        bar.pack_start(&menu);
        for (head, sidebar) in [(&header, true), (&bar, false)] {
            let buttons = gtk::Box::new(Horizontal, 0);
            let add = self.launcher();
            let ssh = gtk::Button::from_icon_name("network-server-symbolic");
            ssh.set_tooltip_text(Some(tr("Hosts", "主机")));
            ssh.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.show_form()
            ));
            buttons.append(&add);
            buttons.append(&ssh);
            if sidebar {
                let hide = gtk::Button::from_icon_name("sidebar-show-symbolic");
                hide.set_tooltip_text(Some(tr("Hide sessions", "隐藏会话")));
                hide.connect_clicked(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |_| {
                        ui.split.set_show_sidebar(false);
                        ui.focus_input();
                    }
                ));
                head.pack_start(&hide);
                head.pack_end(&buttons);
            } else {
                head.pack_start(&buttons);
                for widget in [menu.upcast_ref::<gtk::Widget>(), buttons.upcast_ref()] {
                    self.split
                        .bind_property("show-sidebar", widget, "visible")
                        .invert_boolean()
                        .sync_create()
                        .build();
                }
            }
        }
        self.install_sidebar();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&self.list)
            .build();
        side.set_content(Some(&scroll));
        self.split.set_sidebar(Some(&side));
        let c = &self.controls;
        for (box_, buttons, action, login) in [
            (&c.hosts.editor_body, &c.buttons, &c.connect, false),
            (&c.ask, &gtk::Box::new(Horizontal, 8), &c.answer, true),
        ] {
            buttons.set_halign(gtk::Align::End);
            let cancel = if login {
                c.cancel_login.clone()
            } else {
                gtk::Button::with_label(tr("Cancel", "取消"))
            };
            cancel.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| {
                    if login {
                        ui.cancel_login();
                    } else {
                        ui.cancel_editor();
                    }
                }
            ));
            buttons.append(&cancel);
            if !login {
                buttons.append(&c.save);
            }
            buttons.append(action);
            box_.append(buttons);
        }
        c.save.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.submit_host(false)
        ));
        c.clear.connect_active_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.update_password_editor()
        ));
        c.protocol.connect_selected_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.update_protocol_fields(true)
        ));
        c.remote.enable.connect_active_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |sw| ui.controls.startup_command.set_sensitive(!sw.is_active())
        ));
        for watched in [&c.user, &c.address, &c.port] {
            watched.connect_changed(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.update_password_editor()
            ));
        }
        self.watch_fields();
        c.details.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.show_detail()
        ));
        c.hint.action.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.verify_change()
        ));
        c.hint.alternative.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.restart(true)
        ));
        c.connect.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.submit_host(true)
        ));
        for line in [
            &c.address,
            &c.port,
            &c.user,
            &c.name,
            &c.group,
            c.change.upcast_ref(),
            &c.startup_command,
            &c.forward_ports,
        ] {
            line.connect_entry_activated(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.submit_host(true)
            ));
        }
        c.answer.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.answer()
        ));
        c.password.connect_activate(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.answer()
        ));
        let content = gtk::Box::new(Vertical, 0);
        content.append(&c.form);
        for panel in [&c.ask, &c.remote.panel] {
            let scroll = gtk::ScrolledWindow::builder()
                .child(panel)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .build();
            panel
                .bind_property("visible", &scroll, "visible")
                .sync_create()
                .build();
            content.append(&scroll);
        }
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&self.screen));
        self.install_find(&overlay);
        self.screen
            .bind_property("visible", &overlay, "visible")
            .sync_create()
            .build();
        content.append(&overlay);
        c.hint.bar.append(&c.details);
        overlay.add_overlay(&c.hint.bar);
        overlay.add_overlay(&self.uploads.body);
        let main = adw::ToolbarView::new();
        main.add_top_bar(&bar);
        self.toast.set_child(Some(&content));
        main.set_content(Some(&self.toast));
        self.split.set_content(Some(&main));
        self.window.set_content(Some(&self.split));
        context::keep_menus_clear(&self.window);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_released(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_, _, code, _| ui.released(code)
        ));
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[weak]
            menu,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, key, code, state| {
                use gdk::{Key, ModifierType as M};
                if ui.window.visible_dialog().is_some()
                    || ui.screen.has_focus() && ui.screen.composing()
                    || state.intersects(M::SUPER_MASK | M::META_MASK)
                    || gtk::prelude::GtkWindowExt::focus(&ui.window)
                        .is_some_and(|f| f.ancestor(gtk::Popover::static_type()).is_some())
                {
                    return Propagation::Proceed;
                }
                let mods = state & (M::CONTROL_MASK | M::SHIFT_MASK | M::ALT_MASK);
                let command = mods == M::CONTROL_MASK | M::SHIFT_MASK;
                if !ui.controls.form.is_visible() && ui.numbered(key, code, mods) {
                    return Propagation::Stop;
                }
                let key = if command || mods == M::CONTROL_MASK {
                    crate::input::shortcut_key(&ui.screen.display(), key, code)
                } else {
                    key
                };
                if key == Key::F6 && mods == M::CONTROL_MASK && ui.screen.has_focus() {
                    if ui.split.shows_sidebar() {
                        ui.list.grab_focus();
                    } else {
                        menu.grab_focus();
                    }
                } else if key == Key::F6
                    && mods.is_empty()
                    && !ui.screen.has_focus()
                    && ui.screen.focus().is_some()
                {
                    ui.screen.grab_focus();
                } else if command && key.to_lower() == Key::h {
                    ui.show_form();
                } else if command && key.to_lower() == Key::b {
                    let show = !ui.split.shows_sidebar();
                    ui.split.set_show_sidebar(show);
                    if !show {
                        ui.focus_input();
                    }
                } else if mods == M::CONTROL_MASK && key == Key::comma {
                    ui.show_settings();
                } else if (mods == M::CONTROL_MASK || command && key == Key::plus)
                    && ui.settings.font_key(key)
                {
                    return Propagation::Stop;
                } else if command && key.to_lower() == Key::f {
                    ui.open_find();
                } else if key == Key::Escape && ui.find.bar.is_visible() {
                    ui.close_find(true);
                } else if matches!(key, Key::Return | Key::KP_Enter)
                    && ui.find.bar.is_visible()
                    && gtk::prelude::GtkWindowExt::focus(&ui.window)
                        .is_some_and(|w| w == ui.find.entry || w.is_ancestor(&ui.find.entry))
                {
                    ui.find_step(mods.contains(M::SHIFT_MASK));
                } else if command && key.to_lower() == Key::j {
                    ui.next_waiting();
                } else if command && key.to_lower() == Key::t {
                    ui.open_pane(None);
                } else if command && key.to_lower() == Key::w {
                    if !ui.controls.form.is_visible() {
                        ui.check_close(ui.focus.get().view);
                    }
                } else if (mods == M::CONTROL_MASK || command)
                    && matches!(key, Key::Tab | Key::ISO_Left_Tab)
                {
                    ui.cycle(mods.contains(M::SHIFT_MASK));
                } else if key == Key::Escape && ui.controls.ask.is_visible() {
                    ui.cancel_login();
                } else if key == Key::Escape && ui.controls.remote.panel.is_visible() {
                    ui.close(ui.focus.get().view);
                } else if key == Key::Escape && ui.controls.form.is_visible() {
                    if ui.controls.hosts.editing_page() {
                        ui.cancel_editor();
                    } else if !ui.controls.hosts.filter.text().is_empty() {
                        ui.controls.hosts.filter.set_text("");
                    } else {
                        ui.back_to_terminal();
                    }
                } else {
                    return Propagation::Proceed;
                }
                Propagation::Stop
            }
        ));
        self.window.add_controller(keys);
    }

    pub(super) fn show_form(self: &Rc<Self>) {
        if self.controls.form.is_visible() {
            return;
        }
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
        self.close_find(false);
        self.reset_pointer();
        self.screen.accept(None);
        self.controls.password.set_text("");
        self.controls.question.set(None);
        self.controls.ask.set_visible(false);
        self.screen.set_visible(false);
        self.controls.hint.hide();
        self.controls.remote.panel.set_visible(false);
        let c = &self.controls;
        c.invalid.set_visible(false);
        c.hosts.pages.set_visible_child_name("list");
        c.form.set_visible(true);
        self.watch();
        self.title.set_title(tr("Hosts", "主机"));
        self.title.set_subtitle("");
        self.select_current();
        if self.listing.get().is_none() && self.saving.get().is_none() {
            c.notice.set_visible(false);
            c.connect.set_sensitive(false);
            c.save.set_sensitive(false);
            self.request_hosts_data();
        }
        self.draw_host_cards();
        c.hosts.filter.grab_focus();
    }
    pub(super) fn reload_sources(&self) {
        if self.controls.form.is_visible()
            && !self.controls.hosts.editing_page()
            && self.saving.get().is_none()
            && !self.closing.get()
        {
            self.request_hosts_data();
        }
    }

    fn set_temporary(&self, temporary: bool) {
        let c = &self.controls;
        c.hosts.temporary.set(temporary);
        c.notice.set_text(tr(
            "Saved hosts and fingerprints are discarded when you quit.",
            "已保存的主机和指纹在退出后不保留。",
        ));
        c.notice.set_visible(temporary);
        c.connect.set_label(if temporary {
            tr("Connect", "连接")
        } else {
            tr("Save and connect", "保存并连接")
        });
    }
    /// Tells what is wrong until the field that it is about has another value or is out of sight,
    /// or the host is saved again. It stands below that field, or else beside the buttons.
    pub(super) fn form_error(&self, message: &str, field: Option<gtk::Widget>) {
        let c = &self.controls;
        c.place_error(field.as_ref().and_then(|f| f.downcast_ref()));
        let about = field.map(|field| {
            let wrong = self.value_of(&field);
            (field, wrong)
        });
        c.refused.replace(about);
        c.invalid.set_text(message);
        c.invalid.set_visible(true);
        // The label may have just moved to another row and not yet be mapped.
        c.hosts
            .editor_body
            .announce(message, gtk::AccessibleAnnouncementPriority::Medium);
    }
    /// After a host was not saved: what is wrong comes into sight, and the keyboard to where that
    /// can be put right, or else to the button that was pressed.
    pub(super) fn show_error(&self, connect: bool) {
        let c = &self.controls;
        let field = c.refused.borrow().as_ref().map(|(field, _)| field.clone());
        if let Some(field) = field {
            // A list without a choice can't have it, but what fills that list can.
            if !field.grab_focus() {
                field.child_focus(gtk::DirectionType::TabForward);
            }
            c.reveal(&field, &c.invalid);
        } else {
            (if connect { &c.connect } else { &c.save }).grab_focus();
            c.reveal(&c.invalid, &c.buttons);
        }
    }
    fn value_of(&self, field: &gtk::Widget) -> String {
        let c = &self.controls;
        if let Some(text) = field.dynamic_cast_ref::<gtk::Editable>() {
            text.text().into()
        } else if field == c.keys.choose.upcast_ref::<gtk::Widget>() {
            c.keys.wanted_key_id.borrow().clone()
        } else if field == c.keys.jump.upcast_ref::<gtk::Widget>() {
            c.keys.selected_jump_id()
        } else if field == c.network.field().upcast_ref::<gtk::Widget>() {
            c.network.id()
        } else {
            c.keys.auth.selected().to_string()
        }
    }
    /// Takes the error back once it no longer holds. Another field says nothing about it, and
    /// neither does a list that was read again.
    pub(super) fn recheck(&self) {
        let c = &self.controls;
        let over = |(field, wrong): &mut (gtk::Widget, String)| {
            !field.get_visible() || self.value_of(field) != *wrong
        };
        if c.refused.borrow_mut().take_if(over).is_some() {
            c.invalid.set_visible(false);
        }
    }
    fn watch_fields(self: &Rc<Self>) {
        let c = &self.controls;
        let texts: [&gtk::Editable; 5] = [
            c.address.upcast_ref(),
            c.user.upcast_ref(),
            c.port.upcast_ref(),
            c.forward_ports.upcast_ref(),
            c.change.upcast_ref(),
        ];
        for field in texts {
            field.connect_changed(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.recheck()
            ));
        }
        let choices = [
            &c.keys.auth,
            &c.keys.choose,
            &c.keys.jump,
            c.network.field(),
        ];
        for field in choices {
            field.connect_selected_notify(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.recheck()
            ));
        }
        let texts = texts.map(|field| field.upcast_ref::<gtk::Widget>());
        for field in texts.into_iter().chain(choices.map(|f| f.upcast_ref())) {
            field.connect_visible_notify(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| ui.recheck()
            ));
        }
    }
    fn field_of(&self, code: &str) -> Option<gtk::Widget> {
        let c = &self.controls;
        Some(match code {
            "address" => c.address.clone().upcast(),
            "user" => c.user.clone().upcast(),
            "port" => c.port.clone().upcast(),
            "forwardPorts" => c.forward_ports.clone().upcast(),
            "selectAuth" => c.keys.auth.clone().upcast(),
            "selectKey" | "keyMissing" => c.keys.choose.clone().upcast(),
            "selectJump" | "jumpMissing" | "jumpCycle" | "jumpChain" | "jumpUnsupported"
            | "jumpKeyMissing" => c.keys.jump.clone().upcast(),
            "networkMissing" | "CONTROL_CHANGED" => match c.keys.has_jump() {
                true => c.keys.jump.clone().upcast(),
                false => c.network.field().clone().upcast(),
            },
            _ => return None,
        })
    }
    pub(super) fn storage_error<'a>(&self, code: &'a str) -> &'a str {
        match (code, self.profile.as_ref().and_then(Profile::status)) {
            ("read" | "write", Some(State::Denied)) => "keyring.denied",
            ("read" | "write", Some(State::Locked)) => "keyring.locked",
            ("read" | "write", Some(State::Missing | State::Invalid)) => "keyring.missing",
            ("read" | "write", Some(State::Unavailable)) => "keyring.unavailable",
            _ => code,
        }
    }
    /// Why a session can't be opened.
    pub(super) fn session_error(&self, code: &str, config: bool) -> &'static str {
        let place = if config { "session.config" } else { "session" };
        message(&format!("{place}.{}", self.storage_error(code)))
    }
    pub(super) fn host_error(&self, code: &str) {
        let text = message(self.storage_error(code));
        if self.controls.hosts.editing_page() {
            self.form_error(text, self.field_of(code));
        } else {
            self.controls
                .hosts
                .list_error
                .replace(Some(text.to_owned()));
        }
    }
    pub(super) fn hosts(self: &Rc<Self>, event: &Value) {
        let c = &self.controls;
        let data = &event["data"];
        let Some(cards) = data["hosts"].as_array().filter(|_| event["status"] == "ok") else {
            let code = event["code"].as_str().unwrap_or("read");
            if c.hosts.editing_page() && c.conflict_refreshing.replace(false) {
                self.show_editor_conflict(self.storage_error(code));
            } else {
                self.host_error(code);
                self.draw_host_cards();
            }
            return;
        };
        // A popover can reactivate the window. Keep the live card and its
        // keyboard focus when the refresh brings back the same catalog.
        let was_temporary = c.hosts.temporary.get();
        c.hosts.list_error.replace(None);
        self.set_temporary(
            self.profile.is_none()
                || self.profile.as_ref().and_then(Profile::status) == Some(State::Temporary),
        );
        let selected = c.keys.selected_jump_id();
        let self_id = c
            .editing
            .borrow()
            .as_ref()
            .and_then(|h| h["id"].as_str())
            .unwrap_or_default()
            .to_owned();
        let same_hosts = c.cards.replace(cards.clone()) == *cards;
        // Keep the selected route pinned until a conflict is resolved. New
        // hosts have no saved card to compare, so refresh their jump now.
        if !(c.conflict_refreshing.get() && c.editing.borrow().is_some()) {
            let review = c
                .hosts
                .editing_page()
                .then(|| self.review_host(&Value::Null, false));
            let clearing = c.clear.is_active();
            c.keys.jumps(cards, &self_id, &Value::String(selected));
            if review.as_ref().is_some_and(|r| r["resetPassword"] == true) {
                c.change.set_text("");
                c.clear.set_active(false);
                if review.as_ref().is_some_and(|r| r["promptPassword"] == true) {
                    self.prompt_password();
                }
            } else if clearing && c.clear.is_visible() {
                c.clear.set_active(true);
            }
        }
        let error = data["configError"].as_str().map(str::to_owned);
        let configured = data["config"]
            .as_array()
            .filter(|_| error.is_none())
            .cloned()
            .unwrap_or_default();
        let previous_default = c.hosts.default_host.replace(data["default"].clone());
        let changed = !same_hosts
            || previous_default != data["default"]
            || c.hosts.temporary.get() != was_temporary
            || *c.hosts.config_error.borrow() != error
            || *c.configured.borrow() != configured;
        c.hosts.config_error.replace(error);
        c.configured.replace(configured);
        c.hosts.add.set_sensitive(true);
        if c.hosts.editing_page() && c.conflict_refreshing.replace(false) {
            self.finish_conflict_refresh();
            return;
        }
        if !c.conflict_blocked.get() {
            c.connect.set_sensitive(true);
            c.save.set_sensitive(true);
        }
        let waits = !c.hosts.catalog_drawn.get() || c.hosts.pending_draw.get();
        if !c.hosts.editing_page() && (changed || waits) {
            self.draw_host_cards();
        }
    }

    pub(super) fn login_command_text(&self) -> String {
        let buffer = self.controls.login_command.buffer();
        let (start, end) = buffer.bounds();
        buffer.text(&start, &end, false).to_string()
    }

    pub(super) fn update_mosh_jump_hint(&self) {
        let c = &self.controls;
        c.mosh_jump_hint
            .set_visible(c.protocol.selected() == 1 && c.keys.has_jump());
    }

    pub(super) fn update_protocol_fields(&self, switched: bool) {
        let c = &self.controls;
        let telnet = c.protocol.selected() == 2;
        let was_telnet = c.was_telnet.replace(telnet);
        if switched {
            let port = c.port.text();
            if let Some(next) = moke_desktop::switched_host_port(port.trim(), was_telnet, telnet) {
                c.port.set_text(&next.to_string());
            }
        }
        c.user.set_visible(!telnet);
        c.keys.auth.set_visible(!telnet);
        c.keys
            .choose
            .set_visible(!telnet && c.keys.auth.selected() == 1);
        c.remote.enable.set_visible(!telnet);
        c.startup_command.set_visible(!telnet);
        c.startup_command
            .set_sensitive(!c.remote.enable.is_active());
        c.forward_ports.set_visible(!telnet);
        c.forward_ports_hint.set_visible(!telnet);
        c.telnet_warning.set_visible(telnet);
        c.telnet_charset.set_visible(telnet);
        c.telnet_backspace.set_visible(telnet);
        if telnet {
            c.change.set_text("");
        }
        self.update_mosh_jump_hint();
        self.update_password_editor();
    }

    pub(super) fn update_password_editor(&self) {
        let c = &self.controls;
        let telnet = c.protocol.selected() == 2;
        let password_auth = !telnet && c.keys.auth.selected() == 0;
        let port = moke_desktop::form_port(&c.port.text(), 1);
        let saved = password_auth
            && c.editing.borrow().as_ref().is_some_and(|h| {
                h["passwordSaved"] == true
                    && h["user"].as_str().unwrap_or_default() == c.user.text().trim()
                    && h["address"].as_str().unwrap_or_default() == c.address.text().trim()
                    && port.is_some_and(|p| h["port"] == p)
                    && (c.keys.has_jump()
                        || h["networkId"].as_str().unwrap_or_default() == c.network.id())
                    && h["jumpHostId"].as_str().unwrap_or_default() == c.keys.selected_jump_id()
            });
        c.clear.set_visible(saved);
        if !saved {
            c.clear.set_active(false);
        }
        let show_input = password_auth && !c.clear.is_active();
        c.change.set_visible(show_input);
        c.change.set_title(if saved {
            tr("Password (saved)", "密码（已保存）")
        } else {
            tr("Password (enter when connecting)", "密码（连接时输入）")
        });
        if !show_input {
            c.change.set_text("");
        }
    }

    fn show_detail(&self) {
        let panes = self.panes.borrow();
        let Some(p) = panes
            .iter()
            .find(|p| p.view == self.focus.get().view && p.session["stage"] == "disconnected")
        else {
            return;
        };
        let Some(detail) = p.session["failureDetail"].as_str() else {
            return;
        };
        let label = line();
        label.set_text(detail);
        drop(panes);
        let dialog = adw::AlertDialog::new(Some(tr("Details", "详情")), None);
        dialog.set_extra_child(Some(&label));
        dialog.add_response("close", tr("Close", "关闭"));
        dialog.set_close_response("close");
        dialog.present(Some(&self.window));
    }

    pub(super) fn edit_host(&self, card: Option<Value>) {
        let c = &self.controls;
        let item = card.as_ref().unwrap_or(&Value::Null);
        let proto = match item["protocol"].as_str() {
            Some("telnet") => 2,
            Some("mosh") => 1,
            _ => 0,
        };
        let telnet = proto == 2;
        c.was_telnet.set(telnet);
        c.protocol.set_selected(proto);
        c.name.set_text(item["name"].as_str().unwrap_or_default());
        c.group.set_text(item["group"].as_str().unwrap_or_default());
        c.address
            .set_text(item["address"].as_str().unwrap_or_default());
        c.user.set_text(item["user"].as_str().unwrap_or_default());
        let port = item["port"]
            .as_u64()
            .unwrap_or(if telnet { 23 } else { 22 });
        c.port.set_text(&port.to_string());
        let was_key = c.keys.auth.selected() == 1;
        c.keys.edit(item, &c.cards.borrow());
        self.edit_network(item);
        if was_key || (telnet && c.keys.auth.selected() == 1) {
            // Setting the same authentication method emits no selection change.
            self.reload_editor_keys();
        }
        c.remote.enable.set_active(item["tmux"] == true);
        c.startup_command
            .set_text(item["startupCommand"].as_str().unwrap_or_default());
        c.telnet_charset
            .set_selected(if item["telnetCharset"] == "GB18030" {
                1
            } else {
                0
            });
        c.telnet_backspace
            .set_selected(if item["telnetBackspace"] == "CTRL_H" {
                1
            } else {
                0
            });
        c.login_command
            .buffer()
            .set_text(item["loginCommand"].as_str().unwrap_or_default());
        c.forward_ports
            .set_text(item["forwardPorts"].as_str().unwrap_or_default());
        c.editing.replace(card);
        c.change.set_text("");
        c.clear.set_active(false);
        self.clear_conflict();
        self.update_protocol_fields(false);
    }

    pub(super) fn delete_host(self: &Rc<Self>, card: Value) {
        let dialog = destructive(
            tr("Delete host?", "删除主机？"),
            tr("This can't be undone.", "此操作无法撤销。"),
            "delete",
            tr("Delete", "删除"),
        );
        let label = line();
        label.set_selectable(false);
        label.set_text(&format!(
            "{}\n{}",
            hosts::host_name(&card),
            hosts::endpoint_text(&card, false)
        ));
        dialog.set_extra_child(Some(&label));
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, answer| {
                    if answer == "delete"
                        && ui.controls.form.is_visible()
                        && ui.saving.get().is_none()
                    {
                        let mut command = card.clone();
                        command["op"] = "deleteHost".into();
                        ui.save_action(command, false);
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
    }

    pub(super) fn cancel_form(&self) {
        if let Some((id, _)) = self.controls.keys.pending.take() {
            self.retire(id);
        }
        if let Some(id) = self.listing.take() {
            self.retire(id);
        }
        if let Some(id) = self.controls.hosts.shells_listing.take() {
            self.retire(id);
        }
        if let Some((id, _)) = self.saving.take() {
            self.retire(id);
        }
        self.clear_conflict();
        self.controls.login_command.buffer().set_text("");
        self.controls.form.set_visible(false);
        self.controls.form.set_sensitive(true);
        self.controls.hosts.pages.set_visible_child_name("list");
        self.edit_host(None);
    }
    /// What can be seen to be wrong without asking the host catalog, in the order of the form.
    fn wrong_field(&self, telnet: bool) -> Option<&'static str> {
        let c = &self.controls;
        if !moke_desktop::form_host(&c.address.text()) {
            Some("address")
        } else if moke_desktop::form_port(&c.port.text(), 1).is_none() {
            Some("port")
        } else {
            (!telnet && !moke_desktop::form_username(&c.user.text())).then_some("user")
        }
    }
    fn submit_host(&self, connect: bool) {
        let c = &self.controls;
        if self.saving.get().is_some()
            || !c.form.is_visible()
            || !c.hosts.editing_page()
            || !c.connect.is_sensitive()
            || c.conflict_blocked.get()
        {
            return;
        }
        c.invalid.set_visible(false);
        let telnet = c.protocol.selected() == 2;
        let protocol = match c.protocol.selected() {
            1 => "mosh",
            2 => "telnet",
            _ => "ssh",
        };
        if let Some(code) = self.wrong_field(telnet) {
            self.host_error(code);
            self.show_error(connect);
            return;
        }
        let charset = if c.telnet_charset.selected() == 1 {
            "GB18030"
        } else {
            "UTF_8"
        };
        let backspace = if c.telnet_backspace.selected() == 1 {
            "CTRL_H"
        } else {
            "DEL"
        };
        let user = if telnet {
            String::new()
        } else {
            c.user.text().to_string()
        };
        let mut command = json!({
            "op": "saveHost",
            "networkId": c.network.id(),
            "protocol": protocol,
            "name": c.name.text().as_str(),
            "group": c.group.text().as_str(),
            "address": c.address.text().as_str(),
            "user": user,
            "port": moke_desktop::form_port(&c.port.text(), 1),
            "loginCommand": self.login_command_text(),
            "telnetCharset": charset,
            "telnetBackspace": backspace,
            "tmux": !telnet && c.remote.enable.is_active(),
        });
        if !telnet {
            command["startupCommand"] = c.startup_command.text().as_str().into();
            command["forwardPorts"] = c.forward_ports.text().as_str().into();
        }
        if let Some(card) = c.editing.borrow().as_ref() {
            for name in ["id", "revision", "source"] {
                command[name] = card[name].clone();
            }
        }
        if let Err(code) = c.keys.apply(&mut command, telnet) {
            self.host_error(code);
            self.show_error(connect);
            return;
        }
        self.save_action(command, connect);
    }
    pub(super) fn save_action(&self, command: Value, connect: bool) {
        let c = &self.controls;
        let id = if command["op"] == "saveHost"
            && command["protocol"] != "telnet"
            && command["auth"] == "password"
        {
            // It stays in the form until the host is saved or the form is left.
            let password = moke_desktop::remote::InputText::new(c.change.text().into());
            if (c.clear.is_visible() && c.clear.is_active()) || !password.is_empty() {
                self.secret_command(command, &[("password", &password)])
            } else {
                self.request(command)
            }
        } else {
            self.request(command)
        };
        if let Some(id) = id {
            self.saving.set(Some((id, connect)));
            gtk::prelude::GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
            self.controls.form.set_sensitive(false);
        }
    }

    pub(super) fn focus_input(&self) {
        let c = &self.controls;
        if c.form.is_visible() {
            if c.hosts.editing_page() {
                c.address.grab_focus();
            } else {
                c.hosts.filter.grab_focus();
            }
        } else if c.remote.panel.is_visible() {
            c.remote.browser.grab_focus();
        } else if c.ask.is_visible() {
            if c.password.is_visible() {
                c.password.grab_focus();
            } else {
                c.cancel_login.grab_focus();
            }
        } else {
            self.screen.grab_focus();
        }
    }
    pub(super) fn show_prompt(&self, data: Option<&Value>) {
        let c = &self.controls;
        let key = data.and_then(|q| {
            Some((
                self.focus.get().view,
                q["attempt"].as_u64()?,
                q["ask"].as_u64()?,
            ))
        });
        self.screen
            .set_visible(key.is_none() && !c.remote.panel.is_visible());
        c.ask.set_visible(key.is_some());
        if c.question.replace(key) == key {
            return;
        }
        c.password.set_text("");
        c.remember.set_active(false);
        c.remember.set_visible(false);
        c.again.set_visible(false);
        if let Some(q) = data {
            let host = q["address"].as_str().unwrap_or_default();
            let user = q["user"].as_str().unwrap_or_default();
            let hop = if q["jump"] == true {
                format!("{} ", tr("Jump host", "跳板机"))
            } else {
                String::new()
            };
            let network = q["networkName"]
                .as_str()
                .map(|n| format!(" · {n}"))
                .unwrap_or_default();
            c.identity
                .set_text(&format!("{hop}{user}@{host} · {}{network}", q["port"]));
            let trust = q["kind"] == "trust";
            if q["kind"] == "password" {
                let saved = self
                    .panes
                    .borrow()
                    .iter()
                    .find(|p| p.view == self.focus.get().view)
                    .is_some_and(|p| p.session["source"] == "saved" || q["command"].is_u64());
                c.remember.set_visible(
                    saved
                        && self
                            .profile
                            .as_ref()
                            .is_some_and(|profile| profile.status().is_none()),
                );
                if q["again"] == true {
                    c.again.set_text(message("passwordRejected"));
                    c.again.set_visible(true);
                }
            }
            c.password
                .set_placeholder_text(Some(if q["kind"] == "passphrase" {
                    tr("Key passphrase", "私钥口令")
                } else {
                    tr("Password", "密码")
                }));
            c.password.set_visible(!trust);
            c.detail.set_visible(trust);
            if trust {
                c.detail.set_text(&format!(
                    "{}\n{}\n{}",
                    tr("Verify the server fingerprint", "核实服务器指纹"),
                    q["algorithm"].as_str().unwrap_or_default(),
                    q["fingerprint"].as_str().unwrap_or_default()
                ));
            }
            if trust {
                c.answer.remove_css_class("suggested-action");
            } else {
                c.answer.add_css_class("suggested-action");
            }
            c.answer.set_sensitive(true);
            c.answer.set_label(if trust {
                tr("Trust and connect", "信任并连接")
            } else {
                tr("Sign in", "登录")
            });
        }
        self.focus_input();
    }

    fn answer(&self) {
        use moke_desktop::remote::InputText;
        let c = &self.controls;
        let Some((view, attempt, ask)) = c.question.get() else {
            return;
        };
        if self.focus.get().view != view || !c.answer.is_sensitive() {
            return;
        }
        let mut command = json!({"op":"answer","view":view,"attempt":attempt,"ask":ask});
        let accepted = if c.password.is_visible() {
            // Keep the password out of the command tree and wipe the serialized copy.
            let secret = InputText::new(c.password.text().into());
            c.password.set_text("");
            if c.remember.is_visible() && c.remember.is_active() {
                command["save"] = true.into();
            }
            c.remember.set_active(false);
            self.secret_command(command, &[("value", &secret)])
        } else {
            command["accept"] = true.into();
            let request = self.request(command);
            if request.is_some()
                && let Some(pane) = self.panes.borrow_mut().iter_mut().find(|p| p.view == view)
            {
                pane.trust = pane.prompt.as_ref().and_then(Trust::from_prompt);
            }
            request
        };
        c.answer.set_sensitive(accepted.is_none());
    }

    pub(super) fn confirm_close(self: &Rc<Self>, view: u64, note: &str) {
        self.confirming.set(true);
        let dialog = destructive(
            if view == 0 {
                tr("Close window?", "关闭窗口？")
            } else {
                tr("Close this session?", "关闭此会话？")
            },
            note,
            "close",
            tr("Close", "关闭"),
        );
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, response| {
                    ui.confirming.set(false);
                    if response == "close" {
                        ui.close(view);
                    } else if !ui.controls.form.is_visible() {
                        ui.focus_input();
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
    }

    /// Takes the question about a paste away. That is its answer, too.
    pub(super) fn end_paste(&self) {
        let asked = self.pasting.borrow().clone();
        if let Some((_, dialog)) = asked {
            dismiss_dialog(&dialog);
        }
    }
    pub(super) fn ask_paste(self: &Rc<Self>, view: u64, data: &Value) {
        let focus = self.focus.get();
        let token = data["token"].clone();
        let over = data["closed"] == true;
        if !over || self.pasting.borrow().as_ref().is_some_and(|p| p.0 == token) {
            self.end_paste();
        }
        if over {
            return;
        }
        let lines = data["first"]
            .as_array()
            .and_then(|items| items.iter().map(Value::as_str).collect::<Option<Vec<_>>>());
        let Some(lines) = lines.filter(|lines| {
            !lines.is_empty() && focus.view == view && self.screen.focus() == Some(focus)
        }) else {
            self.request(json!({"op":"pasteDecision","view":view,"token":token,"accept":false}));
            return;
        };
        let count = data["lines"].as_u64().unwrap_or(lines.len() as u64);
        let title = match count {
            1 => tr("Paste 1 line of text?", "粘贴 1 行文本？").to_owned(),
            n => tr("Paste {} lines of text?", "粘贴 {} 行文本？").replace("{}", &n.to_string()),
        };
        let prompt = adw::AlertDialog::new(
            Some(&title),
            Some(tr(
                "The current program will run the pasted text line by line.",
                "当前程序会逐行执行粘贴的内容。",
            )),
        );
        let preview = line();
        preview.set_text(&lines.join("\n"));
        // A text that can be selected would take the keyboard.
        preview.set_selectable(false);
        preview.set_xalign(0.);
        preview.set_lines(4);
        preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
        prompt.set_extra_child(Some(&preview));
        prompt.add_response("cancel", tr("Cancel", "取消"));
        prompt.add_response("paste", tr("Paste", "粘贴"));
        prompt.set_close_response("cancel");
        prompt.set_default_response(Some("paste"));
        self.pasting.replace(Some((token.clone(), prompt.clone())));
        prompt.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, response| {
                    ui.pasting.borrow_mut().take_if(|p| p.0 == token);
                    ui.request(json!({
                        "op": "pasteDecision",
                        "view": view,
                        "token": token,
                        "accept": response == "paste" && ui.screen.focus() == Some(focus)
                    }));
                }
            ),
        );
        prompt.connect_closed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                if ui.screen.focus() == Some(focus) && !ui.closing.get() {
                    ui.screen.grab_focus();
                }
            }
        ));
        prompt.present(Some(&self.window));
    }
}
