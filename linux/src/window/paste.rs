// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

use super::controls::line;

impl PaneView {
    /// Takes the question about a paste away. That is its answer, too.
    pub(super) fn end_paste(&self) {
        let asked = self.pasting.borrow().clone();
        if let Some((_, dialog)) = asked {
            controls::dismiss_dialog(&dialog);
        }
    }
    pub(super) fn ask_paste(self: &Rc<Self>, view: u64, data: &Value) {
        let focus = self.focus.get();
        let token = data["token"].clone();
        let over = data["closed"] == true;
        if !over || self.pasting.borrow().as_ref().is_some_and(|p| p.0 == token) {
            self.end_paste();
        }
        if over {
            return;
        }
        let lines = data["first"]
            .as_array()
            .and_then(|items| items.iter().map(Value::as_str).collect::<Option<Vec<_>>>());
        let Some(lines) = lines.filter(|lines| {
            !lines.is_empty() && focus.view == view && self.screen.focus() == Some(focus)
        }) else {
            self.request(json!({"op":"pasteDecision","view":view,"token":token,"accept":false}));
            return;
        };
        let count = data["lines"].as_u64().unwrap_or(lines.len() as u64);
        let title = match count {
            1 => tr("Paste 1 line of text?", "粘贴 1 行文本？").to_owned(),
            n => tr("Paste {} lines of text?", "粘贴 {} 行文本？").replace("{}", &n.to_string()),
        };
        let prompt = adw::AlertDialog::new(
            Some(&title),
            Some(tr(
                "The current program will run the pasted text line by line.",
                "当前程序会逐行执行粘贴的内容。",
            )),
        );
        let preview = line();
        preview.set_text(&lines.join("\n"));
        // A text that can be selected would take the keyboard.
        preview.set_selectable(false);
        preview.set_xalign(0.);
        preview.set_lines(4);
        preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
        prompt.set_extra_child(Some(&preview));
        prompt.add_response("cancel", tr("Cancel", "取消"));
        prompt.add_response("paste", tr("Paste", "粘贴"));
        prompt.set_close_response("cancel");
        prompt.set_default_response(Some("paste"));
        self.pasting.replace(Some((token.clone(), prompt.clone())));
        prompt.connect_response(
            None,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_, response| {
                    ui.pasting.borrow_mut().take_if(|p| p.0 == token);
                    ui.request(json!({
                        "op": "pasteDecision",
                        "view": view,
                        "token": token,
                        "accept": response == "paste" && ui.screen.focus() == Some(focus)
                    }));
                }
            ),
        );
        prompt.connect_closed(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                if ui.screen.focus() == Some(focus) && !ui.closing.get() {
                    ui.screen.grab_focus();
                }
            }
        ));
        prompt.present(Some(&self.window));
    }
}
