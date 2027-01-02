// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

use std::rc::Weak;

/// Widgets and input state that belong to one terminal surface.
pub(crate) struct PaneView {
    pub(super) owner: Weak<Window>,
    pub(crate) window: adw::ApplicationWindow,
    pub(crate) host: Rc<Host<Bell>>,
    pub(super) body: gtk::Box,
    pub(super) overlay: gtk::Overlay,
    pub(super) content: gtk::Overlay,
    pub(super) screen: Terminal,
    pub(super) hint: hint::Hint,
    pub(super) details: gtk::Button,
    pub(super) login: login::Login,
    pub(super) remote: remote::Picker,
    pub(super) uploads: uploads::UploadBar,
    pub(super) links: links::Links,
    pub(super) mouse: pointer::PointerState,
    pub(super) find: find::Find,
    pub(super) focus: Cell<Focus>,
    pub(super) size: Cell<Option<Size>>,
    pub(super) released: Cell<bool>,
    pub(super) closing: Cell<bool>,
    pub(super) selecting: Cell<bool>,
    #[cfg(test)]
    pub(super) resizes: Cell<usize>,
    pub(super) clear_requests: RefCell<std::collections::HashSet<u64>>,
    pub(super) fingerprint_dialog: glib::WeakRef<adw::AlertDialog>,
    pub(super) pasting: RefCell<Option<paste::Question>>,
}

impl PaneView {
    pub(super) fn new(
        owner: Weak<Window>,
        host: Rc<Host<Bell>>,
        window: adw::ApplicationWindow,
        screen: Terminal,
    ) -> Rc<Self> {
        Rc::new(Self {
            owner,
            window,
            host,
            screen,
            body: gtk::Box::new(gtk::Orientation::Vertical, 0),
            overlay: gtk::Overlay::new(),
            content: gtk::Overlay::new(),
            hint: hint::Hint::new(),
            details: gtk::Button::builder()
                .label(tr("Details", "详情"))
                .visible(false)
                .valign(gtk::Align::Center)
                .build(),
            login: login::Login::new(),
            remote: remote::Picker::new(),
            uploads: uploads::UploadBar::new(),
            links: Default::default(),
            mouse: Default::default(),
            find: find::Find::new(),
            focus: Cell::default(),
            size: Cell::default(),
            released: Cell::new(true),
            closing: Cell::default(),
            selecting: Cell::default(),
            #[cfg(test)]
            resizes: Cell::default(),
            clear_requests: RefCell::default(),
            fingerprint_dialog: glib::WeakRef::new(),
            pasting: RefCell::default(),
        })
    }

    pub(super) fn install(self: &Rc<Self>) {
        self.install_control();
        self.install_login();
        for (panel, width) in [(&self.login.ask, 520), (&self.remote.panel, 340)] {
            let clamp = adw::Clamp::builder()
                .maximum_size(width)
                .tightening_threshold(width)
                .margin_start(PAD)
                .margin_end(PAD)
                .child(panel)
                .build();
            if panel == &self.login.ask {
                self.login
                    .detail
                    .bind_property("visible", &clamp, "maximum-size")
                    .transform_to(move |_, trust: bool| Some(if trust { width } else { 320 }))
                    .sync_create()
                    .build();
            }
            let scroll = gtk::ScrolledWindow::builder()
                .child(&clamp)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .build();
            panel
                .bind_property("visible", &scroll, "visible")
                .sync_create()
                .build();
            self.body.append(&scroll);
        }
        self.content.set_child(Some(&self.screen));
        self.install_find(&self.content);
        let overlay = &self.overlay;
        overlay.set_child(Some(&self.content));
        self.screen
            .bind_property("visible", overlay, "visible")
            .sync_create()
            .build();
        self.body.append(overlay);
        self.hint.bar.append(&self.details);
        self.content.add_overlay(&self.hint.bar);
        self.content.add_overlay(&self.uploads.body);
        self.screen.install(self);
        self.install_pointer();
        self.install_drop();
    }
    /// Confine directional navigation to the current question. Let the
    /// focused control handle editing, scrolling and list movement first.
    pub(super) fn move_focus(&self, direction: gtk::DirectionType) -> bool {
        if matches!(
            direction,
            gtk::DirectionType::TabForward | gtk::DirectionType::TabBackward
        ) {
            return false;
        }
        let buttons = self
            .pasting
            .borrow()
            .as_ref()
            .filter(|q| q.layer.focus_child().is_some())
            .map(|q| q.actions.clone());
        let Some(panel) = buttons.as_ref().or_else(|| {
            [&self.login.ask, &self.remote.panel]
                .into_iter()
                .find(|w| w.focus_child().is_some())
        }) else {
            return false;
        };
        // At an edge the button keeps focus instead of moving into the sidebar.
        panel.child_focus(direction);
        true
    }

