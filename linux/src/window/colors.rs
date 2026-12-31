// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::colors::{palette, schemes};

pub(super) struct Colors {
    pub scheme: adw::ActionRow,
    pub contrast: adw::SwitchRow,
    retry: Cell<bool>,
}

impl Colors {
    pub fn new(group: &adw::PreferencesGroup) -> Self {
        let scheme = adw::ActionRow::builder()
            .title(tr("Color scheme", "配色"))
            .activatable(true)
            .use_markup(false)
            .build();
        scheme.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let contrast = adw::SwitchRow::builder()
            .title(tr("High contrast", "高对比度"))
            .build();
        group.add(&scheme);
        group.add(&contrast);
        Self {
            scheme,
            contrast,
            retry: Cell::default(),
        }
    }
    pub fn update(&self, data: &Value) {
        let catalog = schemes();
        let dark = &data["schemeDark"];
        let light = &data["schemeLight"];
        let dark_name = catalog
            .pairs
            .iter()
            .find(|p| p.dark == *dark)
            .map(|p| &p.name)
            .or_else(|| catalog.more.iter().find(|s| s.id == *dark).map(|s| &s.name));
        let light_name = catalog
            .pairs
            .iter()
            .find(|p| p.light == *light)
            .map(|p| &p.name);
        let label = match (dark_name, light_name) {
            (Some(a), Some(b)) if a != b => format!(
                "{} · {a}     {} · {b}",
                tr("Dark", "深色"),
                tr("Light", "浅色")
            ),
            (Some(a), _) => a.clone(),
            _ => String::new(),
        };
        self.scheme.set_subtitle(&label);
        self.contrast.set_active(data["highContrast"] == true);
        self.note();
    }

    /// The system turns it on by itself, whatever the switch says.
    fn note(&self) {
        let system = adw::StyleManager::for_display(&self.contrast.display()).is_high_contrast();
        self.contrast
            .set_subtitle(if system && !self.contrast.is_active() {
                tr(
                    "High contrast is on in the system settings.",
                    "系统已开启高对比度。",
                )
            } else {
                ""
            });
    }
}

fn preview(id: &str) -> gtk::DrawingArea {
    let p = palette(id, "");
    let area = gtk::DrawingArea::builder()
        .content_width(92)
        .content_height(32)
        .valign(gtk::Align::Center)
        .build();
    area.set_draw_func(move |_, cr, w, h| {
        let color = |rgb: u32| {
            let [_, r, g, b] = rgb.to_be_bytes();
            cr.set_source_rgb(
                f64::from(r) / 255.,
                f64::from(g) / 255.,
                f64::from(b) / 255.,
            );
        };
        color(p.bg);
        let _ = cr.paint();
        color(p.fg);
        cr.select_font_face(
            "monospace",
            gtk::cairo::FontSlant::Normal,
            gtk::cairo::FontWeight::Normal,
        );
        cr.set_font_size(13.);
        cr.move_to(5., f64::from(h) / 2. + 4.);
        let _ = cr.show_text("Aa");
        let width = (f64::from(w) - 30.) / 6.;
        for n in 0..6 {
            for j in 0..2 {
                color(p.ansi[1 + n + j * 8]);
                cr.rectangle(26. + n as f64 * width, 6. + j as f64 * 11., width - 1., 9.);
                let _ = cr.fill();
            }
        }
    });
    area
}

impl Window {
    fn host_contrast(&self, manager: &adw::StyleManager) {
        if manager.is_high_contrast() {
            self.controls.form.add_css_class("contrast");
        } else {
            self.controls.form.remove_css_class("contrast");
        }
    }

    pub(super) fn install_colors(self: &Rc<Self>) {
        let manager =
            adw::StyleManager::for_display(&gtk::prelude::WidgetExt::display(&self.window));
        // Keep small host details readable on both cards and window backgrounds.
        // Leave high contrast entirely to the theme.
        let css = gtk::CssProvider::new();
        css.load_from_string(".host-page:not(.contrast) .dim-label { opacity: 0.80; }");
        gtk::style_context_add_provider_for_display(
            &gtk::prelude::WidgetExt::display(&self.window),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        self.window.connect_destroy(move |window| {
            gtk::style_context_remove_provider_for_display(
                &gtk::prelude::WidgetExt::display(window),
                &css,
            );
        });
        self.host_contrast(&manager);
        manager.connect_dark_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.appearance()
        ));
        manager.connect_high_contrast_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |manager| {
                ui.host_contrast(manager);
                ui.settings.colors.note();
                ui.appearance();
            }
        ));
        self.appearance();
        let colors = &self.settings.colors;
        colors.scheme.connect_activated(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.show_schemes()
        ));
        colors.contrast.connect_active_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |row| {
                ui.settings.colors.note();
                ui.patch(json!({"highContrast":row.is_active()}));
            }
        ));
    }
    fn appearance(self: &Rc<Self>) {
        if self.closing.get() {
            return;
        }
        let manager =
            adw::StyleManager::for_display(&gtk::prelude::WidgetExt::display(&self.window));
        let result = self
            .host
            .appearance(manager.is_dark(), manager.is_high_contrast());
        if result == protocol::BUSY {
            if !self.settings.colors.retry.replace(true) {
                glib::timeout_add_local_once(
                    std::time::Duration::from_millis(16),
                    glib::clone!(
                        #[weak(rename_to=ui)]
                        self,
                        move || {
                            ui.settings.colors.retry.set(false);
                            ui.appearance();
                        }
                    ),
                );
            }
        } else {
            self.submitted(result);
        }
    }
    pub(super) fn show_schemes(self: &Rc<Self>) {
        let page = adw::PreferencesPage::new();
        let paired = adw::PreferencesGroup::builder()
            .title(tr("Dark and light", "深色与浅色"))
            .build();
        let extra = adw::PreferencesGroup::builder()
            .title(tr("More", "更多"))
            .description(tr("Changes the dark scheme only.", "仅更改深色配色。"))
            .build();
        page.add(&paired);
        page.add(&extra);
        let add = |group: &adw::PreferencesGroup, name: &str, dark: &str, light: Option<&str>| {
            let row = adw::ActionRow::builder()
                .title(name)
                .activatable(true)
                .use_markup(false)
                .build();
            let data = self.settings.values.borrow();
            if data["schemeDark"] == dark && light.is_none_or(|id| data["schemeLight"] == id) {
                row.add_prefix(&gtk::Image::from_icon_name("object-select-symbolic"));
            }
            row.add_suffix(&preview(dark));
            let mut patch = json!({"schemeDark":dark});
            if let Some(id) = light {
                row.add_suffix(&preview(id));
                patch["schemeLight"] = id.into();
            }
            row.connect_activated(glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move |_| {
                    ui.patch(patch.clone());
                    ui.settings.dialog.pop_subpage();
                }
            ));
            group.add(&row);
        };
        let catalog = schemes();
        for pair in &catalog.pairs {
            add(&paired, &pair.name, &pair.dark, Some(&pair.light));
        }
        for choice in &catalog.more {
            add(&extra, &choice.name, &choice.id, None);
        }
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&page));
        self.settings
            .dialog
            .push_subpage(&adw::NavigationPage::new(&view, tr("Color scheme", "配色")));
    }
}
