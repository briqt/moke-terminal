// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use presentation::{Menu, Selection, Source};
use std::{collections::VecDeque, sync::Arc};

pub(super) struct Target {
    view: u64,
    revision: u64,
    rows: Vec<Arc<Value>>,
    pub state: Selection,
}

#[derive(Default)]
pub(super) struct Actions {
    pub input: Cell<Option<Focus>>,
    pub held: RefCell<std::collections::HashSet<gdk::Key>>,
    questions: RefCell<VecDeque<(u64, Value)>>,
    shown: RefCell<Option<(u64, adw::AlertDialog)>>,
    pub jobs: RefCell<HashMap<u64, native::Job>>,
}

impl Files {
    pub(super) fn target(&self, kind: Menu) -> Target {
        let list = self.model.borrow();
        let loc = &list.location;
        let mut state = Selection {
            source: match text(&loc["source"]) {
                "local" => Source::Local,
                "remote" => Source::Remote,
                "telnet" => Source::Telnet,
                "localSsh" => Source::LocalSsh,
                _ => Source::Unknown,
            },
            disconnected: list.disconnected(),
            writable: loc["writable"] == true,
            has_path: loc["location"].is_object(),
            insertable: loc["insertable"] == true,
            sort: text(&loc["sort"]).to_owned(),
            reverse: loc["reverse"] == true,
            hidden: loc["hidden"] == true,
            editing: self.editor.active(),
            retry_storage: self.activity.retry.get(),
            ..Default::default()
        };
        let mut revision = list.revision;
        let mut rows = Vec::new();
        if kind == Menu::Rows {
            // Snapshot the actual highlighted entries in display order.
            // Keep their immutable data until the menu closes.
            let selection = self.selection.selection();
            for n in 0..selection.size() {
                let pos = selection.nth(n as u32) as usize;
                if let Some(row) = pos
                    .checked_sub(list.offset())
                    .and_then(|i| list.rows.get(i))
                {
                    state.folders += usize::from(row["directory"] == true);
                    state.insertable &= row["insertable"] == true;
                    rows.push(row.clone());
                }
            }
            state.count = rows.len();
        } else if kind == Menu::Preview {
            let preview = &self.preview;
            revision = preview.revision.get();
            state.wrapped = preview.wrapped.get();
            state.text = preview.is_text();
            state.changed = preview.changed.get();
            rows.push(Arc::new(json!({"key":*preview.key.borrow()})));
        }
        Target {
            view: self.current.get(),
            revision,
            rows,
            state,
        }
    }

    pub(super) fn row_action(self: &Rc<Self>, key: &str) {
        let target = self.target(Menu::Rows);
        let items = presentation::menu(Menu::Rows, &target.state, chinese());
        if let Some(item) = items.iter().find(|item| {
            item.enabled && (item.id == key || key == "delete" && item.id == "deleteRemote")
        }) {
            self.action(item.id, &target);
        }
    }

