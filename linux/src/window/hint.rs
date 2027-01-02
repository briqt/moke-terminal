// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

const MARGIN: i32 = 10;

pub(super) struct Hint {
    pub bar: gtk::Box,
    pub text: gtk::Label,
    pub login: gtk::Button,
    pub dismiss: gtk::Button,
    pub action: gtk::Button,
    pub alternative: gtk::Button,
    pub edit: gtk::Button,
    pub cancel: gtk::Button,
    /// Of which session it was at the bottom or not.
    below: Cell<Option<(u64, bool)>>,
    pub(super) prefer_bottom: Cell<bool>,
}

/// Trying again can't help. The host was deleted or leads elsewhere by now.
pub(super) fn unavailable(session: &Value) -> bool {
    let reason = session["reason"].as_str();
    matches!(reason, Some("missing" | "conflict"))
}

impl Hint {
    pub fn new() -> Self {
        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Start)
            .margin_top(MARGIN)
            .margin_bottom(MARGIN)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["toolbar", "above-terminal"])
            .visible(false)
            .build();
        let text = gtk::Label::builder()
            .single_line_mode(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .margin_start(8)
            .margin_end(8)
            .margin_top(5)
            .margin_bottom(5)
            .accessible_role(gtk::AccessibleRole::Status)
            .build();
        let action = gtk::Button::builder()
            .css_classes(["flat"])
            .visible(false)
            .build();
        let alternative = gtk::Button::builder()
            .css_classes(["flat"])
            .visible(false)
            .build();
        let login = gtk::Button::builder()
            .css_classes(["flat"])
            .visible(false)
            .build();
        let dismiss = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr("Dismiss", "关闭"))
            .css_classes(["flat"])
            .visible(false)
            .build();
        let button = |label| {
            gtk::Button::builder()
                .label(label)
                .visible(false)
                .css_classes(["flat"])
                .build()
        };
        let edit = button(tr("Edit host", "编辑主机"));
        let cancel = button(tr("Cancel", "取消"));
        bar.append(&text);
        bar.append(&edit);
        bar.append(&cancel);
        bar.append(&alternative);
        bar.append(&login);
        bar.append(&dismiss);
        bar.append(&action);
        Self {
            bar,
            text,
            login,
            dismiss,
            action,
            alternative,
            edit,
            cancel,
            below: Cell::default(),
            prefer_bottom: Cell::default(),
        }
    }
}

impl Window {
    pub(super) fn with_toasts(self: &Rc<Self>, content: &gtk::Box) -> gtk::Overlay {
        let toast = &self.toast;
        // A margin on the toast itself still lets it slide across the buttons.
        // Keep its whole animation inside the space above the notice.
        let layer = gtk::Overlay::new();
        layer.set_child(Some(content));
        toast.set_halign(gtk::Align::Center);
        toast.set_valign(gtk::Align::End);
        toast.set_overflow(gtk::Overflow::Hidden);
        layer.add_overlay(toast);
        let owner = Rc::downgrade(self);
        layer.connect_get_child_position(move |layer, _| {
            let ui = owner.upgrade()?;
            let top = ui
                .views
                .borrow()
                .iter()
                .filter_map(|pane| {
                    let bar = &pane.hint.bar;
                    if !bar.is_mapped() || bar.valign() != gtk::Align::End {
                        return None;
                    }
                    let bounds = bar.compute_bounds(layer)?;
                    (bounds.y() + bounds.height() + MARGIN as f32 >= layer.height() as f32)
                        .then_some(bounds.y() as i32)
                })
                .min()?;
            Some(gdk::Rectangle::new(0, 0, layer.width(), top.max(0)))
        });
        // Keep the native dismiss shortcut after the focused control has had Escape.
        let keys = gtk::EventControllerKey::new();
        let toast = toast.clone();
        keys.connect_key_pressed(move |keys, key, _, _| {
            (key == gdk::Key::Escape && keys.forward(&toast)).into()
        });
        content.add_controller(keys);
        layer
    }
}

