// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{layout::Layout, *};

impl Window {
    pub(super) fn can_edit(&self) -> bool {
        self.deck.is_some()
            && !self.closing.get()
            && self.checking.get().is_none()
            && !self.confirming.get()
            && !self.controls.form.is_visible()
            && self.window.visible_dialog().is_none()
    }

    pub(super) fn edit_layout(&self, view: u64, kind: &str, args: Value) -> bool {
        self.send_edit(view, kind, args, None, false)
    }

    pub(super) fn reveal_pane(&self, view: u64, retry: Option<u64>) -> bool {
        self.send_edit(view, "zoom", json!({"enabled":true}), retry, true)
    }

    fn send_edit(
        &self,
        view: u64,
        kind: &str,
        mut args: Value,
        retry: Option<u64>,
        reveal: bool,
    ) -> bool {
        let (Some(d), Some(revision)) = (&self.deck, self.sidebar.revision.get()) else {
            return false;
        };
        if !self.can_edit() {
            return false;
        }
        args["op"] = "layout".into();
        args["kind"] = kind.into();
        args["view"] = view.into();
        args["revision"] = revision.max(retry.unwrap_or_default()).into();
        self.submit_edit(d, args, reveal.then_some(view), retry.is_some(), None)
    }

    pub(super) fn submit_edit(
        &self,
        d: &deck::Deck,
        command: Value,
        reveal: Option<u64>,
        retried: bool,
        dropped: Option<String>,
    ) -> bool {
        let id = self.next();
        let status = self.host.command(id, command.to_string().as_bytes());
        if status == protocol::BUSY {
            self.error(message("busy"));
        }
        if !self.submitted(status) {
            return false;
        }
        d.edits.borrow_mut().insert(
            id,
            deck::Edit {
                navigation: d.generation(),
                reveal,
                retried,
                dropped,
            },
        );
        true
    }

    pub(super) fn zoom(&self, view: u64) -> bool {
        self.tab(view)
            .filter(|t| t.views.len() > 1)
            .is_some_and(|tab| {
                self.edit_layout(view, "zoom", json!({"enabled":tab.zoom!=Some(view)}))
            })
    }

    pub(super) fn split_request(&self, view: u64, side: &str) -> Option<Value> {
        let tab = self.tab(view)?;
        if !self.can_edit() || self.deck.as_ref()?.opening_split() {
            return None;
        }
        if !self
            .panes
            .borrow()
            .iter()
            .any(|p| p.view == view && (p.group.is_none() || p.session["host"].is_object()))
        {
            return None;
        }
        let next = self.sequence.get() + 1;
        let mut args = Layout::new(self, &tab, false)?
            .placement(json!({"ask":"place","view":next,
          "source":{"root":{"pane":next}},"drag":"tab","target":view,"zone":side}))?;
        args["revision"] = self.sidebar.revision.get()?.into();
        args["target"] = view.into();
        args["side"] = side.into();
        Some(args)
    }

    pub(super) fn split_pane(self: &Rc<Self>, view: u64, side: &str) {
        let Some(position) = self.split_request(view, side) else {
            return;
        };
        let (card, duplicate) = {
            let rows = self.panes.borrow();
            let Some(row) = rows.iter().find(|p| p.view == view) else {
                return;
            };
            if row.group.is_some() {
                let Some(card) = row.session.get("host").filter(|card| card.is_object()) else {
                    return;
                };
                (Some(card.clone()), None)
            } else {
                (
                    None,
                    Some((view, row.session["attempt"].as_u64().unwrap_or_default())),
                )
            }
        };
        self.open_in(card, None, duplicate, false, None, Some(position));
    }

    pub(super) fn pane_shortcut(
        self: &Rc<Self>,
        key: gdk::Key,
        code: u32,
        state: gdk::ModifierType,
    ) -> bool {
        use gdk::{Key, ModifierType as M};
        let pane = self.pane();
        if !self.can_edit()
            || pane.screen.composing()
            || state.intersects(M::SUPER_MASK | M::META_MASK)
        {
            return false;
        }
        if key == Key::Escape && self.cancel_drag() {
            return true;
        }
        let mods = state & (M::ALT_MASK | M::CONTROL_MASK | M::SHIFT_MASK);
        let shift = mods.contains(M::SHIFT_MASK);
        let id = pane.focus.get().view;
        let Some(tab) = self.tab(id) else {
            return false;
        };
        if mods == M::ALT_MASK | M::SHIFT_MASK && pane.screen.has_focus() {
            let side = match key {
                Key::plus | Key::equal | Key::KP_Add => "right",
                Key::minus | Key::underscore | Key::KP_Subtract => "bottom",
                _ => "",
            };
            if !side.is_empty() {
                if !self.shortcuts.repeat(code) {
                    self.split_pane(id, side);
                }
                return true;
            }
        }
        if tab.views.len() < 2 {
            return false;
        }
        if mods == M::CONTROL_MASK | M::SHIFT_MASK
            && crate::input::shortcut_key(&pane.screen.display(), key, code).to_lower() == Key::z
        {
            if !self.shortcuts.repeat(code) {
                self.zoom(id);
            }
            return true;
        }
        if mods != M::ALT_MASK && mods != M::ALT_MASK | M::SHIFT_MASK {
            return false;
        }
        let side = match key {
            Key::Left => "left",
            Key::Right => "right",
            Key::Up => "top",
            Key::Down => "bottom",
            _ => return false,
        };
        if let Some(layout) = Layout::new(self, &tab, false) {
            if shift {
                let mut args = layout.measurements;
                args["side"] = side.into();
                self.edit_layout(id, "adjust", args);
            } else if let Some(next) =
                layout.ask(json!({"ask":"neighbor","view":id,"side":side}))["view"].as_u64()
            {
                self.select(next);
            }
        }
        true
    }