    pub(crate) fn current(&self) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|ui| std::ptr::eq(ui.pane().as_ref(), self))
    }

    pub(super) fn set_focus(&self, active: bool) {
        self.screen.sync_im();
        self.screen.queue_draw();
        if !active {
            self.cancel_pointer();
        }
    }
    /// The hosts page covers the terminal, but a live login can resume.
    pub(super) fn pause(self: &Rc<Self>) {
        self.release();
        self.body.set_visible(false);
    }

    fn release(self: &Rc<Self>) {
        self.dismiss_fingerprint();
        self.end_paste();
        self.close_find(false);
        self.reset_pointer();
        self.selecting.set(false);
        self.screen.accept(None);
        if !self.released.replace(true) {
            self.withdraw(self.focus.get());
        }
    }

    pub(super) fn detach(self: &Rc<Self>) {
        self.release();
        self.screen.clear();
        self.login.password.set_text("");
        self.login.question.set(None);
        self.uploads.displayed.set(None);
        self.uploads.body.set_visible(false);
    }

    pub(super) fn stop(self: &Rc<Self>) {
        self.closing.set(true);
        self.detach();
        self.login.ask.set_visible(false);
        self.hint.hide();
        self.remote.panel.set_visible(false);
    }

    pub(super) fn finish(&self) {
        self.clear_requests.borrow_mut().clear();
        self.screen.clear();
        self.focus.set(Focus::default());
        self.released.set(true);
    }
    pub(super) fn submitted(&self, status: i32) -> bool {
        self.owner.upgrade().is_some_and(|ui| ui.submitted(status))
    }
    pub(super) fn request(&self, command: Value) -> Option<u64> {
        self.owner.upgrade()?.request(command)
    }

    pub(super) fn session_changed(&self, view: u64, previous: &Value, session: &Value) {
        if self.focus.get().view != view {
            return;
        }
        if previous["attempt"] != session["attempt"] {
            self.end_paste();
            self.screen.accept(None);
        }
        if ["attempt", "jump", "oldFingerprint", "newFingerprint"]
            .iter()
            .any(|key| previous[*key] != session[*key])
        {
            self.dismiss_fingerprint();
        }
    }
    pub(super) fn completed(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        if self.clear_requests.borrow_mut().remove(&id) {
            if event["status"] != "ok" {
                self.report("login", error_code(event), true);
            }
            return true;
        }
        self.control_result(id, event) || self.link_reply(id, event) || self.copied(id, event)
    }
    pub(super) fn report(&self, place: &str, code: &str, attached: bool) {
        if let Some(ui) = self.owner.upgrade() {
            ui.report(place, code, attached)
        }
    }
    pub(super) fn report_session(&self, view: u64, code: &str) {
        if let Some(ui) = self.owner.upgrade() {
            ui.report_session(view, code)
        }
    }
    pub(super) fn retire(&self, id: u64) {
        if let Some(ui) = self.owner.upgrade() {
            ui.retire(id)
        }
    }
    pub(super) fn enabled(&self, key: &str) -> bool {
        self.owner
            .upgrade()
            .is_some_and(|ui| ui.settings.enabled(key))
    }
    pub(crate) fn find_query(&self) -> Option<u64> {
        self.find.query.get()
    }
    pub fn text(&self, f: Focus, text: &str, paste: bool) {
        if !text.is_empty() && self.current() && self.screen.focus() == Some(f) {
            self.submitted(self.host.text(f, text, paste));
        }
    }
    pub fn handle_key(&self, f: Focus, key: VtInput) {
        if self.current() && self.screen.focus() == Some(f) {
            self.submitted(self.host.key(f, key));
        }
    }
    // The panels are overlays. Changing their arrangement must not
    // change the terminal's allocation or its PTY size.
    pub(super) fn fit_panels(&self, width: i32) {
        use gtk::Orientation::{Horizontal, Vertical};
        let compact = width < 340;
        let direction = if compact { Vertical } else { Horizontal };
        self.find.compact(compact);
        self.hint.bar.set_orientation(direction);
        self.hint.text.set_wrap(compact);
        self.hint
            .text
            .set_single_line_mode(!compact && !self.hint.text.text().contains('\n'));
        self.hint.text.set_lines(if compact { 3 } else { -1 });
        self.login.fit_buttons(width);
    }

    pub fn resize(self: &Rc<Self>, size: Size) {
        self.place_hint();
        if self.size.get() == Some(size) || self.closing.get() {
            return;
        }
        let f = self.focus.get();
        if f.view != 0 && self.bound() {
            #[cfg(test)]
            self.resizes.set(self.resizes.get() + 1);
            let status = self.host.surface(f, size);
            if status == protocol::BUSY {
                glib::timeout_add_local_once(
                    std::time::Duration::from_millis(16),
                    glib::clone!(
                        #[weak(rename_to=ui)]
                        self,
                        move || ui.screen.resize()
                    ),
                );
                return;
            }
            if !self.submitted(status) {
                return;
            }
        }
        self.size.set(Some(size));
    }

    pub(super) fn refresh(self: &Rc<Self>) {
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let mut f = self.focus.get();
        let panes = ui.panes.borrow();
        let Some(pane) = panes.iter().find(|p| p.view == f.view) else {
            return;
        };
        f.attempt = pane.session["attempt"].as_u64().unwrap_or_default();
        f.question = pane.session["question"].as_u64().unwrap_or_default();
        self.focus.set(f);
        if ui.controls.form.is_visible() {
            let current = pane
                .prompt
                .as_ref()
                .and_then(|q| Some((f.view, q["attempt"].as_u64()?, q["ask"].as_u64()?)));
            if self.login.question.get() != current {
                self.login.question.set(None);
                self.login.password.set_text("");
            }
            return;
        }
        self.body.set_visible(true);
        if self.current() {
            ui.update_header(pane);
        }
        self.screen
            .update_property(&[gtk::accessible::Property::Label(&pane.row.title())]);
        // A server can also ask in the terminal itself.
        let ready = match pane.session["stage"].as_str() {
            Some("ready") => true,
            Some("asking") => f.question != 0,
            _ => false,
        };
        // A session can also turn out to be unusable after it opened.
        let reason = pane.session["reason"].as_str().filter(|s| !s.is_empty());
        let failure = pane
            .failure
            .or_else(|| reason.map(|code| ui.session_error(code, pane.config)))
            .map(|text| {
                if pane.session["jump"] == true {
                    concerning(&pane.session["host"]["jump"], text)
                } else {
                    text.to_owned()
                }
            });
        let remote = pane.group.is_some();
        self.details.set_visible(
            pane.edited.is_none()
                && pane.session["stage"] == "disconnected"
                && pane.session["failureDetail"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty()),
        );
        let prompt = pane.prompt.clone();
        let control = pane.control.clone();
        let mut state = pane.session.clone();
        let failure = if pane.edited.is_some() {
            state["reason"] = Value::Null;
            state["alternative"] = Value::Null;
            Some(tr("Host settings updated.", "主机设置已更新。").to_owned())
        } else {
            failure
        };
        drop(panes);
        if self.current() {
            ui.select_current();
        }
        let pending = control.as_ref().is_some_and(|o| o.command.is_some());
        let changed = state["oldFingerprint"].is_string();
        let picker = self.remote_panel(&ui, &state, prompt.is_some() || pending || changed);
        let typing = ready
            && !self.selecting.get()
            && !pending
            && !picker
            && prompt.is_none()
            && !self.closing.get();
        if !typing || self.screen.focus() != Some(f) {
            self.end_paste();
        }
        self.screen.accept(typing.then_some(f));
        self.show_upload();
        if self.find.bar.is_visible() && (!typing || f.question != 0) {
            // What is typed next must not end up there.
            self.close_find(true);
        }
        self.show_prompt(prompt.as_ref());
        let offer = control
            .as_ref()
            .filter(|o| !o.dismissed && state["phase"] == "ready");
        if prompt.is_none() && changed {
            self.hint.update(&state, failure.as_deref(), remote);
            self.place_hint();
        } else if prompt.is_none()
            && let Some(offer) = offer
        {
            self.show_control(offer);
        } else if prompt.is_some() || picker {
            self.hint.hide();
        } else {
            self.hint.update(&state, failure.as_deref(), remote);
            self.place_hint();
        }
        if self.watch() {
            // Under its new binding.
            self.refresh();
        }
    }

    pub(super) fn display(&self, image: moke_desktop::unix::host::Image) {
        if !self.bound() || self.closing.get() {
            return;
        }
        let f = self.focus.get();
        if (image.view, image.binding, image.attempt) == (f.view, f.binding, f.attempt) {
            let paper = crate::paint::paper(&image.frame);
            let changed = self.screen.paper() != Some(paper);
            self.screen.set_image(image);
            if changed
                && let Some(ui) = self.owner.upgrade()
                && let Some(d) = &ui.deck
                && let Some(t) = d.titles.borrow().iter().find(|t| t.id == f.view)
                && t.set_paper(d.slot(f.view).y() >= 0, Some(paper))
            {
                d.paper.queue_draw();
                d.lines.queue_draw();
            }
            self.place_hint();
        }
    }
    pub(super) fn receive(self: &Rc<Self>, view: u64, kind: &str, data: &Value) -> bool {
        if kind == "find" {
            self.find_result(view, data);
            return true;
        }
        if !self.current() && matches!(kind, "openLink" | "primaryPaste" | "selectionReady") {
            return true;
        }
        if kind == "programCopy" {
            self.program_copy(view, data);
            return true;
        }
        if kind == "openLink" {
            if let Some(f) = self.screen.focus()
                && view == f.view
                && f.question == 0
                && data["binding"] == f.binding
                && data["attempt"] == f.attempt
                && let Some(url) = data["url"].as_str()
            {
                self.open_url(url);
            }
            return true;
        }
        if kind == "selectionReady" {
            let f = self.focus.get();
            if view == f.view
                && data["attempt"] == f.attempt
                && data["binding"] == f.binding
                && data["question"] == f.question
                && self.screen.presented().is_some_and(|n| data["serial"] == n)
                && self
                    .screen
                    .selection()
                    .is_some_and(|(id, rev)| data["selection"] == id && data["revision"] == rev)
            {
                self.copy(true);
            }
            return true;
        }
        if kind == "primaryPaste" {
            let focus = self.focus.get();
            if view == focus.view
                && data["binding"] == focus.binding
                && data["attempt"] == focus.attempt
                && data["question"] == focus.question
                && let Some(serial) = data["serial"].as_u64()
            {
                self.screen.paste(Some(serial));
            }
            return true;
        }
        if kind == "pasteConfirm" {
            self.ask_paste(view, data);
            return true;
        }
        false
    }
}
