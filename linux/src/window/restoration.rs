// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl Window {
    pub(crate) fn open_directory(self: &Rc<Self>, path: String) {
        if self.closing.get() {
            return;
        }
        let mut pending = self.directories.borrow_mut();
        pending.push_back(path);
        if pending.len() > 1 || !self.starting.get() || self.restore_request.get().is_some() {
            return;
        }
        drop(pending);
        self.open_pending_directories();
    }

    fn open_pending_directories(self: &Rc<Self>) {
        // A close decision belongs to the tabs the user saw when it was asked.
        // Wait for the last modal interaction, including a sheet opened by another request.
        while !self.closing.get() && !self.directories.borrow().is_empty() {
            if self.checking.get().is_some()
                || self.confirming.get()
                || self.saving.get().is_some()
                || self.picking_import.get()
                || self.window.visible_dialog().is_some()
                || self.window.content().is_some_and(|w| !w.can_target())
            {
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.open_pending_directories();
                    }
                });
                return;
            }
            let path = self.directories.borrow_mut().pop_front().unwrap();
            self.open_from(None, None, None, false, Some(path));
        }
    }

    fn finish_launch(self: &Rc<Self>) {
        if self.directories.borrow().is_empty() && self.panes.borrow().is_empty() {
            self.open_pane(None);
        }
        self.open_pending_directories();
    }

    pub(super) fn launch_window(self: &Rc<Self>) {
        if self.starting.replace(true) {
            return;
        }
        let request = self.request(json!({"op":"restoreWindow"}));
        self.restore_request.set(request);
        if request.is_none() {
            self.finish_launch();
        }
    }

    pub(super) fn restored(self: &Rc<Self>, id: u64, event: &Value) -> bool {
        if self.restore_request.get() != Some(id) {
            return false;
        }
        self.restore_request.set(None);
        if self.closing.get() {
            return true;
        }
        if event["status"] != "ok" {
            self.report("layout", error_code(event), false);
        }
        let data = &event["data"];
        let Some(tabs) = data["tabs"].as_array().filter(|tabs| !tabs.is_empty()) else {
            self.finish_launch();
            return true;
        };
        let index = data["active"].as_u64().unwrap_or_default() as usize;
        let selected = tabs.get(index).and_then(|t| t["view"].as_u64());
        let mut start = Vec::new();
        for entry in tabs {
            let view = entry["view"].as_u64().unwrap();
            self.sequence.set(self.sequence.get().max(view));
            let card = entry.get("host");
            self.add_row(view, card);
            let name =
                entry["label"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if card.is_some() {
                        tr("Unavailable host", "主机不可用")
                    } else {
                        "Shell"
                    });
            let manual = entry["manual"] == true;
            let open = !manual && entry["start"] == true;
            let mut panes = self.panes.borrow_mut();
            let p = panes.iter_mut().find(|p| p.view == view).unwrap();
            p.deferred = (!manual && card.is_some() && !open) || (open && selected == Some(view));
            p.session = json!({"title":name,"userTitle":entry["title"],"stage":"disconnected","phase":"failed","attempt":0,"host":card});
            if manual {
                p.failure = Some(message("manual"));
            }
            p.display();
            if open && selected != Some(view) {
                start.push(view);
            }
        }
        if let Some(d) = &self.deck
            && let Some(selected) = selected
        {
            d.restore.replace(Some((selected, start)));
            self.restore_panes();
            return true;
        }
        for view in start {
            // The plan can also start visible remote siblings.
            let focus = Focus {
                view,
                binding: self.next(),
                ..Focus::default()
            };
            self.submitted(self.host.surface(focus, self.pane().last_size()));
            self.resume_tab(view);
            self.pane().withdraw(focus);
        }
        if let Some(id) = selected {
            self.select(id);
        }
        self.finish_launch();
        true
    }

    pub(super) fn restore_panes(self: &Rc<Self>) {
        let Some(d) = &self.deck else { return };
        let Some((selected, start)) = d.restore.take() else {
            return;
        };
        if self.tab(selected).is_none() {
            d.restore.replace(Some((selected, start)));
            return;
        }
        for id in start {
            if self.first_view(id) == self.first_view(selected) && self.visible_view(id) == id {
                if let Some(p) = self.panes.borrow_mut().iter_mut().find(|p| p.view == id) {
                    p.deferred = true;
                }
                continue;
            }
            let size = self
                .tab(id)
                .and_then(|tab| layout::Layout::new(self, &tab, true))
                .and_then(|l| l.size(&self.pane().screen.grid(), id))
                .unwrap_or_else(|| self.pane().last_size());
            let f = Focus {
                view: id,
                binding: self.next(),
                ..Focus::default()
            };
            self.submitted(self.host.surface(f, size));
            self.resume_tab(id);
            self.pane().withdraw(f);
        }
        self.select(selected);
        self.finish_launch();
    }

    pub(super) fn resume_tab(self: &Rc<Self>, view: u64) {
        let request = self.request(json!({"op":"restart","view":view}));
        if let Some(p) = self.panes.borrow_mut().iter_mut().find(|p| p.view == view) {
            p.deferred = false;
            if let Some(id) = request {
                p.opening = id;
                p.session["phase"] = "starting".into();
                p.session["stage"] = "connecting".into();
            } else {
                p.failure = Some(message("busy"));
            }
            p.display();
        }
    }
}
