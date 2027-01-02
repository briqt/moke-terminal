// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

mod picker;
use super::*;
pub(super) use picker::Picker;
use std::{collections::HashMap, rc::Weak};

type Reply = Box<dyn FnOnce(&Rc<Window>, &Value)>;
type Update = Box<dyn Fn(&Panel)>;
type Draft = Box<dyn Fn(bool) -> Value>;

#[derive(Default)]
pub(super) struct Networks {
    replies: RefCell<HashMap<u64, Reply>>,
    panel: RefCell<Option<Rc<Panel>>>,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn net(code: &str) -> &'static str {
    message(&format!("network.{code}"))
}

impl Window {
    fn network_request(&self, body: Value, secret: Option<&str>, reply: Reply) -> bool {
        let id = match secret {
            Some(value) => self.secret_command(body, &[("password", value)]),
            None => self.request(body),
        };
        if let Some(id) = id {
            self.networks.replies.borrow_mut().insert(id, reply);
            true
        } else {
            false
        }
    }

    pub(super) fn network_result(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        let reply = self.networks.replies.borrow_mut().remove(&id);
        if let Some(reply) = reply {
            reply(self, event);
            return true;
        }
        false
    }

    pub(super) fn show_networks(self: &Rc<Self>, devices: Option<Value>) {
        if self.closing.get() || self.networks.panel.borrow().is_some() {
            return;
        }
        let panel = Panel::new(self);
        self.networks.panel.replace(Some(panel.clone()));
        panel.dialog.present(Some(&self.window));
        panel.watch(devices);
    }

    pub(super) fn reload_backup_networks(&self) {
        if self.controls.form.is_visible() && self.controls.hosts.editing_page() {
            self.refresh_network_choices();
        }
        if let Some(panel) = self
            .networks
            .panel
            .borrow()
            .clone()
            .filter(|p| !p.writing.get())
        {
            panel.states.take();
            if panel.secret.borrow().is_none() {
                panel.list(None);
            }
            panel.polling.set(false);
            panel.poll();
        }
    }
    pub(super) fn stop_network_panel(&self) {
        if let Some(panel) = self.networks.panel.take() {
            panel.clear();
            if let Some(timer) = panel.timer.take() {
                timer.remove();
            }
        }
    }

    pub(super) fn network_button(self: &Rc<Self>) -> gtk::Button {
        let button = gtk::Button::with_label(tr("Network", "网络"));
        button.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.show_networks(None)
        ));
        button
    }
}

struct Panel {
    ui: Weak<Window>,
    dialog: adw::Dialog,
    body: gtk::Box,
    scroll: gtk::ScrolledWindow,
    heading: adw::WindowTitle,
    toast: adw::ToastOverlay,
    timer: RefCell<Option<glib::SourceId>>,
    page: Cell<u64>,
    writing: Cell<bool>,
    polling: Cell<bool>,
    control: RefCell<String>,
    states: RefCell<Vec<Value>>,
    attempt: Cell<u64>,
    opened: Cell<Option<u64>>,
    secret: RefCell<Option<adw::PasswordEntryRow>>,
    update: RefCell<Option<Update>>,
}

