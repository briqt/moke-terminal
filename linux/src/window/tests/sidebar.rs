// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the list of sessions tells while the user looks at another one.
use super::*;

fn window(dir: &Path) -> Rc<Window> {
    crate::fonts::register();
    adw::init().unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(false);
    let app = adw::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    Window::open(&app, Some(dir.to_owned())).unwrap()
}

/// Opens another shell unless it is the first, and has it run a command.
fn shell(ui: &Rc<Window>, first: bool, command: &str) -> u64 {
    if !first {
        ui.open_pane(None);
    }
    until("shell", || {
        ui.screen.context().is_some() && !ui.screen.output().trim().is_empty()
    });
    enter(ui, "printf 'at %s\\n' work");
    until("prompt", || ui.screen.output().contains("at work"));
    if !command.is_empty() {
        enter(ui, command);
        // What the terminal shows of the command itself is no news.
        let (echoed, over) = (Rc::new(Cell::new(false)), Duration::from_millis(300));
        let flag = echoed.clone();
        glib::timeout_add_local_once(over, move || flag.set(true));
        until("echo", || echoed.get());
    }
    ui.focus.get().view
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn session_marks() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = window(&dir);
    let report = |state: &str| {
        format!("printf '\\033]7501;state={state}:app=build:msg=TmV4dA\\007'; read -r reply")
    };
    let views = [
        shell(&ui, true, "sleep 3; printf '\\007'"),
        shell(&ui, false, "sleep 2"),
        shell(&ui, false, &report("working")),
        // It is news only if it comes while nobody looks.
        shell(&ui, false, &format!("sleep 2; {}", report("error"))),
        shell(&ui, false, "exit 3"),
        shell(&ui, false, "sleep 60"),
        shell(&ui, false, ""),
    ];
    let row = |view: u64| {
        let panes = ui.panes.borrow();
        let p = panes.iter().find(|p| p.view == view).unwrap();
        let mark = p.session["mark"].as_str().unwrap_or_default().to_owned();
        (mark, p.row.subtitle().unwrap().to_string())
    };
    let shows = |n: usize, mark: &str, words: &str| {
        let (shown, line) = row(views[n]);
        shown == mark && line.starts_with(words)
    };
    until("bell", || shows(0, "attention", tr("Bell", "响铃")));
    until("command ended", || {
        shows(1, "unread", tr("Command finished", "命令已结束"))
    });
    until("in progress", || shows(2, "progress", "Next"));
    until("failed", || shows(3, "failed", "Next"));
    until("ended", || shows(4, "ended", tr("Ended", "已结束")));
    until("running", || shows(5, "none", "sleep · "));
    let line = row(views[5]).1;
    until("time goes on", || row(views[5]).1 != line);
    let style = adw::StyleManager::default();
    for (scheme, name) in [
        (adw::ColorScheme::ForceLight, "marks-light.png"),
        (adw::ColorScheme::ForceDark, "marks-dark.png"),
    ] {
        style.set_color_scheme(scheme);
        until("scheme", || {
            style.is_dark() == (scheme == adw::ColorScheme::ForceDark)
        });
        capture(&ui, &dir, name);
    }
    ui.split.set_show_sidebar(false);
    let button = &ui.controls.news.button;
    let tip = tr("1 session needs attention", "1 个会话需要处理");
    assert_eq!(button.tooltip_text().as_deref(), Some(tip));
    capture(&ui, &dir, "marks-hidden.png");
    ui.next_waiting();
    assert_eq!(ui.focus.get().view, views[0]);
    until("seen", || shows(0, "none", ""));
    assert_ne!(button.tooltip_text().as_deref(), Some(tip));
    // Nothing else needs the user, so it stays where it is.
    ui.next_waiting();
    assert_eq!(ui.focus.get().view, views[0]);
    ui.shutdown();
    until("stopped", || ui.host.drained());
}
