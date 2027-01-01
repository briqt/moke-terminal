// Copyright (C) 2026 郑州墨客智能科技有限公司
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

fn connected() -> (Rc<Window>, PathBuf, u64, Value) {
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
        ui.pane().screen.focus().is_some() && !ui.pane().screen.output().is_empty()
    });
    let local = ui.pane().focus.get().view;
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
    until("host key", || {
        ui.pane().login.question.get().is_some() && ui.pane().login.detail.is_visible()
    });
    assert!(ui.pane().login.detail.text().contains(pin.trim()));
    ui.pane().login.answer.emit_clicked();
    until("login", || {
        ui.pane().login.password.is_visible() && ui.pane().login.answer.is_sensitive()
    });
    ui.pane().login.password.set_text(&password);
    ui.pane().login.answer.emit_clicked();
    until("remote shell", || {
        ui.pane().focus.get().view != local
            && ui.pane().screen.context().is_some()
            && !ui.pane().screen.output().is_empty()
    });
    (ui, dir, local, network)
}

fn confirm_delete(ui: &Rc<Window>, network: &Value) -> Rc<Panel> {
    ui.show_hosts();
    ui.show_networks(None);
    let panel = ui.networks.panel.borrow().clone().unwrap();
    until("network list", || panel.update.borrow().is_some());
    let row = command(ui, json!({"op":"networkList"}))["items"][0].clone();
    assert_eq!(row["id"], network["id"]);
    panel.edit(row.clone());
    panel.confirm(&row, false);
    let alert = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    respond(ui, &alert, "confirm");
    panel
}

#[test]
#[ignore = "requires isolated Wayland, a bundled helper, a loopback SOCKS5 proxy and a disposable SSH account"]
fn deleting_the_network_of_the_last_session_keeps_the_result_visible() {
    let (ui, dir, local, network) = connected();
    ui.close(local);
    until("only the remote session", || ui.panes.borrow().len() == 1);
    let panel = confirm_delete(&ui, &network);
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

#[test]
#[ignore = "requires isolated Wayland, a bundled helper, SOCKS5, SSH with recorded input and a shared SFTP directory"]
fn deleting_a_network_during_upload_cleans_the_batch_before_disconnect() {
    let remote = PathBuf::from(env::var_os("MOKE_TEST_UPLOAD_DIR").unwrap());
    let input = PathBuf::from(env::var_os("MOKE_TEST_INPUT").unwrap());
    let (ui, dir, local, network) = connected();
    let focus = ui.pane().focus.get();
    let first = dir.join("first.txt");
    let second = dir.join("second.bin");
    fs::write(&first, b"sample").unwrap();
    fs::File::create(&second)
        .unwrap()
        .set_len(128 << 20)
        .unwrap();
    let before = || {
        let mut files: Vec<_> = fs::read_dir(&remote)
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .collect();
        files.sort();
        files
    };
    let original = before();
    assert!(fs::read(&input).unwrap().is_empty());
    command(
        &ui,
        json!({"op":"dropFiles","view":focus.view,"binding":focus.binding,
        "attempt":focus.attempt,"paths":[first,second]}),
    );
    until("upload confirmation", || {
        ui.upload_state(focus.view) == "asking"
    });
    ui.pane()
        .uploads
        .body
        .last_child()
        .unwrap()
        .last_child()
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap()
        .emit_clicked();
    let partial = || {
        remote
            .join("second.bin")
            .metadata()
            .is_ok_and(|m| m.len() > 0 && m.len() < 128 << 20)
    };
    until("second file in progress", || {
        ui.upload_state(focus.view) == "sending" && partial()
    });
    assert_eq!(fs::read(remote.join("first.txt")).unwrap(), b"sample");
    let panel = confirm_delete(&ui, &network);
    assert!(partial());
    until("network retired", || {
        !panel.writing.get() && !ui.panes.borrow().iter().any(|p| p.view == focus.view)
    });
    assert!(ui.panes.borrow().iter().any(|p| p.view == local));
    assert!(ui.upload_state(focus.view).is_null());
    assert!(
        fs::read(input).unwrap().is_empty(),
        "a path reached the terminal"
    );
    assert_eq!(
        before(),
        original,
        "files from the interrupted batch remain"
    );
    until("interruption visible", || {
        visible_message(panel.toast.upcast_ref(), net("uploadStopped"))
    });
    capture(&ui, &dir, "network-upload.png");
    ui.shutdown();
    until("shutdown", || ui.host.drained());
}
