// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gtk::Orientation::{Horizontal, Vertical};

/// The preview and both buttons belong to this binding alone.
pub(super) struct Question {
    focus: Focus,
    token: u64,
    sensitive: bool,
    pub actions: gtk::Box,
    pub layer: gtk::ScrolledWindow,
    pub accept: gtk::Button,
}

impl PaneView {
    pub(super) fn end_paste(&self) {
        if let Some(question) = self.pasting.take() {
            self.finish_paste(question, Some(false));
        }
    }

    /// What is typed once the keyboard is back is new input. A paste from before that has not
    /// asked yet no longer does.
    pub(super) fn refuse_paste(&self) {
        let view = self.focus.get().view;
        if view != 0 {
            self.request(json!({"op":"pasteDecision","view":view,"token":0,"accept":false}));
        }
    }

    fn answer_paste(&self, view: u64, token: u64, answer: Option<bool>) {
        // A signal from the previous preview cannot answer its replacement.
        let question = self
            .pasting
            .borrow_mut()
            .take_if(|q| q.focus.view == view && q.token == token);
        if let Some(question) = question {
            self.finish_paste(question, answer);
        }
    }

    fn finish_paste(&self, question: Question, answer: Option<bool>) {
        let current = !self.closing.get() && self.screen.focus() == Some(question.focus);
        let restore = question.layer.focus_child().is_some();
        self.overlay.remove_overlay(&question.layer);
        self.content.set_sensitive(question.sensitive);
        if let Some(yes) = answer {
            self.request(json!({"op":"pasteDecision","view":question.focus.view,
                "token":question.token,"accept":yes && current}));
        }
        if restore && current && self.window.visible_dialog().is_none() {
            self.screen.grab_focus();
        }
    }

    pub(super) fn ask_paste(self: &Rc<Self>, view: u64, data: &Value) {
        let Some(token) = data["token"].as_u64() else {
            return;
        };
        if data["closed"] == true {
            self.answer_paste(view, token, None);
            return;
        }
        let focus = self.focus.get();
        let lines = data["first"]
            .as_array()
            .and_then(|items| items.iter().map(Value::as_str).collect::<Option<Vec<_>>>());
        let Some(lines) = lines.filter(|lines| {
            !lines.is_empty()
                && focus.view == view
                && self.screen.focus() == Some(focus)
                && self.window.visible_dialog().is_none()
        }) else {
            self.request(json!({"op":"pasteDecision","view":view,"token":token,"accept":false}));
            return;
        };
        self.end_paste();
        let count = data["lines"].as_u64().unwrap_or(lines.len() as u64);
        let title = match count {
            1 => tr("Paste 1 line of text?", "粘贴 1 行文本？").to_owned(),
            n => tr("Paste {} lines of text?", "粘贴 {} 行文本？").replace("{}", &n.to_string()),
        };
        let note = tr(
            "The current program will run the pasted text line by line.",
            "当前程序会逐行执行粘贴的内容。",
        );
        let card = gtk::Box::builder()
            .orientation(Vertical)
            .css_classes(["card", "above-terminal"])
            .overflow(gtk::Overflow::Hidden)
            .build();
        let text = gtk::Box::builder()
            .orientation(Vertical)
            .spacing(12)
            .margin_top(22)
            .margin_bottom(20)
            .margin_start(24)
            .margin_end(24)
            .build();
        let heading = gtk::Label::builder()
            .label(&title)
            .css_classes(["title-2"])
            .wrap(true)
            .build();
        let explanation = gtk::Label::builder()
            .label(note)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        let preview = controls::line();
        preview.set_text(&lines.join("\n"));
        preview.set_selectable(false);
        preview.set_xalign(0.);
        preview.set_lines(4);
        preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
        text.append(&heading);
        text.append(&explanation);
        text.append(&preview);
        card.append(&text);
        card.append(&gtk::Separator::new(Horizontal));
        let actions = gtk::Box::new(Horizontal, 0);
        let cancel = gtk::Button::with_label(tr("Cancel", "取消"));
        let accept = gtk::Button::with_label(tr("Paste", "粘贴"));
        for (button, yes) in [(&cancel, false), (&accept, true)] {
            button.set_hexpand(true);
            button.set_height_request(44);
            button.add_css_class("flat");
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=pane)]
                self,
                move |_| pane.answer_paste(view, token, Some(yes))
            ));
        }
        actions.append(&cancel);
        actions.append(&gtk::Separator::new(Vertical));
        actions.append(&accept);
        card.append(&actions);
        let clamp = adw::Clamp::builder()
            .maximum_size(360)
            .tightening_threshold(310)
            .valign(gtk::Align::Center)
            .margin_start(12)
            .margin_end(12)
            .margin_top(12)
            .margin_bottom(12)
            .child(&card)
            .build();
        let layer = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .css_classes(["paste-shade"])
            .accessible_role(gtk::AccessibleRole::AlertDialog)
            .child(&clamp)
            .build();
        layer.update_property(&[
            gtk::accessible::Property::Label(&title),
            gtk::accessible::Property::Modal(true),
        ]);
        layer.update_relation(&[
            gtk::accessible::Relation::LabelledBy(&[heading.upcast_ref()]),
            gtk::accessible::Relation::DescribedBy(&[
                explanation.upcast_ref(),
                preview.upcast_ref(),
            ]),
        ]);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to=pane)]
            self,
            #[weak]
            cancel,
            #[weak]
            accept,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, key, _, _| {
                use gdk::Key;
                match key {
                    Key::Escape => pane.answer_paste(view, token, Some(false)),
                    Key::Return | Key::KP_Enter => {
                        pane.answer_paste(view, token, Some(accept.has_focus()))
                    }
                    Key::Tab | Key::ISO_Left_Tab | Key::KP_Tab => {
                        if accept.has_focus() {
                            cancel.grab_focus();
                        } else {
                            accept.grab_focus();
                        }
                    }
                    _ => return Propagation::Proceed,
                }
                Propagation::Stop
            }
        ));
        layer.add_controller(keys);
        self.overlay.add_overlay(&layer);
        self.overlay.set_clip_overlay(&layer, true);
        // Disable the whole subtree. Each child keeps its own sensitive flag.
        let sensitive = self.content.get_sensitive();
        self.pasting.replace(Some(Question {
            sensitive,
            actions,
            focus,
            token,
            layer,
            accept: accept.clone(),
        }));
        accept.grab_focus();
        self.content.set_sensitive(false);
    }
}
