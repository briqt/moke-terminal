// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

mod fonts;
mod input;
mod paint;
mod picture;
mod storage;
mod terminal;
mod window;

use adw::prelude::*;
use gtk::{gio, glib};

/// GTK looks for them below the path of the application by itself.
fn register_icons() {
    gio::resources_register_include!("icons.gresource").expect("its own icons");
}

fn main() -> glib::ExitCode {
    if let Some(code) = picture::worker() {
        return code;
    }
    fonts::register();
    register_icons();
    glib::set_application_name("Moke Terminal");
    let app = adw::Application::builder()
        .register_session(true)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .application_id(storage::APPLICATION)
        .build();
    let current = std::cell::RefCell::new(std::rc::Weak::<window::Window>::new());
    let show = std::rc::Rc::new(move |app: &adw::Application, path: Option<String>| {
        let running = current.borrow().upgrade();
        let window = match running {
            Some(window) => window,
            None => match window::Window::open(app, None) {
                Ok(window) => {
                    current.replace(std::rc::Rc::downgrade(&window));
                    window
                }
                Err(error) => {
                    eprintln!("{error}");
                    app.quit();
                    return;
                }
            },
        };
        if let Some(path) = path {
            window.open_directory(path);
        }
        if let Some(active) = app.active_window() {
            active.present();
        }
    });
    let activate = show.clone();
    app.connect_activate(move |app| activate(app, None));
    app.connect_open(move |app, files, _| {
        let [file] = files else {
            eprintln!("Expected one folder.");
            return;
        };
        let Some(path) = file.path() else {
            eprintln!("The folder has no local path.");
            return;
        };
        match path.into_os_string().into_string() {
            Ok(path) => show(app, Some(path)),
            Err(_) => eprintln!("The folder path is not valid UTF-8."),
        }
    });
    // A relative directory belongs to the invoking process, including one
    // whose first character is a dash. Pass a single absolute file to GIO.
    let mut args = std::env::args_os().skip(1);
    let mut launch = vec!["moke-terminal".to_owned()];
    if let Some(path) = args.next() {
        if path.is_empty() || args.next().is_some() {
            eprintln!("Usage: moke-terminal [directory]");
            return glib::ExitCode::FAILURE;
        }
        if path == "--help" {
            return app.run_with_args(&["moke-terminal", "--help"]);
        }
        if path == "--version" {
            println!("Moke Terminal {}", moke_desktop::app_version());
            return glib::ExitCode::SUCCESS;
        }
        let path = match std::path::absolute(path) {
            Ok(path) => path,
            Err(error) => {
                eprintln!("Cannot resolve the folder path: {error}");
                return glib::ExitCode::FAILURE;
            }
        };
        let Ok(path) = path.into_os_string().into_string() else {
            eprintln!("The folder path is not valid UTF-8.");
            return glib::ExitCode::FAILURE;
        };
        launch.push(path);
    }
    app.run_with_args(&launch)
}