    pub(super) fn pane_actions(self: &Rc<Self>, menu: &context::Menu, view: u64) {
        if !self.can_edit() {
            return;
        }
        let Some(tab) = self.tab(view) else { return };
        let revision = self.sidebar.revision.get();
        let section = menu.section();
        type Action = Box<dyn Fn(&Rc<Window>)>;
        let item = |key: &str, text: &str, enabled: bool, action: Action| {
            let weak = Rc::downgrade(self);
            menu.item(&section, key, text, enabled, move || {
                if let Some(ui) = weak.upgrade()
                    && ui.can_edit()
                    && revision == ui.sidebar.revision.get()
                {
                    action(&ui);
                }
            });
        };
        for (key, label, side) in [
            ("split-right", tr("Split Right", "向右拆分"), "right"),
            ("split-down", tr("Split Down", "向下拆分"), "bottom"),
        ] {
            item(
                key,
                label,
                self.split_request(view, side).is_some(),
                Box::new(move |ui| ui.split_pane(view, side)),
            );
        }
        if tab.views.len() > 1 {
            item(
                "zoom",
                if tab.zoom == Some(view) {
                    tr("Restore Pane", "还原窗格")
                } else {
                    tr("Zoom Pane", "放大窗格")
                },
                true,
                Box::new(move |ui| {
                    ui.zoom(view);
                }),
            );
            let first = tab.first;
            let folded = self.deck.as_ref().unwrap().folded.borrow().contains(&first);
            item(
                "fold",
                if folded {
                    tr("Expand Tab", "展开标签")
                } else {
                    tr("Collapse Tab", "折叠标签")
                },
                true,
                Box::new(move |ui| ui.fold_tab(first)),
            );
            item(
                "equal",
                tr("Equalize Panes", "均分窗格"),
                true,
                Box::new(move |ui| {
                    ui.edit_layout(view, "equalize", json!({}));
                }),
            );
            let at = tab.index + 1;
            item(
                "detach",
                tr("Move to New Tab", "拆成独立标签"),
                true,
                Box::new(move |ui| {
                    ui.edit_layout(view, "detach", json!({"at":at}));
                }),
            );
        }
        if self.can_undo_layout() {
            item(
                "undo-layout",
                tr("Undo Layout Change", "撤销上一步布局"),
                true,
                Box::new(move |ui| {
                    ui.edit_layout(view, "undo", json!({}));
                }),
            );
        }
        if let Some(closed) = self.last_closed() {
            item(
                "reopen",
                tr("Undo Close", "撤销关闭"),
                true,
                Box::new(move |ui| {
                    ui.request(json!({"op":"undo","view":closed}));
                }),
            );
        }
        let rows = self.panes.borrow();
        for whole in [false, true] {
            if whole && tab.views.len() == 1 {
                continue;
            }
            let targets = gio::Menu::new();
            for other in rows.iter().filter(|p| p.view != view) {
                let target = other.view;
                let Some(to) = self.tab(target) else { continue };
                if whole && tab.first == to.first {
                    continue;
                }
                let Some(layout) = Layout::new(self, &to, false) else {
                    continue;
                };
                let options = gio::Menu::new();
                for (label, side) in [
                    (tr("Left", "左侧"), "left"),
                    (tr("Right", "右侧"), "right"),
                    (tr("Above", "上方"), "top"),
                    (tr("Below", "下方"), "bottom"),
                    (tr("Swap", "对调"), "center"),
                ] {
                    let swap = side == "center";
                    if swap && (whole || tab.views.len() == 1) {
                        continue;
                    }
                    let kind = if swap {
                        "swap"
                    } else if whole {
                        "merge"
                    } else {
                        "move"
                    };
                    let mut q = json!({"ask":"place","target":target,"view":view,"drag":if whole{"tab"}else{"pane"},"zone":side});
                    if tab.first != to.first {
                        q["source"] = tab.tree.clone();
                    }
                    let args = layout.placement(q);
                    let weak = Rc::downgrade(self);
                    menu.item(
                        &options,
                        &format!("{kind}-{target}-{side}"),
                        label,
                        args.is_some(),
                        move || {
                            if let Some(ui) = weak.upgrade()
                                && revision == ui.sidebar.revision.get()
                                && let Some(mut request) = args.clone()
                            {
                                request["target"] = target.into();
                                request["side"] = side.into();
                                ui.edit_layout(view, kind, request);
                            }
                        },
                    );
                }
                targets.append_submenu(Some(&other.row.title()), &options);
            }
            if targets.n_items() > 0 {
                section.append_submenu(
                    Some(if whole {
                        tr("Merge Tab", "并入标签")
                    } else {
                        tr("Move Pane", "移动窗格")
                    }),
                    &targets,
                );
            }
        }
    }
}
