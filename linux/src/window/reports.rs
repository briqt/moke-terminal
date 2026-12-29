// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

impl Window {
    pub(super) fn crash_notice(self: &Rc<Self>) {
        let toast = adw::Toast::builder()
            .title(tr(
                "Moke Terminal quit unexpectedly.",
                "Moke Terminal 意外退出。",
            ))
            .button_label(tr("View reports", "查看记录"))
            .timeout(0)
            .build();
        toast.connect_button_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.reports()
        ));
        self.toast.add_toast(toast);
    }

    pub(super) fn show_reports(self: &Rc<Self>, data: &Value) {
        let dialog = adw::PreferencesDialog::builder()
            .title(tr("Crash reports", "崩溃记录"))
            .search_enabled(false)
            .build();
        let page = adw::PreferencesPage::new();
        let group = adw::PreferencesGroup::new();
        page.add(&group);
        dialog.add(&page);
        let entries = data["reports"].as_array().map_or(&[][..], Vec::as_slice);
        group.set_description(Some(if entries.is_empty() {
            tr("No crash reports.", "暂无崩溃记录。")
        } else {
            tr(
                "The five most recent reports are stored locally.",
                "仅在本机保留最近五条记录。",
            )
        }));
        for entry in entries {
            let Some(id) = entry["id"].as_str() else {
                continue;
            };
            let report = &entry["report"];
            let heading = report["createdAt"]
                .as_str()
                .unwrap_or(tr("Unreadable report", "记录无法读取"));
            let row = adw::ExpanderRow::builder()
                .title(heading)
                .use_markup(false)
                .build();
            if report.is_object() {
                let text = serde_json::to_string_pretty(report).unwrap();
                let label = gtk::Label::builder()
                    .label(&text)
                    .selectable(true)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::Char)
                    .xalign(0.)
                    .css_classes(["monospace"])
                    .margin_top(12)
                    .margin_bottom(12)
                    .margin_start(12)
                    .margin_end(12)
                    .build();
                row.add_row(&label);
                let copy = adw::ActionRow::builder()
                    .title(tr("Copy", "复制"))
                    .activatable(true)
                    .build();
                copy.connect_activated(glib::clone!(
                    #[strong]
                    text,
                    move |row| row.clipboard().set_text(&text)
                ));
                row.add_row(&copy);
                let save = adw::ActionRow::builder()
                    .title(tr("Save as…", "另存为…"))
                    .activatable(true)
                    .build();
                save.connect_activated(glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    #[weak]
                    dialog,
                    move |_| ui.export_report(&dialog, text.clone())
                ));
                row.add_row(&save);
            }
            let delete = adw::ActionRow::builder()
                .title(tr("Delete", "删除"))
                .activatable(true)
                .css_classes(["error"])
                .build();
            let id = id.to_owned();
            delete.connect_activated(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                #[weak]
                dialog,
                move |_| {
                    let alert = adw::AlertDialog::new(
                        Some(tr("Delete crash report?", "删除崩溃记录？")),
                        None,
                    );
                    alert.add_response("cancel", tr("Cancel", "取消"));
                    alert.add_response("delete", tr("Delete", "删除"));
                    alert.set_close_response("cancel");
                    alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
                    alert.connect_response(
                        None,
                        glib::clone!(
                            #[weak]
                            ui,
                            #[weak]
                            dialog,
                            #[strong]
                            id,
                            move |_, action| {
                                if action == "delete" {
                                    dialog.close();
                                    ui.delete_report(&id);
                                }
                            }
                        ),
                    );
                    alert.present(Some(&ui.window));
                }
            ));
            row.add_row(&delete);
            group.add(&row);
        }
        dialog.present(Some(&self.window));
    }

    fn export_report(&self, dialog: &adw::PreferencesDialog, text: String) {
        let save = gtk::FileDialog::builder()
            .initial_name("moke-report.json")
            .build();
        let dest = dialog.downgrade();
        save.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let failed = move || {
                if let Some(dialog) = dest.upgrade() {
                    dialog.add_toast(adw::Toast::new(tr(
                        "Can't save the report.",
                        "无法保存记录。",
                    )));
                }
            };
            match result {
                Ok(file) => file.replace_contents_async(
                    text,
                    None,
                    false,
                    gio::FileCreateFlags::PRIVATE | gio::FileCreateFlags::REPLACE_DESTINATION,
                    gio::Cancellable::NONE,
                    move |result| {
                        if result.is_err() {
                            failed()
                        }
                    },
                ),
                Err(e)
                    if e.matches(gtk::DialogError::Dismissed)
                        || e.matches(gtk::DialogError::Cancelled) => {}
                Err(_) => failed(),
            }
        });
    }
}
