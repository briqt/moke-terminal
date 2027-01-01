// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl PaneView {
    fn telnet_pair(&self, focus: Focus) -> Option<(String, String)> {
        if focus.question != 0 || self.screen.focus() != Some(focus) {
            return None;
        }
        let ui = self.owner.upgrade()?;
        let panes = ui.panes.borrow();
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

    pub(super) fn telnet_menu(self: &Rc<Self>, menu: &context::Menu, focus: Focus) {
        let Some((charset, erase)) = self.telnet_pair(focus) else {
            return;
        };
        let section = menu.section();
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
            let choices = gio::Menu::new();
            let coding = gio::SimpleAction::new_stateful(
                field,
                Some(glib::VariantTy::STRING),
                &current.to_variant(),
            );
            coding.connect_activate(glib::clone!(
                #[weak(rename_to=ui)] self,
                move |_, target| {
                    let Some(value) = target.and_then(|v| v.str()) else { return };
                    if !options.iter().any(|(_, option)| *option == value) {return;}
                    let Some((charset, erase)) = ui.telnet_pair(focus) else { return };
                    let mut cmd = json!({"op":"telnetCoding","view":focus.view,"attempt":focus.attempt,
                        "telnetCharset":charset, "telnetBackspace":erase});
                    cmd[field] = value.into();
                    ui.request(cmd);
                    ui.screen.grab_focus();
                }
            ));
            menu.actions.add_action(&coding);
            for (label, value) in options {
                let choice = gio::MenuItem::new(Some(label), None);
                choice.set_action_and_target_value(
                    Some(&format!("context.{field}")),
                    Some(&value.to_variant()),
                );
                choices.append_item(&choice);
            }
            section.append_submenu(Some(title), &choices);
        }
    }
}
