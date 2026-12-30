// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::window::tests::{capture, respond, until};
use std::{env, fs};

fn command(ui: &Window, body: Value) -> Value {
    let reply = Rc::new(RefCell::new(None));
    let slot = reply.clone();
    assert!(ui.network_request(
        body,
        None,
        Box::new(move |_, event| {
            slot.replace(Some(event.clone()));
        })
    ));
    until("network reply", || reply.borrow().is_some());
    let event = reply.take().unwrap();
    assert_eq!(event["status"], "ok", "{}", event["code"]);
    event["data"].clone()
}

fn visible_message(widget: &gtk::Widget, message: &str) -> bool {
    if !widget.is_mapped() {
        return false;
    }
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        return label.text() == message;
    }
    let mut child = widget.first_child();
    while let Some(item) = child {
        if visible_message(&item, message) {
            return true;
        }
        child = item.next_sibling();
    }
    false
}

#[test]
#[ignore = "requires isolated Wayland, a bundled helper, a loopback SOCKS5 proxy and a disposable SSH account"]
fn deleting_the_network_of_the_last_session_keeps_the_result_visible() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let proxy = env::var("MOKE_TEST_PROXY_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let user = env::var("MOKE_TEST_USER").unwrap();
    let target = env::var("MOKE_TEST_TARGET").unwrap();
    let pin = fs::read_to_string(dir.join("fingerprint")).unwrap();
    let password = fs::read_to_string(dir.join("password")).unwrap();
    crate::fonts::register();
    adw::init().unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(false);
    let app = adw::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let ui = Window::open(&app, Some(dir.clone())).unwrap();
    until("local shell", || {
        ui.screen.focus().is_some() && !ui.screen.output().is_empty()
    });
    let local = ui.focus.get().view;
    let network = command(
        &ui,
        json!({"op":"networkSave","kind":"PROXY","name":"Office",
        "proxyType":"SOCKS5","proxyHost":std::net::Ipv4Addr::LOCALHOST.to_string(),
        "proxyPort":proxy,"username":""}),
    );
    let host = command(
        &ui,
        json!({"op":"saveHost","user":user,"address":target,
        "networkId":network["id"],"port":22,"auth":"password","tmux":false}),
    );
    ui.open_pane(Some(host));
    let c = &ui.controls;
    until("host key", || {
        c.question.get().is_some() && c.detail.is_visible()
    });
    assert!(c.detail.text().contains(pin.trim()));
    c.answer.emit_clicked();
    until("login", || {
        c.password.is_visible() && c.answer.is_sensitive()
    });
    c.password.set_text(&password);
    c.answer.emit_clicked();
    until("remote shell", || {
        ui.focus.get().view != local
            && ui.screen.context().is_some()
            && !ui.screen.output().is_empty()
    });
    ui.close(local);
    until("only the remote session", || ui.panes.borrow().len() == 1);
    ui.show_form();
    ui.show_networks(None);
    let panel = ui.networks.panel.borrow().clone().unwrap();
    until("network list", || panel.update.borrow().is_some());
    let row = command(&ui, json!({"op":"networkList"}))["items"][0].clone();
    assert_eq!(row["id"], network["id"]);
    panel.edit(row.clone());
    panel.confirm(&row, false);
    let alert = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    respond(&ui, &alert, "confirm");
    assert!(panel.writing.get());

    // Let the real deletion and eviction run. Deliver an uncertain receipt
    // after exit, even on a machine where the store answers first.
    let id = ui.sequence.get();
    let callback = ui.networks.replies.borrow_mut().remove(&id).unwrap();
    let deleted = Rc::new(Cell::new(false));
    let done = deleted.clone();
    ui.networks.replies.borrow_mut().insert(
        id,
        Box::new(move |_, reply| {
            assert_eq!(reply["status"], "ok");
            done.set(true);
        }),
    );
    until("last session evicted", || {
        ui.closing.get() || (deleted.get() && ui.panes.borrow().is_empty())
    });
    assert!(!ui.closing.get() && ui.window.is_visible() && panel.dialog.is_mapped());
    ui.networks.replies.borrow_mut().insert(id, callback);
    ui.receive(json!({"id":id,"status":"error","code":"unconfirmed"}));
    until("network result", || {
        visible_message(panel.toast.upcast_ref(), net("unconfirmed"))
    });
    capture(&ui, &dir, "last-network-result.png");
    ui.shutdown();
    until("shutdown", || ui.host.drained());
}
