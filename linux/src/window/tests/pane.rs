// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// Use a real shell so a focus indicator alone cannot pass the test.
pub(super) fn first_key(ui: &Rc<Window>) {
    let screen = &ui.pane().screen;
    let first = ui.pane().focus.get().view;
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
    ui.pane().open_find();
    until("find", || ui.pane().find.entry.focus_child().is_some());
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
    until("find closed", || !ui.pane().find.bar.is_visible());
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
        ui.pane().focus.get().view != first
            && screen.context().is_some()
            && !screen.output().trim().is_empty()
    });
    let second = ui.pane().focus.get().view;
    assert!(ui.select(first));
    until("original shell", || {
        screen.output().contains("focus-c") && screen.context().is_some()
    });
    check("d");
    independent(ui, second);
}

fn independent(ui: &Rc<Window>, second: u64) {
    let pane = &ui.pane();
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
    ui.upload_event(second, &json!({"state":"failed","title":"transfer"}));
    assert_eq!(ui.upload_state(second), "failed");
    assert!(ui.upload_state(first.view).is_null() && !pane.uploads.body.is_visible());
    ui.upload_event(second, &json!({"state":"closed"}));
    other.receive(
        second,
        "pasteConfirm",
        &json!({"token":7,"first":["one","two"]}),
    );
    assert!(other.pasting.borrow().is_some() && pane.pasting.borrow().is_none());
    assert!(pane.screen.is_sensitive() && !other.screen.is_sensitive());
    other.receive(second, "pasteConfirm", &json!({"token":7,"closed":true}));
    assert!(other.pasting.borrow().is_none());
    other.show_prompt(Some(&json!({"attempt":1,"ask":3,"kind":"password"})));
    other.login.password.set_text("discard");
    other.pause();
    assert_eq!(other.login.password.text(), "discard");
    other.bind(second);
    assert!(other.login.question.get().is_none() && other.login.password.text().is_empty());
    other.detach();
    other.find.bar.set_visible(true);
    other.login.question.set(Some((second, 1, 4)));
    other.stop();
    assert!(other.login.question.get().is_none() && !other.find.bar.is_visible());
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

/// Wait for key release at the window, including when the press moved focus.
fn navigate(ui: &Window, key: &str) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let released = Rc::new(Cell::new(false));
    let flag = released.clone();
    keys.connect_key_released(move |_, _, _, _| flag.set(true));
    ui.window.add_controller(keys.clone());
    send_key(key);
    until(key, || released.get());
    ui.window.remove_controller(&keys);
}

pub(super) fn arrows(ui: &Window, panel: &impl IsA<gtk::Widget>) {
    let panel = panel.upcast_ref::<gtk::Widget>();
    assert!(
        panel.focus_child().is_some(),
        "initial focus in {}",
        panel.type_()
    );
    for key in ["Left", "Left", "Up", "Down"] {
        navigate(ui, key);
        let focus = gtk::prelude::GtkWindowExt::focus(&ui.window).unwrap();
        assert!(
            focus.is_ancestor(panel),
            "{key} left {} for {}",
            panel.type_(),
            focus.type_()
        );
    }
}

pub(super) fn preview(
    ui: &Rc<Window>,
    layer: &gtk::ScrolledWindow,
    accept: &gtk::Button,
    cancel: &gtk::Button,
) {
    navigate(ui, "Tab");
    assert!(cancel.has_focus());
    navigate(ui, "Right");
    assert!(accept.has_focus());
    arrows(ui, layer);
    assert!(cancel.has_focus());
    assert!(gtk::test_accessible_has_property(
        layer,
        gtk::AccessibleProperty::Modal
    ));
    for relation in [
        gtk::AccessibleRelation::LabelledBy,
        gtk::AccessibleRelation::DescribedBy,
    ] {
        assert!(gtk::test_accessible_has_relation(layer, relation));
    }
}

pub(super) fn covered_controls(ui: &Rc<Window>) {
    let pane = &ui.pane();
    let view = pane.focus.get().view;
    pane.open_find();
    pane.hint.bar.set_visible(true);
    pane.hint.bar.set_sensitive(false);
    pane.uploads.body.set_visible(true);
    pane.receive(view, "pasteConfirm", &json!({"token":47,"first":["test"]}));
    assert!(pane.pasting.borrow().is_some());
    for widget in [
        pane.find.bar.upcast_ref::<gtk::Widget>(),
        pane.hint.bar.upcast_ref(),
        pane.uploads.body.upcast_ref(),
    ] {
        assert!(!widget.is_sensitive());
    }
    assert!(!pane.find.entry.grab_focus());
    let layer = pane.pasting.borrow().as_ref().unwrap().layer.clone();
    arrows(ui, &layer);
    send_key("Escape");
    until("dismiss preview above controls", || {
        pane.pasting.borrow().is_none()
    });
    assert!(pane.find.bar.is_sensitive() && pane.uploads.body.is_sensitive());
    assert!(!pane.hint.bar.is_sensitive());
    pane.hint.bar.set_sensitive(true);
    pane.hint.hide();
    pane.uploads.body.set_visible(false);
    pane.close_find(true);
    ui.confirm_close(view, "Test");
    let dialog = ui
        .window
        .visible_dialog()
        .and_downcast::<adw::AlertDialog>()
        .unwrap();
    assert_eq!(pane.screen.focus(), Some(pane.focus.get()));
    pane.receive(view, "pasteConfirm", &json!({"token":48,"first":["stale"]}));
    assert!(pane.pasting.borrow().is_none());
    respond(ui, &dialog, "cancel");
    until("modal closed", || {
        ui.window.visible_dialog().is_none() && pane.screen.context().is_some()
    });
}
