// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Collate transfer and foreground prompts. All transitions, decisions
//! and deadlines come from the desktop close rules.
use super::*;
use std::time::Duration;

pub(super) struct Decision {
    ui: Weak<Window>,
    view: u64,
    tab: u64,
    attempt: Value,
    command: Value,
    state: RefCell<Value>,
    pending: Cell<Option<u64>>,
    committing: Cell<bool>,
    request: Cell<Option<u64>>,
}

impl Window {
    pub(in crate::window) fn close_with_files(
        self: &Rc<Self>,
        tab: u64,
        note: &str,
        command: Value,
        guarded: bool,
    ) -> bool {
        let Some(files) = &self.files else {
            return false;
        };
        if files.closing.borrow().is_some() {
            return true;
        }
        let panes = self.panes.borrow();
        let Some(target) = panes
            .iter()
            .find(|p| p.view == tab)
            .or_else(|| panes.first().filter(|_| tab == 0))
        else {
            return false;
        };
        let view = target.view;
        let attempt = target.session["attempt"].clone();
        let views = panes
            .iter()
            .filter(|p| tab == 0 || p.view == tab)
            .map(|p| p.view)
            .collect::<Vec<_>>();
        let exit = tab == 0 || panes.len() == 1;
        drop(panes);
        let button = if command["closeToken"].is_string() {
            tr("Disconnect", "断开连接")
        } else {
            tr("Close", "关闭")
        };
        let state = json!({"views":views,"tab":tab!=0,"exit":exit,"guarded":guarded,
            "note":note,"button":button,"zh":chinese()});
        let decision = Rc::new(Decision {
            ui: Rc::downgrade(self),
            view,
            tab,
            attempt,
            command,
            state: RefCell::new(state),
            pending: Default::default(),
            committing: Default::default(),
            request: Default::default(),
        });
        files.closing.replace(Some(decision.clone()));
        self.confirming.set(true);
        decision.advance("start", &Value::Null);
        true
    }
}

impl Files {
    pub(super) fn close_reply(&self, id: u64, reply: &Value) -> bool {
        let Some(decision) = self
            .closing
            .borrow()
            .clone()
            .filter(|d| d.pending.get() == Some(id))
        else {
            return false;
        };
        decision.pending.take();
        if decision.committing.get() {
            decision.committed(reply)
        } else {
            decision.advance("reply", reply)
        }
        true
    }

    pub fn stop(&self) {
        self.dismiss(None);
        self.closing.take();
        for (_, job) in self.actions.jobs.take() {
            job.handle.abort()
        }
        self.editor.reset();
        self.preview.reset();
    }
}

impl Decision {
    fn valid(&self, ui: &Window) -> bool {
        self.tab == 0
            || ui
                .panes
                .borrow()
                .iter()
                .any(|p| p.view == self.tab && p.session["attempt"] == self.attempt)
    }
    fn reopen(&self, ui: &Window, request: Option<u64>) {
        if let Some(request) = request {
            ui.request(json!({"op":"files","action":"reopen","request":request,"view":self.view}));
        }
    }
    fn finish(&self, ui: &Rc<Window>) {
        ui.files.as_ref().unwrap().closing.take();
        ui.confirming.set(false);
        if !ui.closing.get() {
            ui.reconcile();
            if ui.window.visible_dialog().is_none() {
                ui.restore_page_focus()
            }
        }
    }

    fn advance(self: &Rc<Self>, event: &str, reply: &Value) {
        let Some(ui) = self.ui.upgrade().filter(|w| !w.closing.get()) else {
            return;
        };
        let event = if self.valid(&ui) { event } else { "reject" };
        let mut result = moke_desktop::layout::query(
            &json!({"ask":"files","kind":"close","state":self.state.take(),
            "event":event,"reply":reply,"now":glib::monotonic_time()/1000}),
        );
        self.state.replace(result["state"].take());
        let request = result["request"].as_u64();
        match text(&result["effect"]) {
            "ask" => {
                let title = if self.command["closeToken"].is_string() {
                    tr("Disconnect?", "断开连接？")
                } else if self.tab == 0 {
                    tr("Close window?", "关闭窗口？")
                } else {
                    tr("Close this session?", "关闭此会话？")
                };
                let dialog = destructive(
                    title,
                    text(&result["detail"]),
                    "close",
                    text(&result["button"]),
                );
                dialog.connect_response(
                    None,
                    glib::clone!(
                        #[weak(rename_to=d)]
                        self,
                        move |_, answer| {
                            d.advance(
                                if answer == "close" {
                                    "accept"
                                } else {
                                    "reject"
                                },
                                &Value::Null,
                            );
                        }
                    ),
                );
                ui.pane().refuse_paste();
                dialog.present(Some(&ui.window));
            }
            "send" => {
                let after = Duration::from_millis(result["afterMs"].as_u64().unwrap_or_default());
                let timeout =
                    Duration::from_millis(result["timeoutMs"].as_u64().unwrap_or_default());
                let cmd = result["command"].take();
                if after.is_zero() {
                    self.send(cmd, timeout)
                } else {
                    glib::timeout_add_local_once(
                        after,
                        glib::clone!(
                            #[weak(rename_to=d)]
                            self,
                            move || d.send(cmd, timeout)
                        ),
                    );
                }
            }
            "close" if self.tab == 0 => ui.shutdown(),
            "close" => {
                self.request.set(request);
                self.committing.set(true);
                let mut cmd = self.command.clone();
                cmd["requireUndo"] = result["guarded"].clone();
                if let Some(id) = ui.request(cmd) {
                    self.pending.set(Some(id))
                } else {
                    self.committed(&json!({"code":"busy"}))
                }
            }
            _ => {
                self.reopen(&ui, request);
                self.finish(&ui);
                let code = text(&result["code"]);
                if !code.is_empty() {
                    ui.error(message(code))
                }
            }
        }
    }

    fn send(self: &Rc<Self>, mut command: Value, timeout: Duration) {
        let Some(ui) = self.ui.upgrade() else { return };
        if !self.valid(&ui) {
            self.advance("reject", &Value::Null);
            return;
        }
        command["op"] = "files".into();
        command["view"] = self.view.into();
        let Some(id) = ui.request(command) else {
            self.advance("reply", &Value::Null);
            return;
        };
        self.pending.set(Some(id));
        glib::timeout_add_local_once(
            timeout,
            glib::clone!(
                #[weak(rename_to=d)]
                self,
                move || {
                    if d.pending.get() == Some(id) {
                        d.pending.take();
                        if let Some(ui) = d.ui.upgrade() {
                            ui.retire(id)
                        }
                        d.advance("timeout", &Value::Null);
                    }
                }
            ),
        );
    }
    fn committed(&self, reply: &Value) {
        let Some(ui) = self.ui.upgrade() else { return };
        let late = reply["data"]["files"]["request"].as_u64();
        let failed = reply["status"] != "ok";
        if failed || late.is_some() {
            self.reopen(&ui, late.or(self.request.get()))
        }
        self.finish(&ui);
        if self.valid(&ui) {
            if late.is_some() || reply["code"] == "last" {
                ui.inspect_close(self.tab, true)
            } else if failed {
                ui.report("disconnect", error_code(reply), true)
            }
        }
    }
}
