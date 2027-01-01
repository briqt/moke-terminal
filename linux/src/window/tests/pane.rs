// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// Use a real shell so a focus indicator alone cannot pass the test.
pub(super) fn first_key(ui: &Rc<Window>) {
    let screen = &ui.pane.screen;
    let first = ui.pane.focus.get().view;
    assert_eq!(screen.accessible_role(), gtk::AccessibleRole::Terminal);
    enter(
        ui,
        r#"stty raw -echo; printf 'focus-%s\r\n' ready; for i in {1..4}; do IFS= read -r -n1 k; printf 'focus-%s\r\n' "$k"; done; stty sane"#,
    );
    until("reading characters", || {
        screen.output().contains("focus-ready")
    });
    let check = |key: &str| {
        send_key(key);
        let echo = format!("focus-{key}");
        until(&echo, || screen.output().contains(&echo));
    };
    ui.pane.open_find();
    until("find", || ui.pane.find.entry.focus_child().is_some());
    for label in [
        tr("Previous match", "上一处"),
        tr("Next match", "下一处"),
        tr("Close find", "关闭查找"),
    ] {
        send_key("Tab");
        until(label, || {
            gtk::prelude::GtkWindowExt::focus(&ui.window)
                .is_some_and(|w| w.tooltip_text().as_deref() == Some(label))
        });
    }
    send_key("Escape");
    until("find closed", || !ui.pane.find.bar.is_visible());
    check("a");

    ui.confirm_close(first, "Test");
    let dialog = ui
        .window
        .visible_dialog()
        .and_downcast::<adw::AlertDialog>()
        .unwrap();
    respond(ui, &dialog, "cancel");
    until("dialog closed", || ui.window.visible_dialog().is_none());
    check("b");

    let old = screen.context().unwrap();
    screen.preedit("zhong");
    let away = gtk::Window::builder().transient_for(&ui.window).build();
    away.present();
    until("inactive window", || {
        !ui.window.is_active() && screen.context().is_none()
    });
    assert!(!screen.composing());
    away.destroy();
    until("active again", || {
        ui.window.is_active() && screen.context().is_some()
    });
    old.emit_by_name::<()>("commit", &[&"stale"]);
    check("c");

    ui.open_pane(None);
    until("another session", || {
        ui.pane.focus.get().view != first
            && screen.context().is_some()
            && !screen.output().trim().is_empty()
    });
    let second = ui.pane.focus.get().view;
    assert!(ui.select(first));
    until("original shell", || {
        screen.output().contains("focus-c") && screen.context().is_some()
    });
    check("d");
    independent(ui, second);
}

fn independent(ui: &Rc<Window>, second: u64) {
    let pane = &ui.pane;
    let first = pane.focus.get();
    let controllers = ui.window.observe_controllers();
    let count = controllers.n_items();
    let other = PaneView::new(
        Rc::downgrade(ui),
        ui.host.clone(),
        ui.window.clone(),
        Terminal::new(),
    );
    other.install();
    pane.overlay.add_overlay(&other.body);
    other.bind(second);
    // Exercise both widget trees without changing the host's current session.
    let focus = other.focus.get();
    assert_ne!(focus.binding, first.binding);
    other.screen.accept(Some(focus));
    other.open_find();
    assert!(other.find.bar.is_visible() && !pane.find.bar.is_visible());
    other.close_find(true);
    other.show_prompt(Some(&json!({"attempt":1,"ask":2,"kind":"password"})));
    other.login.password.set_text("test");
    assert!(other.login.ask.is_visible() && !pane.login.ask.is_visible());
    assert!(pane.login.password.text().is_empty());
    other.show_prompt(None);
    assert!(other.login.password.text().is_empty());
    other
        .hint
        .update(&json!({"stage":"disconnected"}), None, false);
    assert!(other.hint.bar.is_visible() && !pane.hint.bar.is_visible());
    other.receive(
        second,
        "upload",
        &json!({"state":"failed","title":"transfer"}),
    );
    assert_eq!(other.uploads.state(second), "failed");
    assert!(pane.uploads.state(second).is_null());
    other.receive(
        second,
        "pasteConfirm",
        &json!({"token":7,"first":["one","two"]}),
    );
    assert!(other.pasting.borrow().is_some() && pane.pasting.borrow().is_none());
    assert!(pane.screen.is_sensitive() && !other.screen.is_sensitive());
    other.receive(second, "pasteConfirm", &json!({"token":7,"closed":true}));
    assert!(other.pasting.borrow().is_none());
    other.detach();
    other.stop();
    other.finish();
    pane.overlay.remove_overlay(&other.body);
    let weak = Rc::downgrade(&other);
    drop(other);
    assert!(weak.upgrade().is_none());
    assert_eq!(controllers.n_items(), count);
    assert_eq!(pane.screen.focus(), Some(first));
    assert!(pane.bound() && !pane.closing.get());
    assert!(pane.screen.output().contains("focus-d"));
}
