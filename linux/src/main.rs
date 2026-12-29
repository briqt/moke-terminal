// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

mod input;
mod paint;
mod storage;
mod terminal;
mod window;

use adw::prelude::*;
use gtk::glib;

fn main() -> glib::ExitCode {
    glib::set_application_name("Moke Terminal");
    let app = adw::Application::builder()
        .application_id(storage::APPLICATION)
        .build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
        } else if let Err(error) = window::Window::open(app, None) {
            eprintln!("{error}");
            app.quit();
        }
    });
    app.run()
}
