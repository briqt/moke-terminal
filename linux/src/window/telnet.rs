// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl Window {
    fn telnet_pair(&self, focus: Focus) -> Option<(String, String)> {
        if focus.question != 0 || self.screen.focus() != Some(focus) {
            return None;
        }
        let panes = self.panes.borrow();
        let p = panes.iter().find(|p| {
            p.view == focus.view
                && p.session["attempt"] == focus.attempt
                && p.session["stage"] == "ready"
                && p.session["protocol"] == "telnet"
        })?;
        Some((
            p.session["telnetCharset"].as_str()?.to_owned(),
            p.session["telnetBackspace"].as_str()?.to_owned(),
        ))
    }

    pub(super) fn telnet_menu(self: &Rc<Self>, items: &gtk::Box, pop: &gtk::Popover, focus: Focus) {
        let Some((charset, erase)) = self.telnet_pair(focus) else {
            return;
        };
        items.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        for (title, field, current, options) in [
            (
                tr("Character encoding", "字符编码"),
                "telnetCharset",
                charset,
                [("UTF-8", "UTF_8"), ("GB18030 / GBK", "GB18030")],
            ),
            (
                tr("Backspace key", "退格键"),
                "telnetBackspace",
                erase,
                [
                    (tr("Standard (DEL)", "标准（DEL）"), "DEL"),
                    (tr("Ctrl+H (^H)", "Ctrl+H（^H）"), "CTRL_H"),
                ],
            ),
        ] {
            let box_ = gtk::Box::new(gtk::Orientation::Vertical, 6);
            let sub = gtk::Popover::new();
            sub.set_child(Some(&box_));
            let menu = gtk::MenuButton::builder()
                .label(title)
                .direction(gtk::ArrowType::Right)
                .css_classes(["flat"])
                .popover(&sub)
                .build();
            items.append(&menu);
            let mut first = None;
            for (label, value) in options {
                let button = gtk::CheckButton::with_label(label);
                button.set_group(first.as_ref());
                first.get_or_insert_with(|| button.clone());
                button.set_active(current == value);
                button.connect_toggled(glib::clone!(
                    #[weak(rename_to=ui)] self, #[weak] pop,
                    move |button| {
                        if !button.is_active() { return; }
                        let Some((charset, erase)) = ui.telnet_pair(focus) else { return };
                        let mut cmd = json!({"op":"telnetCoding","view":focus.view,"attempt":focus.attempt,
                            "telnetCharset":charset, "telnetBackspace":erase});
                        cmd[field] = value.into();
                        ui.request(cmd);
                        pop.popdown();
                        ui.screen.grab_focus();
                    }
                ));
                box_.append(&button);
            }
        }
    }
}