impl Hint {
    pub fn update(&self, session: &Value, failure: Option<&str>, remote: bool) {
        self.edit.set_visible(false);
        self.cancel.set_visible(false);
        self.text.set_single_line_mode(!self.text.wraps());
        self.login.set_visible(false);
        self.dismiss.set_visible(false);
        let changed = session["oldFingerprint"].is_string();
        let disconnected = session["stage"] == "disconnected";
        self.prefer_bottom.set(disconnected);
        let ended = disconnected || changed;
        let waiting = match session["moshWait"].as_str() {
            Some("first") => Some(
                tr(
                    "Waiting for the server’s first response…",
                    "等待服务器首次响应…",
                )
                .to_owned(),
            ),
            Some("server" | "ack") => session["moshSeconds"].as_u64().map(|seconds| {
                let label = if session["moshWait"] == "ack" {
                    tr("Waiting for input confirmation", "等待输入确认")
                } else {
                    tr("Waiting for server response", "等待服务器响应")
                };
                format!("{label} · {seconds} {}", tr("s", "秒"))
            }),
            Some("offline") => Some(
                tr(
                    "Network unavailable. Will resume automatically.",
                    "网络不可用，恢复后自动继续。",
                )
                .to_owned(),
            ),
            Some("unreachable") => Some(
                tr(
                    "Host unreachable. Will resume automatically.",
                    "主机不可达，恢复后自动继续。",
                )
                .to_owned(),
            ),
            _ => None,
        };
        let title = if ended {
            if changed {
                message("changed")
            } else if session["reason"] == "clearedPin" {
                tr("Host fingerprint cleared.", "已清除主机指纹。")
            } else {
                failure.unwrap_or_else(|| {
                    if remote {
                        message("disconnected")
                    } else {
                        tr("Session ended.", "会话已结束。")
                    }
                })
            }
        } else if let Some(waiting) = waiting.as_deref() {
            waiting
        } else if remote
            && (session.is_null()
                || matches!(session["stage"].as_str(), Some("connecting" | "opening")))
        {
            tr("Connecting…", "连接中…")
        } else {
            self.hide();
            return;
        };
        self.cancel.set_visible(!ended && waiting.is_none());
        self.edit.set_visible(
            ended
                && !changed
                && session["host"]["source"] == "saved"
                && session["reason"] != "missing"
                && session["phase"] == "failed",
        );
        self.action.set_visible(ended);
        let alternative = match session["alternative"].as_str() {
            Some("shell") => Some(tr("Use a plain shell", "使用普通 Shell")),
            Some("ssh") => Some(tr("Use SSH this time", "本次改用 SSH")),
            _ => None,
        };
        self.alternative.set_visible(ended && alternative.is_some());
        if let Some(label) = alternative {
            self.alternative.set_label(label);
        }
        self.action.set_label(if changed {
            tr("Verify fingerprint", "核实指纹")
        } else if remote && unavailable(session) {
            tr("Hosts", "主机")
        } else if remote {
            tr("Reconnect", "重新连接")
        } else {
            tr("Restart", "重新启动")
        });
        if self.text.text() != title {
            self.text.set_text(title);
            self.text.set_tooltip_text(Some(title));
        }
        self.bar.set_visible(true);
    }

    pub fn hide(&self) {
        self.bar.set_visible(false);
        self.edit.set_visible(false);
        self.cancel.set_visible(false);
        self.login.set_visible(false);
        self.dismiss.set_visible(false);
        self.action.set_visible(false);
        self.alternative.set_visible(false);
    }
}

impl PaneView {
    pub(crate) fn place_hint(&self) {
        let hint = &self.hint;
        let bar = &hint.bar;
        if !bar.is_visible() {
            hint.below.set(None);
            return;
        }
        // Where it was says nothing about another session.
        let view = self.focus.get().view;
        let was = hint.below.get().filter(|(of, _)| *of == view);
        // Overlay measurement includes both outside margins.
        let height = bar
            .measure(gtk::Orientation::Vertical, self.screen.width().max(1))
            .1;
        let prefer_bottom = hint.prefer_bottom.get();
        let below = self
            .screen
            .strip_below(height - MARGIN, was.map(|w| w.1), prefer_bottom);
        hint.below
            .set(below.filter(|_| !prefer_bottom).map(|below| (view, below)));
        let align = if below == Some(true) {
            gtk::Align::End
        } else {
            gtk::Align::Start
        };
        if bar.valign() != align {
            bar.set_valign(align);
            // A change of edge alone does not change the child's requisition.
            if let Some(overlay) = bar.parent() {
                overlay.queue_allocate();
            }
            if let Some(layer) = self.owner.upgrade().and_then(|w| w.toast.parent()) {
                layer.queue_allocate();
            }
        }
    }
}

impl Window {
    /// The shared layer decides whether a failure is worth telling. `attached` tells whether what
    /// it belongs to can still be seen.
    pub(super) fn report(&self, place: &str, code: &str, attached: bool) {
        use moke_desktop::notice::{Route, route};
        if route(place, code, attached) == Route::Silent {
            return;
        }
        let text = moke_desktop::message::text(&format!("{place}.{code}"), chinese());
        // It may have been done there all the same.
        let unknown = match place {
            "manage" => "manage.unknown",
            _ => "operation",
        };
        self.error(text.unwrap_or_else(|| message(unknown)));
    }

    /// The same for a session, whose code can name its place itself, as in `upload.folder`.
    pub(super) fn report_session(&self, view: u64, code: &str) {
        use moke_desktop::notice::{Route, route};
        let (place, code) = code.split_once('.').unwrap_or(("terminal", code));
        let looking = self.pane().focus.get().view == view;
        // Nobody waits for a paste into a terminal they have left.
        let there = looking || !matches!(place, "paste" | "drop");
        if looking || route(place, code, there) == Route::Float {
            self.report(place, code, there);
        }
    }
}
