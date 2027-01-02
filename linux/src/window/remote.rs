// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// The session whose list was shown when something was chosen in it.
struct Choice {
    view: u64,
    session: Value,
}

struct Pending {
    target: u64,
    /// The session whose list this name was entered in, and what it was meant for.
    draft: Option<(u64, Option<Value>, String)>,
    /// The session that was looked at before.
    from: u64,
    /// The session that is looked at since.
    shown: u64,
    fresh: bool,
    refresh: bool,
    /// Nobody asked for it, and the list tells what came of it.
    quiet: bool,
}

/// The remote sessions of a host, either where a new session asks for one or beside the list.
pub(super) struct Browser {
    pub body: gtk::Box,
    title: gtk::Label,
    search: gtk::SearchEntry,
    pub list: gtk::ListBox,
    /// The name for the first remote session of a host.
    first: RefCell<Option<adw::EntryRow>>,
    shown: RefCell<Option<(u64, Value, Value, Value)>>,
}

/// So many can be looked over without a search.
const FEW: usize = 8;

impl Browser {
    fn new() -> Self {
        let title = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .build();
        let search = gtk::SearchEntry::builder()
            .placeholder_text(tr("Search remote sessions", "搜索远端会话"))
            .visible(false)
            .build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        search.connect_search_changed(glib::clone!(
            #[weak]
            list,
            move |_| list.invalidate_filter()
        ));
        list.set_filter_func(glib::clone!(
            #[weak]
            search,
            #[upgrade_or]
            true,
            move |row| {
                let wanted = search.text().to_lowercase();
                let row = row.downcast_ref::<adw::ActionRow>();
                // What can be done stays, whatever is searched for.
                row.is_none_or(|row| {
                    !row.has_css_class("remote") || row.title().to_lowercase().contains(&wanted)
                })
            }
        ));
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        body.append(&title);
        body.append(&search);
        body.append(&list);
        Self {
            body,
            title,
            search,
            list,
            first: RefCell::default(),
            shown: RefCell::default(),
        }
    }

    pub fn grab_focus(&self) {
        match self.first.borrow().as_ref() {
            Some(name) => name.grab_focus(),
            None => self.list.grab_focus(),
        };
    }
}

/// The list beside the last line of a host.
pub(super) struct Others {
    host: String,
    popup: gtk::Popover,
    pub browser: Rc<Browser>,
}

pub(super) struct Picker {
    /// Where a new session asks which one to use.
    pub panel: gtk::Box,
    pub browser: Browser,
}
impl Picker {
    pub fn new() -> Self {
        let browser = Browser::new();
        browser.title.add_css_class("title-2");
        browser.title.set_ellipsize(gtk::pango::EllipsizeMode::None);
        browser.title.set_wrap(true);
        browser.title.set_justify(gtk::Justification::Center);
        let panel = browser.body.clone();
        panel.set_valign(gtk::Align::Center);
        panel.set_visible(false);
        Self { panel, browser }
    }
}
pub(super) struct Remote {
    pub enable: adw::SwitchRow,
    pub others: RefCell<Option<Others>>,
    pending: RefCell<std::collections::HashMap<u64, Pending>>,
    close: Cell<Option<(u64, u64, u64, bool)>>,
}

impl Remote {
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.pending.borrow().is_empty()
    }
    pub fn new() -> Self {
        Self {
            others: RefCell::default(),
            enable: adw::SwitchRow::builder()
                .title(tr("Terminal multiplexer", "终端复用"))
                .subtitle("tmux")
                .build(),
            pending: RefCell::default(),
            close: Cell::default(),
        }
    }
}

