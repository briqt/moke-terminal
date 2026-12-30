// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl Window {
    pub(super) fn launch_window(self: &Rc<Self>) {
        if self.starting.replace(true) {
            return;
        }
        let request = self.request(json!({"op":"restoreWindow"}));
        self.restore_request.set(request);
        if request.is_none() {
            self.open_pane(None);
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
            if self.panes.borrow().is_empty() {
                self.open_pane(None);
            }
            return true;
        };
        let mut start = Vec::new();
        for entry in tabs {
            let view = entry["view"].as_u64().unwrap();
            self.sequence.set(self.sequence.get().max(view));
            let card = entry.get("host");
            self.add_row(view, card);
            let name = entry["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| card.and_then(|h| h["name"].as_str().filter(|s| !s.is_empty())))
                .or_else(|| card.and_then(|h| h["address"].as_str()))
                .unwrap_or(if card.is_some() {
                    tr("Unavailable host", "主机不可用")
                } else {
                    "Shell"
                });
            let open = entry["start"] == true;
            let mut panes = self.panes.borrow_mut();
            let p = panes.iter_mut().find(|p| p.view == view).unwrap();
            p.deferred = card.is_some() && !open;
            p.session = json!({"title":name,"userTitle":entry["title"],"stage":"disconnected","phase":"failed","attempt":0,"host":card});
            if entry["manual"] == true {
                p.failure = Some(tr("Start this shell manually.", "请手动启动此 Shell。"));
            }
            p.display();
            if open {
                start.push(view);
            }
        }
        for view in start {
            self.resume_tab(view);
        }
        let index = data["active"].as_u64().unwrap_or_default() as usize;
        if let Some(id) = tabs.get(index).and_then(|t| t["view"].as_u64()) {
            self.select(id);
        }
        true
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