    pub(super) fn action(self: &Rc<Self>, id: &str, target: &Target) {
        if self.sent.get() != target.view || target.view == 0 {
            return;
        }
        let first = target.rows.first().map(|r| &r["key"]);
        let keys = || {
            target
                .rows
                .iter()
                .map(|row| &row["key"])
                .collect::<Vec<_>>()
        };
        let send = |action, mut args: Value| {
            args["revision"] = target.revision.into();
            self.issue(target.view, action, args)
        };
        if matches!(id, "newFolder" | "newFile" | "rename" | "open" | "preview") {
            self.focus()
        }
        match id {
            "name" | "size" | "time" => {
                send(
                    "view",
                    json!({"sort":id,"reverse":id==target.state.sort && !target.state.reverse,
                "filter":self.query.borrow().as_str(),"hidden":target.state.hidden}),
                );
            }
            "hidden" => {
                send(
                    "view",
                    json!({"sort":target.state.sort, "reverse":target.state.reverse,
                    "filter":self.query.borrow().as_str(),"hidden":!target.state.hidden}),
                );
            }
            "copy" if target.rows.len() > 2000 => {
                send("copySelection", json!({"count":target.rows.len()}));
            }
            "copy" | "copyFolder" => {
                send("copyPath", json!({"keys":keys()}));
            }
            "insert" => {
                if let Some(ui) = self.ui.upgrade() {
                    self.actions.input.set(Some(ui.pane().focus.get()));
                    if send("insertPath", json!({"keys":keys()})).is_none() {
                        self.actions.input.take();
                    }
                }
            }
            "newFolder" | "newFile" => {
                send("create", json!({"folder":id=="newFolder"}));
            }
            "rename" => {
                send("rename", json!({"key":first}));
            }
            "delete" | "deleteRemote" => {
                send("delete", json!({"keys":keys()}));
            }
            "preview" | "open" => {
                send("enter", json!({"key":first}));
            }
            "external" => {
                send("open", json!({"key":first}));
            }
            "reveal" => {
                send("reveal", json!({"key":first}));
            }
            "download" | "save" => {
                send("download", json!({"keys":keys(),"choose":id=="save"}));
            }
            "upload" | "uploadFolder" => {
                send("import", json!({"folders":id=="uploadFolder"}));
            }
            "clear" => {
                send("clearRecords", json!({}));
            }
            "retry" => {
                self.activity.retry.set(false);
                send("retryStorage", json!({}));
            }
            "find" => self.preview.find(),
            "wrap" => self.preview.wrap(),
            "reload" => {
                send("reload", json!({}));
            }
            _ => (),
        }
    }

    pub(super) fn answer_later(self: &Rc<Self>, view: u64, question: Value) {
        let Some(request) = question["request"].as_u64() else {
            return;
        };
        if self.sent.get() != view
            || request == 0
            || self
                .actions
                .shown
                .borrow()
                .as_ref()
                .is_some_and(|q| q.0 == request)
            || self
                .actions
                .questions
                .borrow()
                .iter()
                .any(|(_, q)| q["request"] == request)
        {
            return;
        }
        self.actions
            .questions
            .borrow_mut()
            .push_back((view, question));
        self.next_question()
    }

    pub(super) fn next_question(self: &Rc<Self>) {
        let Some(ui) = self.ui.upgrade() else { return };
        if ui.closing.get()
            || ui.window.visible_dialog().is_some()
            || self.actions.shown.borrow().is_some()
        {
            return;
        }
        let Some((view, q)) = self.actions.questions.borrow_mut().pop_front() else {
            return;
        };
        if view != self.sent.get() {
            return;
        }
        let id = q["request"].as_u64().unwrap();
        let dialog = adw::AlertDialog::new(Some(text(&q["title"])), Some(text(&q["message"])));
        for option in q["buttons"].as_array().into_iter().flatten() {
            let key = text(&option["choice"]);
            dialog.add_response(key, text(&option["label"]));
            if option["default"] == true {
                dialog.set_default_response(Some(key));
                dialog.set_close_response(key)
            }
            if option["destructive"] == true {
                dialog.set_response_appearance(key, adw::ResponseAppearance::Destructive)
            }
        }
        self.actions.shown.replace(Some((id, dialog.clone())));
        dialog.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=p)]
                self,
                move |source, choice| {
                    let live = p
                        .actions
                        .shown
                        .borrow_mut()
                        .take_if(|q| q.0 == id && q.1 == *source);
                    if live.is_some() {
                        p.issue(view, "answer", json!({"request":id,"choice":choice}));
                        p.next_question();
                    }
                }
            ),
        );
        dialog.present(Some(&ui.window));
    }

    pub(super) fn dismiss(&self, request: Option<u64>) {
        self.actions
            .questions
            .borrow_mut()
            .retain(|(_, v)| request.is_some_and(|n| v["request"] != n));
        let q = self
            .actions
            .shown
            .borrow_mut()
            .take_if(|q| request.is_none_or(|n| q.0 == n));
        if let Some((_, d)) = q {
            d.force_close()
        }
    }

    pub(super) fn leave_actions(&self) {
        self.dismiss(None);
        self.cancel_choosers();
        self.actions.input.take();
        self.release_key(None);
        self.editor.reset();
        self.preview.reset();
        self.activity.leave();
        self.finish_drag();
    }
}