impl Window {
    /// Opens the list of what else runs on a host beside the line it was asked for in.
    pub(super) fn browse_remotes(self: &Rc<Self>, host: &str, anchor: &gtk::Widget) {
        if self.controls.form.is_visible() {
            let id = host.to_owned();
            let source = anchor.downgrade();
            if self.guard_editor(false, move |ui| {
                if let Some(anchor) = source.upgrade().filter(|a| a.is_mapped()) {
                    ui.browse_remotes(&id, &anchor);
                }
            }) {
                return;
            }
        }
        let Some(view) = self.remote_source(host) else {
            return;
        };
        if self.controls.form.is_visible() {
            // Keep the popover anchor visible on a collapsed sidebar.
            if !self.turn_to(view) {
                return;
            }
            self.cancel_form();
            self.reconcile();
            self.pane().refresh();
        }
        self.close_remotes();
        let browser = Rc::new(Browser::new());
        browser.body.set_width_request(340);
        browser.title.add_css_class("heading");
        let scroll = gtk::ScrolledWindow::builder()
            .child(&browser.body)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(480)
            .build();
        let popup = gtk::Popover::builder()
            .child(&scroll)
            .position(gtk::PositionType::Right)
            .build();
        // A full-width terminal leaves no room on either side of its bounds.
        if anchor.is::<Terminal>() {
            popup.set_pointing_to(Some(&gdk::Rectangle::new(anchor.width() / 2, 0, 1, 1)));
            popup.set_position(gtk::PositionType::Bottom);
        }
        popup.set_parent(anchor);
        popup.connect_closed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |popup| {
                popup.unparent();
                let mut others = ui.controls.remote.others.borrow_mut();
                if others.take_if(|o| o.popup == *popup).is_some() {
                    drop(others);
                    ui.restore_page_focus();
                }
            }
        ));
        self.controls.remote.others.replace(Some(Others {
            host: host.to_owned(),
            popup: popup.clone(),
            browser,
        }));
        self.show_remotes();
        popup.popup();
        let attempt = self.session(view)["attempt"].clone();
        let refresh = json!({"op":"remoteRefresh","view":view,"attempt":attempt});
        if let Some(id) = self.request(refresh) {
            let pending = Pending {
                target: view,
                draft: None,
                from: view,
                shown: self.pane().focus.get().view,
                fresh: false,
                refresh: true,
                quiet: true,
            };
            self.controls
                .remote
                .pending
                .borrow_mut()
                .insert(id, pending);
        }
    }

    pub(super) fn close_remotes(&self) {
        let popup = self
            .controls
            .remote
            .others
            .borrow()
            .as_ref()
            .map(|o| o.popup.clone());
        if let Some(popup) = popup {
            popup.popdown();
        }
    }

    fn session(&self, view: u64) -> Value {
        let panes = self.panes.borrow();
        let pane = panes.iter().find(|p| p.view == view);
        pane.map_or(Value::Null, |p| p.session.clone())
    }

    /// Keeps the list beside a host as it is there.
    pub(super) fn show_remotes(self: &Rc<Self>) {
        let others = self.controls.remote.others.borrow();
        let Some((host, browser)) = others.as_ref().map(|o| (o.host.clone(), o.browser.clone()))
        else {
            return;
        };
        drop(others);
        let session = self
            .remote_source(&host)
            .map(|view| (view, self.session(view)));
        let Some((view, session)) = session.filter(|(_, s)| s["remoteList"].is_object()) else {
            self.close_remotes();
            return;
        };
        let name = self.host_name(&host).unwrap_or_default();
        let title = match chinese() {
            true => format!("{name} 上的远端会话"),
            false => format!("Remote sessions on {name}"),
        };
        browser.title.set_label(&title);
        self.fill_remotes(&browser, view, session);
    }

    fn fill_remotes(self: &Rc<Self>, browser: &Browser, view: u64, session: Value) {
        let shown = (
            view,
            session["attempt"].clone(),
            session["stage"].clone(),
            session["remoteList"].clone(),
        );
        if browser.shown.borrow().as_ref() == Some(&shown) {
            return;
        }
        browser.shown.replace(Some(shown));
        while let Some(row) = browser.list.row_at_index(0) {
            browser.list.remove(&row);
        }
        let choice = Rc::new(Choice { view, session });
        let list = &choice.session["remoteList"];
        let busy = list["busy"] == true;
        let known = list["state"] == "known";
        let items = list["items"].as_array().map_or(&[][..], |items| items);
        // Without any to choose from, all that is needed is a name.
        let typed = browser.first.take().map(|row| row.text());
        let first = choice.session["stage"] == "selecting"
            && known
            && items.is_empty()
            && list["ended"] != true
            && list["canCreate"] == true;
        browser
            .search
            .set_visible(items.len() > FEW || !browser.search.text().is_empty());
        let text = match list["state"].as_str() {
            Some("known") if list["ended"] == true => {
                tr("The remote session ended.", "远端会话已结束。")
            }
            Some("known") if items.is_empty() => tr("No remote sessions", "暂无远端会话"),
            Some("known") => "",
            Some("checking" | "connecting" | "idle") | None => tr("Checking…", "正在检查…"),
            Some("unsupported") => message("remoteUnsupported"),
            Some("notInstalled") => message("manage.notInstalled"),
            _ => message("manage.read"),
        };
        if first {
            let fresh = typed.is_none();
            let name = typed.unwrap_or_else(|| list["defaultName"].as_str().unwrap_or("").into());
            let row = self.first_name(&choice, &name);
            row.set_sensitive(!busy);
            browser.list.append(&row);
            // Return is enough, unless something is being typed elsewhere.
            let typing = |w: gtk::Widget| w.is_mapped() && w.is::<gtk::Text>();
            if fresh
                && self.pane().focus.get().view == view
                && !gtk::prelude::GtkWindowExt::focus(&self.window).is_some_and(typing)
            {
                row.grab_focus();
            }
            browser.first.replace(Some(row));
        } else if !text.is_empty() {
            let row = adw::ActionRow::builder().title(text).build();
            browser.list.append(&row);
        }
        for item in items {
            let row = self.remote_row(&choice, item, known && !busy);
            browser.list.append(&row);
        }
        for (label, op, enabled) in [
            (
                tr("New remote session", "新建远端会话"),
                "remoteCreate",
                list["canCreate"] == true && !first,
            ),
            (
                tr("Use a plain shell", "使用普通 Shell"),
                "remoteShell",
                choice.session["stage"] == "selecting" && list["shell"] == true,
            ),
            (tr("Refresh", "刷新"), "remoteRefresh", true),
        ] {
            if !enabled {
                continue;
            }
            let row = adw::ActionRow::builder()
                .title(label)
                .activatable(!busy)
                .build();
            row.connect_activated(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[strong]
                choice,
                move |_| {
                    if op == "remoteCreate" {
                        ui.remote_name(choice.clone(), None, None);
                    } else {
                        ui.remote_action(&choice, op, &Value::Null, None);
                    }
                }
            ));
            browser.list.append(&row);
        }
    }

    /// Asks for nothing but the name of a new session. Return makes it.
    fn first_name(self: &Rc<Self>, choice: &Rc<Choice>, name: &str) -> adw::EntryRow {
        let row = adw::EntryRow::builder()
            .title(tr("Remote session name", "远端会话名"))
            .text(name)
            .build();
        let create = gtk::Button::builder()
            .label(tr("Create", "新建"))
            .css_classes(["suggested-action"])
            .valign(gtk::Align::Center)
            .build();
        row.add_suffix(&create);
        let apply = glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[strong]
            choice,
            #[weak]
            row,
            move || ui.remote_action(&choice, "remoteCreate", &Value::Null, Some(&row.text()))
        );
        create.connect_clicked(glib::clone!(
            #[strong]
            apply,
            move |_| apply()
        ));
        row.connect_entry_activated(move |_| apply());
        row
    }

    fn remote_row(
        self: &Rc<Self>,
        choice: &Rc<Choice>,
        item: &Value,
        open: bool,
    ) -> adw::ActionRow {
        let doing = item["doing"].as_str().unwrap_or_default();
        let mut details: Vec<_> = Some(doing.to_owned())
            .filter(|s| !s.is_empty())
            .into_iter()
            .collect();
        if let Some(n) = item["windows"].as_u64().filter(|n| *n > 1) {
            details.push(format!("{n} {}", tr("windows", "个窗口")));
        }
        if let Some(n) = item["elsewhere"].as_u64().filter(|n| *n > 0) {
            let excluded = item["ownClientsExcluded"] == true;
            details.push(match (excluded, n) {
                (true, 1) => tr("1 other connection", "另有 1 个连接").to_owned(),
                (false, 1) => tr("1 connection", "已有 1 个连接").to_owned(),
                (true, _) => {
                    tr("{} other connections", "另有 {} 个连接").replace("{}", &n.to_string())
                }
                _ => tr("{} connections", "已有 {} 个连接").replace("{}", &n.to_string()),
            });
        }
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .activatable(open)
            .title_lines(1)
            .subtitle_lines(1)
            .title(item["name"].as_str().unwrap_or_default())
            .subtitle(details.join(" · "))
            .css_classes(["remote"])
            .build();
        if item["here"] == true {
            let here = match item["front"] == true {
                true => tr("Current", "当前"),
                false => tr("Open", "已打开"),
            };
            let here = gtk::Label::builder()
                .label(here)
                .css_classes(["dim-label", "caption"])
                .build();
            row.add_suffix(&here);
        }
        if item["canManage"] == true {
            let edit = gtk::Button::builder()
                .icon_name("document-edit-symbolic")
                .css_classes(["flat"])
                .valign(gtk::Align::Center)
                .tooltip_text(tr("Rename", "重命名"))
                .sensitive(open)
                .build();
            edit.connect_clicked(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[strong]
                choice,
                #[strong]
                item,
                move |_| ui.remote_name(choice.clone(), Some(item.clone()), None)
            ));
            row.add_suffix(&edit);
        }
        row.connect_activated(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            #[strong]
            choice,
            #[strong]
            item,
            move |_| ui.remote_action(&choice, "remoteSelect", &item, None)
        ));
        row
    }

    /// Renames the remote session that is open in a row.
    pub(super) fn rename_remote(self: &Rc<Self>, view: u64, item: Value) {
        let session = self.session(view);
        self.remote_name(Rc::new(Choice { view, session }), Some(item), None);
    }

    /// Asks for a name, or goes on with one that was not sent for a reason.
    fn remote_name(
        self: &Rc<Self>,
        choice: Rc<Choice>,
        item: Option<Value>,
        draft: Option<(&str, &str)>,
    ) {
        self.close_remotes();
        let rename = item.is_some();
        let title = if rename {
            tr("Rename remote session", "重命名远端会话")
        } else {
            tr("New remote session", "新建远端会话")
        };
        let dialog = adw::AlertDialog::new(Some(title), draft.map(|d| d.1));
        let initial =
            item.as_ref().map_or(
                &choice.session["remoteList"]["defaultName"],
                |item| &item["name"],
            );
        let entry = gtk::Entry::builder()
            .text(draft.map_or(initial.as_str().unwrap_or_default(), |d| d.0))
            .activates_default(true)
            .build();
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", tr("Cancel", "取消"));
        dialog.add_response(
            "apply",
            if rename {
                tr("Rename", "重命名")
            } else {
                tr("Create", "新建")
            },
        );
        dialog.set_default_response(Some("apply"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, action| {
                    if action == "apply" {
                        let op = if rename {
                            "remoteRename"
                        } else {
                            "remoteCreate"
                        };
                        ui.remote_action(
                            &choice,
                            op,
                            item.as_ref().unwrap_or(&Value::Null),
                            Some(entry.text().as_str()),
                        );
                    }
                }
            ),
        );
        dialog.present(Some(&self.window));
    }

    fn remote_action(self: &Rc<Self>, choice: &Choice, op: &str, item: &Value, name: Option<&str>) {
        if self.closing.get() || self.session(choice.view)["attempt"] != choice.session["attempt"] {
            return;
        }
        let refresh = op == "remoteRefresh";
        if !refresh {
            self.close_remotes();
        }
        let from = self.pane().focus.get().view;
        let list = &choice.session["remoteList"];
        let mut cmd = json!({"op":op,"view":choice.view,"attempt":choice.session["attempt"],"generation":list["generation"]});
        if let Some(name) = name {
            cmd["name"] = name.into();
        }
        if item.is_object() {
            cmd["token"] = item["token"].clone();
        }
        let mut target = choice.view;
        let mut fresh = false;
        let mut reuse = false;
        if matches!(op, "remoteSelect" | "remoteCreate") {
            let Some(landing) = (if op == "remoteSelect" {
                &item["landing"]
            } else {
                &list["landing"]
            })
            .as_u64() else {
                return;
            };
            fresh = landing == 0;
            target = if fresh { self.next() } else { landing };
            cmd["view"] = target.into();
            cmd["sourceView"] = choice.view.into();
            let prior = self
                .panes
                .borrow()
                .iter()
                .find(|p| p.view == target)
                .map(|p| p.session.clone());
            if !fresh && prior.is_none() {
                return;
            }
            cmd["targetAttempt"] = prior
                .as_ref()
                .and_then(|p| p["attempt"].as_u64())
                .unwrap_or(0)
                .into();
            if op == "remoteSelect" {
                reuse = prior
                    .as_ref()
                    .is_some_and(|p| p["stage"] == "ready" && p["destination"] != "pending");
                cmd["reuseOnly"] = reuse.into();
            }
        }
        if fresh {
            self.add_row(target, Some(&choice.session["host"]));
        }
        // What the server asks for this is asked there.
        if !refresh && !reuse && !self.select(target) {
            if fresh {
                self.remove(target);
            }
            return;
        }
        if let Some(id) = self.request(cmd) {
            self.controls.remote.pending.borrow_mut().insert(
                id,
                Pending {
                    target,
                    draft: name.map(|name| {
                        let item = Some(item.clone()).filter(Value::is_object);
                        (choice.view, item, name.to_owned())
                    }),
                    from,
                    shown: self.pane().focus.get().view,
                    fresh,
                    refresh,
                    quiet: false,
                },
            );
        } else if fresh {
            self.remove(target);
        }
    }

    pub(super) fn management_prompt(&self, view: u64, data: &Value) -> bool {
        data["command"].as_u64().is_some_and(|cmd| {
            self.controls
                .remote
                .pending
                .borrow()
                .get(&cmd)
                .is_some_and(|p| p.target == view)
        })
    }
    pub(super) fn remote_result(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        let remote = &self.controls.remote;
        if let Some((n, view, attempt, force)) = remote.close.get()
            && n == id
        {
            remote.close.set(None);
            if !self
                .panes
                .borrow()
                .iter()
                .any(|p| p.view == view && p.session["attempt"] == attempt)
            {
                return true;
            }
            let data = &event["data"];
            let Some(token) = data["closeToken"].as_str() else {
                self.report("disconnect", error_code(event), true);
                return true;
            };
            let cmd = json!({"op":"close","view":view,"attempt":attempt,"closeToken":token});
            let note = self.close_note(view, &json!({ "check": data }));
            if self.close_with_files(
                view,
                if data["action"] == "close" { "" } else { &note },
                cmd.clone(),
                !force,
            ) {
                return true;
            }
            if data["action"] == "close" || note.is_empty() {
                if force {
                    self.request(cmd);
                } else {
                    self.unconfirmed_close(view, cmd);
                }
                return true;
            }
            let dialog = destructive(
                tr("Disconnect?", "断开连接？"),
                &note,
                "disconnect",
                tr("Disconnect", "断开连接"),
            );
            dialog.connect_response(
                None,
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move |_, action| {
                        if action == "disconnect" {
                            ui.request(cmd.clone());
                        }
                    }
                ),
            );
            self.pane().refuse_paste();
            dialog.present(Some(&self.window));
            return true;
        }
        let pending = remote.pending.borrow_mut().remove(&id);
        let Some(Pending {
            target,
            draft,
            from,
            shown,
            fresh,
            refresh,
            quiet,
        }) = pending
        else {
            return false;
        };
        let ok = event["status"] == "ok";
        let active = self.pane().focus.get().view == shown && !self.controls.form.is_visible();
        let mut provisional = false;
        if let Some(pane) = self
            .panes
            .borrow_mut()
            .iter_mut()
            .find(|p| p.view == target)
        {
            if pane.prompt.as_ref().is_some_and(|p| p["command"] == id) {
                pane.prompt = None;
            }
            provisional = fresh && pane.session.is_null();
        }
        if provisional {
            if active {
                self.select(from);
            }
            self.remove(target);
        }
        if ok
            && !refresh
            && active
            && let Some(actual) = event["data"]["view"].as_u64()
        {
            self.select(actual);
        } else if active
            && event["notApplied"] == true
            && let Some((source, item, name)) = draft
            && self.review_name(source, item, &name, error_code(event))
        {
        } else if !ok && !quiet {
            self.report("manage", error_code(event), active);
        }
        self.pane().refresh();
        true
    }

    /// The list may have changed meanwhile. False if what the name was meant for has gone.
    fn review_name(
        self: &Rc<Self>,
        source: u64,
        item: Option<Value>,
        name: &str,
        code: &str,
    ) -> bool {
        let session = self.session(source);
        if self.closing.get() || !session.is_object() {
            return false;
        }
        let list = &session["remoteList"];
        let item = match item {
            None if list["canCreate"] == true => None,
            None => return false,
            Some(old) => {
                let mut items = list["items"].as_array().into_iter().flatten();
                let same = |i: &&Value| i["token"] == old["token"] && i["name"] == old["name"];
                let Some(item) = items.find(|i| same(i) && i["canManage"] == true) else {
                    return false;
                };
                Some(item.clone())
            }
        };
        let code = if code == "stale" { "review" } else { code };
        let text = message(&format!("manage.{code}"));
        let choice = Rc::new(Choice {
            view: source,
            session,
        });
        self.pane().refresh();
        self.remote_name(choice, item, Some((name, text)));
        true
    }

    pub(super) fn check_remote_close(&self, view: u64, force: bool) -> bool {
        let remote = &self.controls.remote;
        if let Some(cmd) = remote
            .pending
            .borrow()
            .iter()
            .find(|(_, p)| p.target == view && p.fresh)
            .map(|(n, _)| *n)
        {
            self.host.cancel(cmd);
            return true;
        }
        let Some(state) = self
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == view)
            .map(|p| p.session.clone())
        else {
            return false;
        };
        if state["tmux"] != true || state["destination"] == "pending" {
            return false;
        }
        if remote.close.get().is_none() && let Some(id)=self.request(json!({"op":"remoteCloseCheck","view":view,"attempt":state["attempt"],"confirmClose":force || self.should_confirm()})) {
            remote.close.set(Some((id,view,state["attempt"].as_u64().unwrap_or_default(),force)));
        }
        true
    }
}

impl PaneView {
    pub(super) fn remote_panel(
        self: &Rc<Self>,
        ui: &Rc<Window>,
        session: &Value,
        prompt: bool,
    ) -> bool {
        let r = &self.remote;
        let visible = !prompt && session["stage"] == "selecting";
        r.panel.set_visible(visible);
        if !visible {
            r.browser.shown.take();
            return false;
        }
        let title = tr("Choose a remote session", "选择远端会话");
        r.browser.title.set_label(title);
        ui.fill_remotes(&r.browser, self.focus.get().view, session.clone());
        true
    }

    pub(super) fn cancel_login(&self) {
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let view = self.focus.get().view;
        let management = ui
            .panes
            .borrow()
            .iter()
            .find(|p| p.view == view)
            .and_then(|p| p.prompt.as_ref())
            .and_then(|q| q["command"].as_u64());
        self.login.password.set_text("");
        if let Some(cmd) = management {
            self.host.cancel(cmd);
        } else {
            ui.close(view);
        }
    }
}