impl Panel {
    fn new(ui: &Rc<Window>) -> Rc<Self> {
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(16)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(18)
            .margin_end(18)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&body)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        let heading = adw::WindowTitle::new(tr("Network", "网络"), "");
        header.set_title_widget(Some(&heading));
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&scroll));
        let toast = adw::ToastOverlay::new();
        toast.set_child(Some(&toolbar));
        let dialog = adw::Dialog::builder()
            .title(tr("Network", "网络"))
            .content_width(480)
            .content_height(530)
            .child(&toast)
            .build();
        dialog.connect_closed(glib::clone!(
            #[weak]
            ui,
            move |_| {
                ui.stop_network_panel();
                if !ui.closing.get() {
                    ui.network_request(
                        json!({"op":"networkWatch","on":false}),
                        None,
                        Box::new(|_, _| {}),
                    );
                    ui.refresh_network_choices();
                }
            }
        ));
        Rc::new(Self {
            ui: Rc::downgrade(ui),
            dialog,
            body,
            scroll,
            heading,
            toast,
            timer: Default::default(),
            page: Cell::new(0),
            writing: Cell::new(false),
            polling: Cell::new(false),
            control: Default::default(),
            states: Default::default(),
            attempt: Cell::new(0),
            opened: Cell::new(None),
            secret: Default::default(),
            update: Default::default(),
        })
    }

    fn watch(self: &Rc<Self>, devices: Option<Value>) {
        self.clear();
        let target = devices.clone();
        self.read(
            json!({"op":"networkWatch","on":true}),
            move |p| p.watch(target.clone()),
            move |p, _| {
                if let Some(row) = devices {
                    p.devices(&row);
                } else {
                    p.list(None);
                }
                p.poll();
                let weak = Rc::downgrade(p);
                let timer = glib::timeout_add_local(std::time::Duration::from_secs(2), move || {
                    let Some(p) = weak.upgrade() else {
                        return ControlFlow::Break;
                    };
                    p.poll();
                    ControlFlow::Continue
                });
                p.timer.replace(Some(timer));
            },
        );
    }

    fn clear(&self) {
        self.dialog.set_focus(gtk::Widget::NONE);
        self.page.set(self.page.get() + 1);
        self.attempt.set(0);
        self.opened.set(None);
        self.update.take();
        if let Some(password) = self.secret.take() {
            password.set_text("");
        }
        while let Some(child) = self.body.first_child() {
            self.body.remove(&child);
        }
        self.scroll.vadjustment().set_value(0.);
    }

    fn report(&self, code: &str) {
        if moke_desktop::notice::route("network", code, true) != moke_desktop::notice::Route::Silent
        {
            self.toast.add_toast(
                adw::Toast::builder()
                    .title(net(code))
                    .use_markup(false)
                    .build(),
            );
        }
    }

    fn busy(&self, busy: bool) {
        self.writing.set(busy);
        self.body.set_sensitive(!busy);
        self.dialog.set_can_close(!busy);
    }

    fn read(
        self: &Rc<Self>,
        request: Value,
        retry: impl Fn(&Rc<Self>) + 'static,
        done: impl FnOnce(&Rc<Self>, &Value) + 'static,
    ) {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let note = gtk::Label::builder()
            .label(tr("Loading…", "正在读取…"))
            .hexpand(true)
            .xalign(0.)
            .wrap(true)
            .build();
        let button = self.button(tr("Retry", "重试"), retry);
        button.set_valign(gtk::Align::Center);
        button.set_visible(false);
        row.append(&note);
        row.append(&button);
        self.body.append(&row);
        self.send_with_error(
            request,
            None,
            false,
            move |_, code| {
                let silent = moke_desktop::notice::route("network", code, true)
                    == moke_desktop::notice::Route::Silent;
                note.set_text(if silent { "" } else { net(code) });
                button.set_visible(true);
            },
            move |p, data| {
                p.body.remove(&row);
                done(p, data);
            },
        );
    }

    fn send(
        self: &Rc<Self>,
        request: Value,
        secret: Option<&str>,
        write: bool,
        done: impl FnOnce(&Rc<Self>, &Value) + 'static,
    ) {
        self.send_with_error(request, secret, write, Self::report, done);
    }

    fn send_with_error(
        self: &Rc<Self>,
        request: Value,
        secret: Option<&str>,
        write: bool,
        failed: impl Fn(&Self, &str) + Clone + 'static,
        done: impl FnOnce(&Rc<Self>, &Value) + 'static,
    ) {
        let Some(ui) = self.ui.upgrade() else { return };
        if self.writing.get() {
            return;
        }
        let token = self.page.get();
        if write {
            self.busy(true);
        }
        let weak = Rc::downgrade(self);
        let rejected = failed.clone();
        if !ui.network_request(
            request,
            secret,
            Box::new(move |_, reply| {
                let Some(p) = weak.upgrade().filter(|p| p.page.get() == token) else {
                    return;
                };
                if write {
                    p.busy(false);
                }
                if reply["status"] == "ok" {
                    done(&p, &reply["data"]);
                } else {
                    failed(&p, error_code(reply));
                }
            }),
        ) {
            self.busy(false);
            rejected(self, "BUSY");
        }
    }

    fn button(self: &Rc<Self>, title: &str, apply: impl Fn(&Rc<Self>) + 'static) -> gtk::Button {
        let button = gtk::Button::with_label(title);
        let weak = Rc::downgrade(self);
        let token = self.page.get();
        button.connect_clicked(move |_| {
            if let Some(p) = weak
                .upgrade()
                .filter(|p| p.page.get() == token && !p.writing.get())
            {
                apply(&p);
            }
        });
        button
    }

    fn poll(self: &Rc<Self>) {
        let Some(ui) = self.ui.upgrade() else { return };
        if self.writing.get() || self.polling.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        let refresh = ui.backups.refresh.get();
        if !ui.network_request(
            json!({"op":"networkStatus"}),
            None,
            Box::new(move |ui, reply| {
                if ui.backups.refresh.get() != refresh {return}
                let Some(p) = weak.upgrade() else { return };
                p.polling.set(false);
                if p.writing.get() {
                    return;
                }
                let data = &reply["data"];
                if let Some(values) = data["networks"].as_array() {
                    p.states.replace(values.clone());
                } else {
                    p.states.take();
                    if let Some(secret) = p.secret.borrow().as_ref() {
                        secret.set_text("");
                    }
                    p.report(if data["state"] == "failed" {
                        "failed"
                    } else {
                        "read"
                    });
                    if data["state"] == "failed"
                        && let Some(timer) = p.timer.take()
                    {
                        timer.remove();
                    }
                }
                p.refresh();
            }),
        ) {
            self.polling.set(false);
        }
    }

    fn refresh(&self) {
        if let Some(update) = self.update.borrow().as_ref() {
            update(self);
        }
    }
    fn state(&self, id: &Value) -> Value {
        self.states
            .borrow()
            .iter()
            .find(|r| r["id"] == *id)
            .cloned()
            .unwrap_or_default()
    }
    fn summary(state: &Value) -> &'static str {
        net(state["login"]["code"]
            .as_str()
            .or_else(|| state["statusLabel"].as_str())
            .unwrap_or("checking"))
    }

    fn list(self: &Rc<Self>, edit: Option<Value>) {
        self.clear();
        self.heading.set_title(tr("Network", "网络"));
        self.read(json!({"op":"networkList"}), |p| p.list(None), move |p, data| {
            let Some(items) = data["items"].as_array() else {
                p.report("read");
                return;
            };
            p.control.replace(text(&data["defaultControl"]).to_owned());
            if let Some(id) = edit
                && let Some(row) = items.iter().find(|r| r["id"] == id)
            {
                p.edit(row.clone());
                return;
            }
            let mut live = vec![];
            for (kind, title, add) in [
                (
                    "TAILSCALE",
                    "Tailscale",
                    tr("Add Tailscale", "添加 Tailscale"),
                ),
                ("PROXY", tr("Proxies", "代理"), tr("Add proxy", "添加代理")),
            ] {
                let group = adw::PreferencesGroup::builder().title(title).build();
                let mut count = 0;
                for entry in items.iter().filter(|row| row["kind"] == kind) {
                    let item = adw::ActionRow::builder()
                        .use_markup(false)
                        .title(text(&entry["name"]))
                        .subtitle(text(&entry["proxyType"]))
                        .activatable(true)
                        .build();
                    item.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                    let row = entry.clone();
                    item.connect_activated(glib::clone!(
                        #[weak]
                        p,
                        move |_| p.edit(row.clone())
                    ));
                    group.add(&item);
                    if kind == "TAILSCALE" {
                        live.push((entry["id"].clone(), item));
                    }
                    count += 1;
                }
                if kind != "TAILSCALE" || count < 8 {
                    let action = p.button(add, move |p| p.edit(json!({"kind":kind})));
                    action.add_css_class("flat");
                    group.add(&action);
                }
                p.body.append(&group);
            }
            p.body.append(&hint(tr(
                "Select a network when editing a host.",
                "添加后，在主机编辑页的「网络」中选择。",
            )));
            p.update.replace(Some(Box::new(move |p| {
                for (id, row) in &live {
                    row.set_subtitle(Self::summary(&p.state(id)));
                }
            })));
            p.refresh();
        });
    }

    fn edit(self: &Rc<Self>, row: Value) {
        self.clear();
        let existing = row["id"].is_string();
        let tail = row["kind"] == "TAILSCALE";
        self.heading.set_title(match (tail, existing) {
            (true, true) => tr("Edit Tailscale", "编辑 Tailscale"),
            (true, false) => tr("Add Tailscale", "添加 Tailscale"),
            (false, true) => tr("Edit proxy", "编辑代理"),
            (false, false) => tr("Add proxy", "添加代理"),
        });
        let fields = adw::PreferencesGroup::new();
        self.body.append(&fields);
        let name = entry(&fields, tr("Name", "名称"), text(&row["name"]));
        let password = adw::PasswordEntryRow::builder()
            .title(if tail {
                tr("Auth key", "认证密钥")
            } else {
                tr("Password", "密码")
            })
            .build();
        self.secret.replace(Some(password.clone()));
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let save = gtk::Button::with_label(tr("Save", "保存"));
        let login = gtk::Button::with_label(tr("Save and log in", "保存并登录"));
        login.set_visible(tail);
        let draft = if tail {
            self.tailnet(&row, &fields, &password, &save, &login)
        } else {
            self.proxy(&row, &fields, &password)
        };
        if existing {
            let record = row.clone();
            let remove = self.button(tr("Delete network", "删除网络"), move |p| {
                p.confirm(&record, false)
            });
            remove.add_css_class("destructive-action");
            self.body.append(&remove);
        }
        let back = self.button(tr("Back", "返回"), |p| p.list(None));
        actions.append(&back);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        actions.append(&spacer);
        actions.append(&save);
        actions.append(&login);
        if tail {
            login.add_css_class("suggested-action");
        } else {
            save.add_css_class("suggested-action");
        }
        self.body.append(&actions);
        let weak = Rc::downgrade(self);
        let submit = Rc::new(move |sign: bool| {
            let Some(p) = weak.upgrade() else { return };
            let mut request = draft(sign);
            request["op"] = "networkSave".into();
            request["kind"] = row["kind"].clone();
            request["name"] = name.text().as_str().into();
            request["login"] = sign.into();
            if existing {
                request["id"] = row["id"].clone();
                request["stamp"] = row["stamp"].clone();
            }
            let value = zeroize::Zeroizing::new(if password.is_visible() && (!tail || sign) {
                password.text().to_string()
            } else {
                String::new()
            });
            password.set_text("");
            p.send(request, Some(value.as_str()), true, move |p, data| {
                p.list(sign.then(|| data["id"].clone()));
                p.poll();
            });
        });
        save.connect_clicked(glib::clone!(
            #[strong]
            submit,
            move |_| submit(false)
        ));
        login.connect_clicked(move |_| submit(true));
        self.refresh();
    }

    fn proxy(
        self: &Rc<Self>,
        row: &Value,
        fields: &adw::PreferencesGroup,
        password: &adw::PasswordEntryRow,
    ) -> Draft {
        let types = ["SOCKS5", "SOCKS4", "HTTP", "HTTPS"];
        let ports = ["1080", "1080", "8080", "443"];
        let initial = types
            .iter()
            .position(|v| *v == row["proxyType"])
            .unwrap_or_default();
        let kind = combo(fields, tr("Proxy type", "代理类型"), &types, initial);
        let address = entry(
            fields,
            tr("Proxy address", "代理地址"),
            text(&row["proxyHost"]),
        );
        let own = row["proxyPort"].as_u64().map(|n| n.to_string());
        let port = entry(
            fields,
            tr("Port", "端口"),
            own.as_deref().unwrap_or(ports[initial]),
        );
        port.set_input_purpose(gtk::InputPurpose::Digits);
        let user = entry(fields, tr("Username", "用户名"), text(&row["username"]));
        let keep = adw::SwitchRow::builder()
            .title(tr("Keep saved password", "保留已保存的密码"))
            .active(row["hasPassword"] == true)
            .build();
        fields.add(&keep);
        fields.add(password);
        let pem = gtk::TextView::builder()
            .monospace(true)
            .wrap_mode(gtk::WrapMode::Char)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(8)
            .right_margin(8)
            .build();
        pem.buffer().set_text(text(&row["extraCaPem"]));
        let ca = adw::PreferencesGroup::builder()
            .title(tr("CA certificate (PEM)", "CA 证书（PEM）"))
            .build();
        ca.add(
            &gtk::ScrolledWindow::builder()
                .child(&pem)
                .height_request(86)
                .build(),
        );
        self.body.append(&ca);
        let warning = hint("");
        self.body.append(&warning);
        let old = Cell::new(initial);
        let saved = row["hasPassword"] == true;
        let refresh = glib::clone!(
            #[strong]
            kind,
            #[strong]
            user,
            #[strong]
            keep,
            #[strong]
            password,
            #[strong]
            port,
            move |_: &Panel| {
                let i = kind.selected() as usize;
                let prior = old.replace(i);
                if prior != i && port.text().trim() == ports[prior] {
                    port.set_text(ports[i]);
                }
                user.set_title(if i == 1 {
                    tr("User ID", "用户 ID")
                } else {
                    tr("Username", "用户名")
                });
                keep.set_visible(i != 1 && saved);
                password.set_visible(i != 1 && !keep.is_active());
                if !password.is_visible() {
                    password.set_text("");
                }
                ca.set_visible(i == 3);
                let info = net(if i == 0 { "udp" } else { "noUdp" });
                warning.set_text(&if i == 2 {
                    format!("{} {}", info, net("plain"))
                } else {
                    info.to_owned()
                });
            }
        );
        self.update.replace(Some(Box::new(refresh)));
        kind.connect_selected_notify(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.refresh()
        ));
        keep.connect_active_notify(glib::clone!(
            #[weak(rename_to=p)]
            self,
            move |_| p.refresh()
        ));
        Box::new(move |_| {
            let i = kind.selected() as usize;
            let buffer = pem.buffer();
            let (start, end) = buffer.bounds();
            json!({"proxyType":types[i],"proxyHost":address.text().as_str(),
                "proxyPort":moke_desktop::form_port(&port.text(), 1),
                "username":user.text().as_str(),"keepPassword":i!=1 && keep.is_active(),
                "extraCaPem":buffer.text(&start,&end,false).as_str()})
        })
    }

    fn tailnet(
        self: &Rc<Self>,
        row: &Value,
        fields: &adw::PreferencesGroup,
        password: &adw::PasswordEntryRow,
        save: &gtk::Button,
        login: &gtk::Button,
    ) -> Draft {
        let id = row["id"].clone();
        let official = self.control.borrow().clone();
        let custom = id.is_string() && row["controlUrl"] != official;
        let server = combo(
            fields,
            tr("Control server", "控制服务器"),
            &[tr("Official", "官方"), tr("Self-hosted", "自建")],
            usize::from(custom),
        );
        let url = entry(
            fields,
            tr("Server URL", "服务器地址"),
            if custom { text(&row["controlUrl"]) } else { "" },
        );
        let device = entry(
            fields,
            tr("Device name", "设备名"),
            text(&row["deviceName"]),
        );
        let method = combo(
            fields,
            tr("Login method", "登录方式"),
            &[tr("Browser", "浏览器"), tr("Auth key", "认证密钥")],
            0,
        );
        fields.add(password);
        let note = hint(tr(
            "Used for this login only. Not saved.",
            "仅用于本次登录，不会保存。",
        ));
        self.body.append(&note);
        let status = hint("");
        status.set_selectable(true);
        self.body.append(&status);
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let record = row.clone();
        let logout = self.button(tr("Log out", "退出登录"), move |p| {
            p.confirm(&record, true)
        });
        let reopen = self.button(
            tr("Open authorization page", "打开授权页"),
            glib::clone!(
                #[strong]
                id,
                move |p| p.browser(&id, false)
            ),
        );
        let cancel = self.button(
            tr("Cancel login", "取消登录"),
            glib::clone!(
                #[strong]
                id,
                move |p| {
                    p.send(
                        json!({"op":"networkCancel","id":id,"attempt":p.attempt.get()}),
                        None,
                        false,
                        |p, _| p.poll(),
                    );
                }
            ),
        );
        tools.append(&reopen);
        tools.append(&cancel);
        tools.append(&logout);
        self.body.append(&tools);
        let invalid = row["invalidControl"] == true;
        self.update.replace(Some(Box::new(glib::clone!(
            #[strong]
            server,
            #[strong]
            url,
            #[strong]
            method,
            #[strong]
            password,
            #[strong]
            save,
            #[strong]
            login,
            move |p: &Panel| {
                let state = p.state(&id);
                let rules = &state["actions"];
                let can_edit = id.is_null() || invalid || rules["edit"] == true;
                let can_login = id.is_null() || invalid || rules["login"] == true;
                server.set_sensitive(can_edit);
                url.set_sensitive(can_edit);
                url.set_visible(server.selected() == 1);
                method.set_visible(can_login);
                password.set_visible(can_login && method.selected() == 1);
                note.set_visible(password.is_visible());
                if !password.is_visible() {
                    password.set_text("");
                }
                save.set_sensitive(id.is_null() || rules["save"] == true);
                login.set_visible(can_login);
                logout.set_visible(rules["logout"] == true);
                cancel.set_visible(rules["cancel"] == true);
                reopen.set_visible(rules["browser"] == true);
                let attempt = state["login"]["attempt"].as_u64().unwrap_or(0);
                p.attempt.set(attempt);
                status.set_visible(id.is_string());
                let node = &state["node"];
                let mut details = vec![
                    Self::summary(&state),
                    text(&node["loginName"]),
                    text(&node["tailnet"]),
                ];
                if let Some(ips) = node["ips"].as_array() {
                    details.extend(ips.iter().map(text));
                }
                details.retain(|s| !s.is_empty());
                status.set_text(&details.join(" · "));
                if rules["browser"] == true
                    && p.opened.replace(Some(attempt)) != Some(attempt)
                    && let Some(ui) = p.ui.upgrade()
                    && let Some(panel) = ui.networks.panel.borrow().as_ref()
                {
                    panel.browser(&id, true);
                }
            }
        ))));
        for c in [&server, &method] {
            c.connect_selected_notify(glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_| p.refresh()
            ));
        }
        Box::new(move |sign| {
            json!({"deviceName":device.text().as_str(),
            "controlUrl":if server.selected()==0 {official.clone()}else{url.text().to_string()},
            "useKey":sign && method.selected()==1})
        })
    }

    fn browser(self: &Rc<Self>, id: &Value, auto: bool) {
        let attempt = self.attempt.get();
        let id = id.clone();
        self.send(
            json!({"op":"networkLoginUrl","id":id,"attempt":attempt,"auto":auto}),
            None,
            false,
            move |p, data| {
                if p.attempt.get() != attempt || p.state(&id)["phase"] != "waitingBrowser" {
                    return;
                }
                let url = text(&data["url"]);
                if auto && url.is_empty() {
                    return;
                }
                if !glib::Uri::parse(url, glib::UriFlags::NONE).is_ok_and(|u| {
                    u.scheme() == "https"
                        && u.host().is_some_and(|host| !host.is_empty())
                        && u.userinfo().is_none()
                }) {
                    p.report("browser");
                    return;
                }
                let Some(ui) = p.ui.upgrade() else { return };
                gtk::UriLauncher::new(url).launch(
                    Some(&ui.window),
                    gio::Cancellable::NONE,
                    glib::clone!(
                        #[weak]
                        p,
                        move |r| if r.is_err() {
                            p.report("browser");
                        }
                    ),
                );
            },
        );
    }

    fn confirm(self: &Rc<Self>, row: &Value, logout: bool) {
        let action = if logout {
            tr("Log out", "退出登录")
        } else {
            tr("Delete network", "删除网络")
        };
        let mut note = net(if logout { "logout" } else { "removal" }).to_owned();
        if !logout && row["kind"] == "TAILSCALE" && self.state(&row["id"])["phase"] != "notLoggedIn"
        {
            note = format!("{}\n{note}", net("leaveTailnet"));
        }
        if !logout && let Some(n) = row["hosts"].as_u64() {
            note.push_str(&format!(
                "\n{}  {n}",
                tr("Hosts using this network", "使用此网络的主机")
            ));
        }
        let dialog = destructive(
            &format!("{action} · {}", text(&row["name"])),
            &note,
            "confirm",
            action,
        );
        let row = row.clone();
        let page = self.page.get();
        dialog.connect_response(
            Some("confirm"),
            glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |_, _| {
                    if p.page.get() != page || p.writing.get() {
                        return;
                    }
                    if let Some(password) = p.secret.borrow().as_ref() {
                        password.set_text("");
                    }
                    let op = if logout {
                        "networkLogout"
                    } else {
                        "networkDelete"
                    };
                    p.send(
                        json!({"op":op,"id":row["id"],"stamp":row["stamp"]}),
                        None,
                        true,
                        |p, data| {
                            p.list(None);
                            if data["uploadStopped"] == true {
                                p.report("uploadStopped");
                            }
                            if data["offline"] == true {
                                p.report("offline");
                            }
                        },
                    );
                }
            ),
        );
        dialog.present(Some(&self.dialog));
    }

    fn devices(self: &Rc<Self>, row: &Value) {
        self.clear();
        self.heading.set_title(tr("Choose device", "选择设备"));
        let entry = row.clone();
        self.body
            .append(&self.button(tr("Refresh", "刷新"), move |p| p.devices(&entry)));
        let row = row.clone();
        self.send(
            json!({"op":"networkDevices","id":row["id"]}),
            None,
            false,
            move |p, data| {
                let Some(items) = data["items"].as_array() else {
                    return;
                };
                let search = gtk::SearchEntry::builder()
                    .placeholder_text(tr("Search devices", "搜索设备"))
                    .build();
                p.body.append(&search);
                let group = adw::PreferencesGroup::new();
                let mut choices = Vec::new();
                for item in items {
                    let address = text(&item["address"]).to_string();
                    let title = text(&item["name"]);
                    let status = if item["online"] == true {
                        tr("Online", "在线")
                    } else {
                        tr("Offline", "离线")
                    };
                    let subtitle = format!("{} · {} · {}", address, text(&item["os"]), status);
                    let button = adw::ActionRow::builder()
                        .use_markup(false)
                        .title(title)
                        .subtitle(&subtitle)
                        .activatable(true)
                        .build();
                    button.connect_activated(glib::clone!(
                        #[weak]
                        p,
                        #[strong]
                        row,
                        move |_| {
                            let address = address.clone();
                            let row = row.clone();
                            p.send(json!({"op":"networkList"}), None, false, move |p, data| {
                                let Some(ui) = p.ui.upgrade() else { return };
                                if !data["items"].as_array().is_some_and(|rows| {
                                    rows.iter()
                                        .any(|r| r["id"] == row["id"] && r["stamp"] == row["stamp"])
                                }) || !ui.choose_device(&row, &address)
                                {
                                    p.report("conflict");
                                    return;
                                }
                                p.dialog.close();
                            });
                        }
                    ));
                    group.add(&unhyphenated(button.clone()));
                    choices.push((format!("{title} {subtitle}").to_lowercase(), button));
                }
                if items.is_empty() {
                    p.body.append(&hint(tr("No devices found", "未找到设备")));
                }
                search.connect_search_changed(move |search| {
                    let term = search.text().to_lowercase();
                    for (title, button) in &choices {
                        button.set_visible(title.contains(&term));
                    }
                });
                p.body.append(&group);
            },
        );
    }
}

fn hint(title: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .xalign(0.)
        .label(title)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(["dim-label"])
        .build();
    unhyphenated(label)
}
fn entry(group: &adw::PreferencesGroup, title: &str, value: &str) -> adw::EntryRow {
    let field = adw::EntryRow::builder().title(title).text(value).build();
    group.add(&field);
    field
}
fn combo(
    group: &adw::PreferencesGroup,
    title: &str,
    items: &[&str],
    initial: usize,
) -> adw::ComboRow {
    let field = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(items))
        .selected(initial as u32)
        .build();
    group.add(&field);
    field
}

#[cfg(test)]
mod tests;
