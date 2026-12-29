// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

const MARGIN: i32 = 10;

pub(super) struct Hint {
    pub bar: gtk::Box,
    pub text: gtk::Label,
    pub action: gtk::Button,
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
            .css_classes(["osd", "toolbar"])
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
        bar.append(&text);
        bar.append(&action);
        Self { bar, text, action }
    }

    pub fn update(&self, session: &Value, failure: Option<&str>, remote: bool) {
        let ended = session["stage"] == "disconnected";
        let changed = session["oldFingerprint"].is_string();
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
            Some("offline") => Some(tr("Network unavailable", "网络不可用").to_owned()),
            Some("unreachable") => Some(tr("Host unreachable", "主机不可达").to_owned()),
            _ => None,
        };
        let title = if ended {
            if changed {
                tr("Host key changed.", "主机密钥已变更。")
            } else {
                failure.unwrap_or_else(|| {
                    if remote {
                        tr("Disconnected.", "连接已断开。")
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
        self.action.set_visible(ended);
        self.action.set_label(if changed {
            tr("Verify fingerprint", "核实指纹")
        } else {
            tr("Reconnect", "重新连接")
        });
        if self.text.text() != title {
            self.text.set_text(title);
            self.text.set_tooltip_text(Some(title));
        }
        self.bar.set_visible(true);
    }

    pub fn hide(&self) {
        self.bar.set_visible(false);
        self.action.set_visible(false);
    }
}

impl Window {
    pub(crate) fn place_hint(&self) {
        let bar = &self.controls.hint.bar;
        if !bar.is_visible() {
            return;
        }
        // Overlay measurement includes both outside margins.
        let height = bar.measure(gtk::Orientation::Vertical, -1).1;
        let align = if self.screen.top_occupied(MARGIN, height - MARGIN) {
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
        }
    }
}
