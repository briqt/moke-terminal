// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Run inside an isolated Wayland session with a disposable loopback server.
mod pane;
mod pointer;
mod sidebar;

use super::*;
use std::{
    env, fs,
    path::Path,
    time::{Duration, Instant},
};

pub(super) fn until(step: &str, mut done: impl FnMut() -> bool) {
    let expired = Rc::new(Cell::new(false));
    let flag = expired.clone();
    let timeout = glib::timeout_add_local_once(Duration::from_secs(18), move || flag.set(true));
    let context = glib::MainContext::default();
    while !done() {
        assert!(!expired.get(), "Timed out during {step}");
        context.iteration(true);
    }
    timeout.remove();
}

fn find_widget<T: IsA<gtk::Widget>>(root: &gtk::Widget, wanted: &dyn Fn(&T) -> bool) -> Option<T> {
    if let Some(found) = root.downcast_ref::<T>().filter(|w| wanted(w)) {
        return Some(found.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(found) = find_widget(&widget, wanted) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

pub(super) fn labelled(root: &gtk::Widget, text: &str) -> Option<gtk::Label> {
    let own = root.downcast_ref::<gtk::Label>();
    if let Some(label) = own.filter(|label| label.text() == text) {
        return Some(label.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(label) = labelled(&widget, text) {
            return Some(label);
        }
        child = widget.next_sibling();
    }
    None
}

/// A line break adds nothing to it.
fn whole(label: &gtk::Label) -> bool {
    let shown = label.attributes().map(|a| a.to_str().to_string());
    shown.is_some_and(|a| a.contains("insert-hyphens false"))
}

pub(super) fn enter(ui: &Window, command: &str) {
    ui.pane()
        .screen
        .context()
        .unwrap()
        .emit_by_name::<()>("commit", &[&command]);
    ui.pane().handle_key(
        ui.pane().focus.get(),
        VtInput::Physical {
            key: "ENTER".into(),
            modifiers: 0,
        },
    );
}

pub(super) fn capture(ui: &Window, dir: &Path, name: &str) {
    capture_part(ui, &ui.window, dir, name);
}

fn capture_part(ui: &Window, part: &impl IsA<gtk::Widget>, dir: &Path, name: &str) {
    let paintable = gtk::WidgetPaintable::new(Some(part));
    let renderer = ui.window.renderer().unwrap();
    let (w, h) = (part.width(), part.height());
    let mut node = None;
    let drawn = Rc::new(Cell::new(false));
    let flag = drawn.clone();
    let clock = ui.window.frame_clock().unwrap();
    let handler = clock.connect_after_paint(move |_| flag.set(true));
    ui.window.queue_draw();
    until("paint", || drawn.get());
    clock.disconnect(handler);
    until("snapshot", || {
        let picture = gtk::Snapshot::new();
        paintable.snapshot(&picture, w as f64, h as f64);
        node = picture.to_node();
        node.is_some()
    });
    renderer
        .render_texture(node.unwrap(), None)
        .save_to_png(dir.join(name))
        .unwrap();
}

fn capture_menu(ui: &Window, menu: context::Menu, dir: &Path, name: &str) {
    let popup = menu.popover();
    popup.set_parent(&ui.toast);
    // A point near the top leaves room for the complete menu. Anchoring to
    // the entire window gives the compositor no space on either side.
    popup.set_pointing_to(Some(&gdk::Rectangle::new(ui.toast.width() / 2, 16, 1, 1)));
    popup.set_position(gtk::PositionType::Bottom);
    popup.popup();
    until("menu visible", || {
        popup.is_mapped() && popup.width() > 1 && popup.height() > 1
    });
    capture_part(ui, &popup, dir, name);
    popup.popdown();
    popup.unparent();
}

#[test]
#[ignore = "requires a disposable account, compositor and SSH server"]
fn desktop_session() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let user = env::var("MOKE_TEST_USER").unwrap();
    let secret = fs::read_to_string(dir.join("password")).unwrap();
    let fingerprint = fs::read_to_string(dir.join("fingerprint")).unwrap();
    let port = env::var("MOKE_TEST_PORT").unwrap().parse::<u16>().unwrap();
    crate::fonts::register();
    adw::init().unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(false);
    let app = adw::Application::builder()
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gtk::gio::Cancellable::NONE).unwrap();
    let ssh = dir.join(".ssh");
    fs::create_dir(&ssh).unwrap();
    let config = ssh.join("config");
    fs::write(
        &config,
        "Host sample\n  IdentityFile none\nHost via\n  ProxyJump sample\nHost far\n  ProxyJump via\n",
    )
    .unwrap();
    let ui = Window::open(&app, Some(dir.clone())).unwrap();
    let screen = &ui.pane().screen;
    until("login shell", || screen.focus().is_some());
    until("local prompt", || !screen.output().trim().is_empty());
    until("keyboard focus", || screen.context().is_some());
    let local = ui.pane().focus.get();
    clipboard_sources(&ui);
    selection_and_search(&ui, &dir);
    paste_preview(&ui, &dir);
    hint_geometry(&ui, &dir);
    exit_during_close_check(&ui);
    settings_and_directory(&ui, &dir);
    let old = screen.context().unwrap();
    screen.preedit("zhong");
    assert!(screen.composing());
    enter(
        &ui,
        r#"printf '%s\n' "$$" >local.pid; printf '%s %s\n' '中文' '可用'; stty size"#,
    );
    until("Chinese text", || screen.output().contains("中文 可用"));
    let pid = fs::read_to_string(dir.join("local.pid"))
        .unwrap()
        .trim()
        .parse::<u32>()
        .unwrap();
    assert!(Path::new(&format!("/proc/{pid}")).exists());
    capture(&ui, &dir, "shell.png");
    let menu = ui
        .pane()
        .terminal_menu(ui.pane().focus.get(), (0., 0.), &Value::Null);
    assert!(menu.actions.is_action_enabled("duplicate") && menu.actions.is_action_enabled("close"));
    capture_menu(&ui, menu, &dir, "terminal-menu.png");
    screen.preedit("never sent");
    ui.show_hosts();
    assert!(!screen.composing());
    let c = &ui.controls;
    until("host list", || {
        c.hosts.add.is_sensitive() && c.hosts.shells_loaded.get()
    });
    fn labels(root: &gtk::Widget, out: &mut Vec<String>) {
        if let Some(l) = root.downcast_ref::<gtk::Label>() {
            out.push(l.text().to_string());
        }
        let mut child = root.first_child();
        while let Some(w) = child {
            labels(&w, out);
            child = w.next_sibling();
        }
    }
    let card_texts = || {
        let mut out = Vec::new();
        labels(c.hosts.sections.upcast_ref(), &mut out);
        out
    };
    let texts = card_texts();
    assert!(texts.iter().any(|t| t == tr("Local", "本机")), "{texts:?}");
    assert!(
        texts.iter().any(|t| t.contains("sample")),
        "missing sample card: {texts:?}"
    );
    assert!(
        texts.iter().any(|t| t == "via")
            && texts
                .iter()
                .any(|t| t.contains(tr("Via", "经")) && t.contains("sample")),
        "missing via card: {texts:?}"
    );
    // Only ssh goes over two of them.
    assert!(
        texts.iter().any(|t| t == "far")
            && texts
                .iter()
                .any(|t| t.contains(message("config.JumpChain"))),
        "missing blocked jump chain card: {texts:?}"
    );
    fs::write(
        ssh.join("replacement"),
        format!(
            "Host changed\n  HostName localhost\n  Port {port}\n  User {user}\n  IdentityFile none\n"
        ),
    )
    .unwrap();
    fs::rename(ssh.join("replacement"), &config).unwrap();
    until("configuration replacement", || {
        c.configured.borrow().iter().any(|h| h["name"] == "changed")
    });
    c.hosts.add.emit_clicked();
    assert!(c.hosts.editing_page());
    c.address
        .set_text(&std::net::Ipv4Addr::LOCALHOST.to_string());
    c.user.set_text(&user);
    c.port.set_text(&port.to_string());
    assert_eq!(c.user.text(), user.as_str());
    c.connect.emit_clicked();
    until("fingerprint", || {
        ui.pane().login.question.get().is_some() && ui.pane().login.detail.is_visible()
    });
    assert!(ui.pane().login.detail.text().contains(fingerprint.trim()));
    assert!(whole(&ui.pane().login.detail));
    assert!(ui.pane().login.cancel_login.has_focus());
    assert!(!ui.pane().login.answer.has_css_class("suggested-action"));
    capture(&ui, &dir, "fingerprint.png");
    let pane = ui.pane();
    assert_eq!(
        pane.login.title.text(),
        tr("Verify host fingerprint", "核实主机指纹")
    );
    let address = format!("{user}@{} · {port}", std::net::Ipv4Addr::LOCALHOST);
    assert!(pane.login.detail.text().starts_with(&address));
    let layout = pane.login.detail.layout();
    assert_eq!(
        layout.index_to_pos(0).y(),
        layout.index_to_pos(address.len() as i32 - 1).y()
    );
    let pending = ui.pane().login.question.get();
    ui.show_hosts();
    until("hosts above login", || {
        c.hosts.back.is_mapped() && c.hosts.filter.focus_child().is_some()
    });
    send_key("Escape");
    until("return to verification", || {
        !c.form.is_visible() && ui.pane().login.ask.is_mapped()
    });
    assert_eq!(ui.pane().login.question.get(), pending);
    assert!(!c.hosts.back.is_visible());
    pane::arrows(&ui, &ui.pane().login.ask);
    ui.pane().login.answer.emit_clicked();
    until("password", || {
        ui.pane().login.password.is_visible() && ui.pane().login.answer.is_sensitive()
    });
    assert!(ui.pane().login.answer.has_css_class("suggested-action"));
    assert_eq!(ui.pane().login.title.text(), address);
    assert!(!ui.pane().login.detail.is_visible());
    cancel_login(&ui);
    ui.show_hosts();
    until("saved host", || {
        c.hosts.add.is_sensitive() && !c.cards.borrow().is_empty()
    });
    let saved = c.cards.borrow()[0].clone();
    ui.open_editor(Some(saved));
    c.name.set_text("Test");
    c.save.emit_clicked();
    until("host revision", || {
        !c.hosts.editing_page()
            && c.cards
                .borrow()
                .first()
                .is_some_and(|h| h["name"] == "Test")
    });
    capture(&ui, &dir, "hosts.png");
    let card = c.cards.borrow()[0].clone();
    let menu = ui.host_card_menu(&card);
    assert!(
        menu.actions.is_action_enabled("duplicate-host")
            && menu.actions.is_action_enabled("copy-command")
    );
    capture_menu(&ui, menu, &dir, "host-menu.png");
    ui.open_editor(None);
    key_actions(&ui, &dir);
    ui.show_browse_page();
    let reference = c.cards.borrow()[0].clone();
    ui.open_pane(Some(reference));
    until("password after cancel", || {
        ui.pane().login.password.is_visible() && ui.pane().login.answer.is_sensitive()
    });
    pane::arrows(&ui, &ui.pane().login.ask);
    ui.pane().login.password.set_text(&secret);
    ui.pane().login.answer.emit_clicked();
    assert!(ui.pane().login.password.text().is_empty());
    until("SSH prompt", || {
        screen.context().is_some() && !screen.output().trim().is_empty()
    });
    let remote = ui.pane().focus.get();
    assert_ne!(remote.view, local.view);
    old.emit_by_name::<()>("commit", &[&"stale"]);
    enter(&ui, r#"printf '%s %s\n' 'SSH' '已连接'"#);
    until("SSH output", || screen.output().contains("SSH 已连接"));
    assert!(!screen.output().contains("stale"));
    remote_clipboard(&ui, &dir);
    capture(&ui, &dir, "ssh.png");
    let dimensions = || (screen.width(), screen.height(), ui.pane().size.get());
    let connected = dimensions();
    enter(&ui, "exit");
    until("disconnected", || ui.pane().hint.action.is_visible());
    capture(&ui, &dir, "disconnected.png");
    assert_eq!(dimensions(), connected);
    ui.pane().hint.action.grab_focus();
    ui.pane().hint.action.emit_clicked();
    // A question of the server can be next, and that is answered in the terminal.
    assert!(screen.has_focus());
    until("new login attempt", || {
        ui.pane().login.password.is_visible() && ui.pane().login.answer.is_sensitive()
    });
    assert_eq!(remote.view, ui.pane().focus.get().view);
    assert_ne!(remote.attempt, ui.pane().focus.get().attempt);
    ui.pane().login.password.set_text(&secret);
    ui.pane().login.answer.emit_clicked();
    until("reconnected", || screen.context().is_some());
    enter(&ui, r#"printf '%s %s\n' 'SSH' 'reconnected'"#);
    until("new remote shell", || {
        screen.output().contains("SSH reconnected")
    });
    screen.preedit("still composing");
    let other = screen.context().unwrap();
    ui.cycle(false);
    until("return", || {
        screen.context().is_some() && screen.output().contains("中文 可用")
    });
    assert!(!screen.composing());
    assert_eq!(ui.pane().focus.get().view, local.view);
    assert!(ui.pane().focus.get().binding > remote.binding);
    other.emit_by_name::<()>("commit", &[&"stale"]);
    enter(
        &ui,
        r#"printf '%s %s\n' '会话' '继续'; test "$$" = "$(cat local.pid)" && printf '%s %s\n' 'same' 'shell'"#,
    );
    until("same shell", || screen.output().contains("same shell"));
    assert!(!screen.output().contains("stale"));
    capture(&ui, &dir, "return.png");
    background_trust_notice(&ui, &dir, remote.view);
    question_in_the_terminal(&ui, &secret);
    // Crossing the sidebar threshold must not unmap the input client.
    let input = screen.context().unwrap();
    let unmapped = Rc::new(Cell::new(false));
    let flag = unmapped.clone();
    let handler = screen.connect_unmap(move |_| flag.set(true));
    let (width, height) = (ui.window.width(), ui.window.height());
    ui.window.set_default_size(700, 500);
    until("narrow window", || {
        ui.split.is_collapsed() && screen.width() == ui.split.width() && screen.fitted()
    });
    capture(&ui, &dir, "narrow-session.png");
    assert_eq!(screen.context().as_ref(), Some(&input));
    ui.window.set_default_size(width, height);
    until("wide window", || {
        !ui.split.is_collapsed() && screen.width() < ui.split.width() && screen.fitted()
    });
    assert_eq!(screen.context().as_ref(), Some(&input));
    screen.disconnect(handler);
    assert!(!unmapped.get());
    if env::var_os("MOKE_TEST_PAINT").is_some() {
        measure(&ui);
    }
    ui.pane().login.password.set_text("unsubmitted");
    ui.window.close();
    until("close confirmation", || {
        ui.window.visible_dialog().is_some()
    });
    let dialog = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    assert_eq!(dialog.close_response(), "cancel");
    respond(&ui, &dialog, "close");
    assert!(ui.closing.get());
    assert!(ui.pane().login.password.text().is_empty());
    until("stopped", || ui.host.drained());
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
}

fn key_actions(ui: &Rc<Window>, dir: &Path) {
    let keys = &ui.controls.keys;
    keys.auth.set_selected(1);
    until("private key list", || keys.pending.get().is_none());
    let command = json!({"op":"saveKey","name":"Session","method":"ed25519"});
    let request = ui
        .secret_command(command, &[("passphrase", ""), ("pem", "")])
        .unwrap();
    keys.pending.set(Some((request, keys::Action::Add)));
    until("generate key", || keys.pending.get().is_none());
    assert_eq!(keys.records.borrow().len(), 1);
    keys.copy.emit_clicked();
    let copied = Rc::new(RefCell::new(None));
    ui.pane().screen.clipboard().read_text_async(
        gio::Cancellable::NONE,
        glib::clone!(
            #[strong]
            copied,
            move |v| {
                copied.replace(v.unwrap());
            }
        ),
    );
    until("copied public key", || copied.borrow().is_some());
    assert!(
        copied
            .borrow()
            .as_ref()
            .unwrap()
            .starts_with("ssh-ed25519 ")
    );
    let cards = ui.controls.cards.borrow().clone();
    keys.jump.set_selected(1);
    let mut args = json!({});
    keys.apply(&mut args, false).unwrap();
    assert_eq!(args["jumpRevision"], cards[0]["revision"]);
    assert_eq!(args["keyId"], keys.records.borrow()[0]["id"]);
    capture(ui, dir, "keys.png");
    keys.jump.set_selected(0);
    key_from_a_copied_file(ui, dir);
    keys.remove.emit_clicked();
    until("key removal preview", || {
        keys.pending.get().is_none() && ui.window.visible_dialog().is_some()
    });
    let dialog = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    reachable(ui, &dialog);
    capture(ui, dir, "delete-key.png");
    respond(ui, &dialog, "delete");
    until("delete unused key", || {
        keys.pending.get().is_none()
            && keys.records.borrow().is_empty()
            && ui.window.visible_dialog().is_none()
    });
    keys.auth.set_selected(2);
    keys.apply(&mut args, false).unwrap();
    assert_eq!(args["auth"], "agent");
    keys.auth.set_selected(0);
}

/// Nothing of a file that was copied is a key, not even its name.
fn key_from_a_copied_file(ui: &Rc<Window>, dir: &Path) {
    let files = gdk::FileList::from_array(&[gio::File::for_path("/tmp/id_ed25519")]);
    let copied = gdk::ContentProvider::for_value(&files.to_value());
    ui.pane()
        .screen
        .clipboard()
        .set_content(Some(&copied))
        .unwrap();
    ui.controls.keys.add.emit_clicked();
    until("new key", || ui.window.visible_dialog().is_some());
    let dialog = ui.window.visible_dialog().unwrap();
    let dialog = dialog.downcast::<adw::AlertDialog>().unwrap();
    let content = dialog.extra_child().unwrap();
    let source = find_widget::<adw::ComboRow>(&content, &|_| true).unwrap();
    source.set_selected(1);
    let label = tr("Paste private key", "粘贴私钥");
    let paste = |b: &gtk::Button| b.label().is_some_and(|text| text == label);
    let paste = find_widget::<gtk::Button>(&content, &paste).unwrap();
    paste.emit_clicked();
    assert!(!dialog.body().is_empty());
    dialog.set_default_response(Some("save"));
    reachable(ui, &dialog);
    capture(ui, dir, "copied-file.png");
    source.set_selected(0);
    assert!(dialog.body().is_empty());
    respond(ui, &dialog, "cancel");
    until("no new key", || ui.window.visible_dialog().is_none());
}

fn selection_and_search(ui: &Rc<Window>, dir: &Path) {
    use moke_desktop::unix::host::PointerAction::{Down, Move, Smooth, Up};
    let screen = &ui.pane().screen;
    enter(ui, r#"printf '\033[2J\033[H%s%s\n' 选择 文本"#);
    until("text for selection", || {
        screen.output().contains("选择文本")
    });
    capture(ui, dir, "selection-before.png");
    let point = |action, col: i32| {
        ui.pane().point(
            action,
            (
                (PAD + col * screen.grid().width + 1).into(),
                (PAD + 2).into(),
            ),
            1,
            1,
            gdk::ModifierType::empty(),
            0,
        )
    };
    let primary = screen.primary_clipboard();
    let regular = screen.clipboard();
    regular.set_text("retain");
    let previous = primary.content();
    point(Down, 0);
    point(Move, 7);
    point(Up, 7);
    until("selection offered", || {
        screen.selection().is_some() && primary.content() != previous
    });
    let read = |board: &gdk::Clipboard| {
        let copied = Rc::new(RefCell::new(None));
        board.read_text_async(
            gio::Cancellable::NONE,
            glib::clone!(
                #[strong]
                copied,
                move |data| {
                    copied.replace(data.unwrap());
                }
            ),
        );
        until("clipboard contents", || copied.borrow().is_some());
        copied.take().unwrap()
    };
    assert_eq!(read(&primary), "选择文本");
    assert_eq!(read(&regular), "retain");
    capture(ui, dir, "selection.png");
    ui.pane().copy(false);
    until("copy receipt", || screen.selection().is_none());
    assert_eq!(read(&regular), "选择文本");
    ui.pane().open_find();
    ui.pane().find.entry.set_text("选择文本");
    until("match", || ui.pane().find.count.text() == "1/1");
    capture(ui, dir, "find.png");
    ui.pane().close_find(true);
    until("focus after search", || screen.context().is_some());
    enter(
        ui,
        r#"for i in {1..60}; do echo line$i; done; printf '%s %s\n' history ready"#,
    );
    until("scrollback", || screen.output().contains("history ready"));
    capture(ui, dir, "bottom.png");
    ui.pane()
        .point(Smooth, (20., 20.), 0, 0, gdk::ModifierType::empty(), 60);
    until("fractional row", || screen.crop() > 0.);
    ui.pane()
        .point(Smooth, (20., 20.), 0, 0, gdk::ModifierType::empty(), -60);
    until("bottom", || screen.crop() == 0.);
}

fn clipboard_sources(ui: &Rc<Window>) {
    let screen = &ui.pane().screen;
    let f = ui.pane().focus.get();
    until("displayed shell", || {
        screen.fitted() && screen.presented().is_some()
    });
    let settings = screen.settings();
    let enabled = settings.is_gtk_enable_primary_paste();
    let primary = screen.primary_clipboard();
    let standard = screen.clipboard();
    standard.set_content(gdk::ContentProvider::NONE).unwrap();
    screen.paste(None);
    until("empty clipboard", || !screen.reading_clipboard());
    assert!(ui.messages.borrow().is_empty());
    primary.set_text("primary");
    standard.set_text("regular");
    let serial = screen.presented().unwrap();
    let middle = json!({"view":f.view,"event":"primaryPaste","value":{"attempt":f.attempt,
         "binding":f.binding,"question":f.question,"serial":serial}});
    settings.set_gtk_enable_primary_paste(false);
    screen.preedit("pending");
    ui.receive(middle.clone());
    assert!(screen.composing());
    settings.set_gtk_enable_primary_paste(true);
    let mut other = middle.clone();
    other["value"]["binding"] = (f.binding + 1).into();
    ui.receive(other);
    assert!(screen.composing());
    ui.receive(middle);
    assert!(!screen.composing());
    until("primary", || screen.output().contains("primary"));
    screen.paste(None);
    until("clipboard", || screen.output().contains("primaryregular"));
    ui.pane().handle_key(
        f,
        VtInput::Character {
            scalar: 'u' as u32,
            physical: true,
            modifiers: 4,
        },
    );
    until("discard pasted text", || {
        !screen.output().contains("primaryregular")
    });
    settings.set_gtk_enable_primary_paste(enabled);
}

// A focusable preview can receive focus before the dialog opens.
// Wait until the requested button is an actual hit target in the window.
pub(super) fn respond(ui: &Window, dialog: &adw::AlertDialog, action: &str) {
    if dialog.response_appearance(action) == adw::ResponseAppearance::Destructive {
        assert_eq!(dialog.default_response().as_deref(), Some("cancel"));
    }
    dialog.set_default_response(Some(action));
    reachable(ui, dialog).emit_clicked();
}

/// Its default button, once it is where the user can press it.
fn reachable(ui: &Window, dialog: &adw::AlertDialog) -> gtk::Button {
    let button = dialog
        .default_widget()
        .unwrap()
        .downcast::<gtk::Button>()
        .unwrap();
    wait_button(ui, &button);
    button
}

pub(super) fn wait_button(ui: &Window, button: &gtk::Button) {
    until("dialog button", || {
        let Some(rect) = button.compute_bounds(&ui.window) else {
            return false;
        };
        let x = rect.x() + rect.width() / 2.;
        let y = rect.y() + rect.height() / 2.;
        ui.window
            .pick(x.into(), y.into(), gtk::PickFlags::DEFAULT)
            .is_some_and(|hit| hit == *button || hit.is_ancestor(button))
    });
}

fn paste_preview(ui: &Rc<Window>, dir: &Path) {
    enter(
        ui,
        r#"bind 'set enable-bracketed-paste off'; printf '%s %s\n' ready now"#,
    );
    until("unbracketed prompt", || {
        ui.pane().screen.output().contains("ready now")
    });
    let size = ui.pane().size.get();
    ui.pane()
        .text(ui.pane().focus.get(), "echo first\r\necho 中文\n", true);
    until("paste preview", || ui.pane().pasting.borrow().is_some());
    assert!(
        ui.window.visible_dialog().is_none(),
        "paste belongs to its pane"
    );
    let asked = || ui.pane().pasting.borrow().as_ref().map(|q| q.layer.clone());
    let layer = asked().unwrap();
    let accept = ui.pane().pasting.borrow().as_ref().unwrap().accept.clone();
    let cancel = find_widget::<gtk::Button>(layer.upcast_ref(), &|b| {
        b.label().as_deref() == Some(tr("Cancel", "取消"))
    })
    .unwrap();
    until("pane question", || accept.has_focus() && accept.width() > 0);
    assert!(layer.is_ancestor(&ui.pane().body));
    assert_eq!(layer.accessible_role(), gtk::AccessibleRole::AlertDialog);
    assert!(
        find_widget::<gtk::Label>(layer.upcast_ref(), &|label| label.text()
            == "echo first\necho 中文")
        .is_some()
    );
    assert_eq!(ui.pane().size.get(), size);
    let panel = layer.compute_bounds(&ui.pane().screen).unwrap();
    assert_eq!((panel.x(), panel.y()), (0., 0.));
    assert_eq!(
        (panel.width(), panel.height()),
        (
            ui.pane().screen.width() as f32,
            ui.pane().screen.height() as f32
        )
    );
    capture(ui, dir, "paste.png");
    pane::preview(ui, &layer, &accept, &cancel);
    send_key("Return");
    until("paste dismissed", || asked().is_none());
    until("paste focus restored", || {
        ui.pane().screen.context().is_some()
    });
    assert_eq!(ui.pane().size.get(), size);
    // The host takes a question back when something is typed past it, and asks about the last one.
    let paste = || {
        ui.pane()
            .text(ui.pane().focus.get(), "echo first\necho second\n", true)
    };
    paste();
    until("asked", || asked().is_some());
    let first = asked().unwrap();
    let stale = ui.pane().pasting.borrow().as_ref().unwrap().accept.clone();
    paste();
    until("asked about the last one", || {
        asked().is_some_and(|dialog| dialog != first)
    });
    stale.emit_clicked();
    assert!(asked().is_some());
    let past = VtInput::Physical {
        key: "ENTER".into(),
        modifiers: 0,
    };
    ui.pane().handle_key(ui.pane().focus.get(), past);
    until("no question", || asked().is_none());
    until("focus restored again", || {
        ui.pane().screen.context().is_some()
    });
    assert!(ui.pane().pasting.borrow().is_none());
    assert!(!ui.pane().screen.output().contains("second"));
    paste();
    until("another preview", || asked().is_some());
    pane::arrows(ui, &asked().unwrap());
    send_key("Escape");
    until("cancel restores input", || {
        asked().is_none() && ui.pane().screen.context().is_some()
    });
    ui.pane().text(
        ui.pane().focus.get(),
        "printf 'accepted-%s\\n' paste\n",
        true,
    );
    until("ready to confirm", || asked().is_some());
    send_key("Return");
    until("accepted text", || {
        ui.pane().screen.output().contains("accepted-paste")
    });
    assert!(!ui.pane().screen.output().contains("second"));
    assert!(asked().is_none() && ui.pane().screen.has_focus());

    // Hold the clipboard reply until after the next command. The paste must not ask any more.
    let focus = ui.pane().focus.get();
    let ticket = ui.pane().start_read(focus).unwrap();
    ui.confirm_close(focus.view, "Test");
    let dialog = ui.window.visible_dialog();
    let dialog = dialog.and_downcast::<adw::AlertDialog>().unwrap();
    respond(ui, &dialog, "cancel");
    until("close cancelled", || {
        ui.window.visible_dialog().is_none() && ui.pane().screen.context().is_some()
    });
    enter(ui, "printf 'resumed-%s\\n' typing");
    let late = content::Offer::Text("echo second\necho third\n".into());
    ui.host.finish_read(ticket, late.data());
    until("typing after the close was cancelled", || {
        ui.pane().screen.output().contains("resumed-typing")
    });
    assert!(asked().is_none() && !ui.pane().screen.output().contains("second"));
}

fn send_key(key: &str) {
    assert!(
        std::process::Command::new("wtype")
            .args(["-k", key])
            .status()
            .unwrap()
            .success()
    );
}

fn exit_during_close_check(ui: &Rc<Window>) {
    let original = ui.pane().focus.get().view;
    ui.open_pane(None);
    until("second shell", || {
        ui.pane().screen.context().is_some() && !ui.pane().screen.output().trim().is_empty()
    });
    let view = ui.pane().focus.get().view;
    assert_ne!(view, original);
    // Submit both commands in the same UI turn. The exit necessarily precedes
    // the foreground result, even if the worker completes both immediately.
    ui.close(view);
    ui.request_close(view);
    until("foreground after exit", || {
        ui.checking.get().is_none()
            && ui.retired.borrow().is_empty()
            && ui.panes.borrow().len() == 1
    });
    assert_eq!(ui.pane().focus.get().view, original);
    assert!(!ui.confirming.get());
    assert!(ui.window.is_sensitive());
    until("restored focus", || ui.pane().screen.context().is_some());
}

fn cancel_login(ui: &Rc<Window>) {
    let view = ui.pane().focus.get().view;
    ui.pane().login.password.set_text("not submitted");
    assert!(
        std::process::Command::new("wtype")
            .args(["-k", "Escape"])
            .status()
            .unwrap()
            .success()
    );
    until("Escape clears the password", || {
        ui.pane().login.password.text().is_empty()
    });
    until("cancelled login", || {
        ui.pane().focus.get().view != view && ui.pane().screen.context().is_some()
    });
}

fn measure(ui: &Window) {
    let grid = ui.pane().screen.grid();
    let (w, h) = (grid.width * 200 + PAD * 2, grid.height * 60 + PAD * 2);
    let size = grid.size(w, h, 1);
    let renderer = ui.window.renderer().unwrap();
    let mut vt = moke_vt::Terminal::new(size, 60).unwrap();
    let mut pixels = vec![0; (w * h * 4) as usize];
    for runs in [false, true] {
        let mut nodes = Vec::new();
        let mut total = Vec::new();
        for i in 0..65 {
            let mut contents = String::from("\x1b[H\x1b[?25l");
            for n in 0..12000 {
                contents.push((b'!' + ((n + i) % 90) as u8) as char);
            }
            vt.feed(contents.as_bytes()).unwrap();
            let frame = vt.read_rows(vt.version(), 0, 60).unwrap();
            let start = Instant::now();
            let snap = gtk::Snapshot::new();
            grid.draw(&snap, &frame, (w, h), "", runs, (&[], 0., false, true));
            let node = snap.to_node().unwrap();
            let build = start.elapsed();
            let texture = renderer.render_texture(&node, None);
            texture.download(&mut pixels, w as usize * 4);
            if i >= 5 {
                nodes.push(build);
                total.push(start.elapsed());
            }
        }
        for (kind, mut samples) in [("nodes", nodes), ("readback", total)] {
            samples.sort();
            println!(
                "{} {w}x{h} runs={runs} {kind} n=60 median={:?} p95={:?}",
                renderer.type_(),
                samples[29],
                samples[56]
            );
        }
    }
}

// Hold the encoder after the worker has captured the original session and
// insertion point. The terminal remains usable while the image is prepared.
fn hold_picture(ui: &Window, path: &Path) -> impl FnOnce() + use<> {
    let png = fs::read(path).unwrap();
    let f = ui.pane().focus.get();
    let (send, wait) = std::sync::mpsc::channel();
    let status = ui.host.picture(f, move || {
        wait.recv_timeout(Duration::from_secs(60))
            .map_err(|_| "cancelled")?;
        Ok(png)
    });
    assert_eq!(status, protocol::OK);
    until("picture reserved", || ui.upload_state(f.view) == "reading");
    move || send.send(()).unwrap()
}

#[test]
#[ignore = "requires an isolated compositor and a disposable SSH account with tmux"]
fn multiplex_session() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let secret = fs::read_to_string(dir.join("password")).unwrap();
    let fingerprint = fs::read_to_string(dir.join("fingerprint")).unwrap();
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
    until("local shell", || ui.pane().screen.context().is_some());
    let local = ui.pane().focus.get().view;
    ui.show_hosts();
    let c = &ui.controls;
    let r = &c.remote;
    until("host form", || c.hosts.add.is_sensitive());
    c.hosts.add.emit_clicked();
    c.address
        .set_text(&std::net::Ipv4Addr::LOCALHOST.to_string());
    c.user.set_text(&env::var("MOKE_TEST_USER").unwrap());
    c.port.set_text(&env::var("MOKE_TEST_PORT").unwrap());
    r.enable.set_active(true);
    c.connect.emit_clicked();
    until("fingerprint", || {
        ui.pane().login.question.get().is_some() && ui.pane().login.detail.is_visible()
    });
    assert!(ui.pane().login.detail.text().contains(fingerprint.trim()));
    ui.pane().login.answer.emit_clicked();
    let covered = Cell::new(false);
    let login = || {
        if ui.pane().login.question.get().is_some()
            && ui.pane().login.password.is_visible()
            && ui.pane().login.answer.is_sensitive()
        {
            // It can be asked for in the place of a terminal that goes on.
            let view = ui.pane().focus.get().view;
            let running = |p: &Pane| p.view == view && p.session["stage"] == "ready";
            if ui.panes.borrow().iter().any(running) {
                assert!(!ui.pane().has_picture());
                covered.set(true);
            }
            ui.pane().login.password.set_text(&secret);
            ui.pane().login.answer.emit_clicked();
        }
    };
    let state = || {
        ui.panes
            .borrow()
            .iter()
            .find(|p| p.view == ui.pane().focus.get().view)
            .unwrap()
            .session
            .clone()
    };
    let known = || {
        login();
        let s = state();
        s["remoteList"]["state"] == "known" && s["remoteList"]["busy"] == false
    };
    until("empty remote list", || {
        known() && ui.pane().remote.panel.is_visible()
    });
    let s = state();
    assert_eq!(s["remoteList"]["items"].as_array().unwrap().len(), 0);
    let host = s["host"].clone();
    // The list beside the last line of the host, or that in the place of the terminal.
    let list = || match &*r.others.borrow() {
        Some(others) => others.browser.list.clone(),
        None => ui.pane().remote.browser.list.clone(),
    };
    let beside = || {
        let mut lines = (0..).map_while(|i| ui.list.row_at_index(i));
        let line = lines.find(|row| row.has_css_class("others")).unwrap();
        ui.list.emit_by_name::<()>("row-activated", &[&line]);
        assert!(r.others.borrow().is_some());
    };
    let line = |title: &str| {
        let list = list();
        let rows = (0..).map_while(|i| list.row_at_index(i));
        let mut rows = rows.filter_map(|row| row.downcast::<adw::ActionRow>().ok());
        rows.find(|row| row.title() == title)
    };
    let activate = |title: &str| line(title).unwrap().emit_by_name::<()>("activated", &[]);
    let apply = |name: &str| {
        until("session name", || ui.window.visible_dialog().is_some());
        let dialog = ui
            .window
            .visible_dialog()
            .unwrap()
            .downcast::<adw::AlertDialog>()
            .unwrap();
        dialog
            .extra_child()
            .unwrap()
            .downcast::<gtk::Entry>()
            .unwrap()
            .set_text(name);
        respond(&ui, &dialog, "apply");
    };
    // There is none yet, so it asks for nothing but a name, with one to begin with.
    let first = ui.pane().remote.browser.list.row_at_index(0).unwrap();
    let first = first.downcast::<adw::EntryRow>().unwrap();
    assert_eq!(
        first.text(),
        s["remoteList"]["defaultName"].as_str().unwrap()
    );
    until("ready for a name", || first.focus_child().is_some());
    capture(&ui, &dir, "remote-first.png");
    pane::arrows(&ui, &ui.pane().remote.panel);
    first.set_text("work");
    first.emit_by_name::<()>("entry-activated", &[]);
    until("attached shell", || {
        login();
        ui.pane().screen.context().is_some() && state()["destination"] == "remote"
    });
    enter(
        &ui,
        "export SAMPLE=retained; printf '%s %s\\n' session started",
    );
    until("remote output", || {
        ui.pane().screen.output().contains("session started")
    });
    beside();
    until("verified session", || {
        known()
            && ui.pane().has_picture()
            && state()["remoteList"]["items"][0]["canManage"] == true
            && state()["remoteList"]["ownToken"] == state()["remoteList"]["items"][0]["token"]
    });
    let generation = state()["remoteList"]["generation"].clone();
    activate(tr("Refresh", "刷新"));
    until("refreshed session list", || {
        known() && state()["remoteList"]["generation"] != generation
    });
    capture(&ui, &dir, "remote-section.png");
    let body = r.others.borrow().as_ref().unwrap().browser.body.clone();
    capture_part(&ui, &body, &dir, "remote-list.png");
    let row = line("work").unwrap();
    fn edit(widget: &gtk::Widget) -> Option<gtk::Button> {
        if let Some(b) = widget.downcast_ref::<gtk::Button>() {
            return Some(b.clone());
        }
        let mut child = widget.first_child();
        while let Some(w) = child {
            if let Some(b) = edit(&w) {
                return Some(b);
            }
            child = w.next_sibling();
        }
        None
    }
    let generation = state()["remoteList"]["generation"].clone();
    edit(row.upcast_ref()).unwrap().emit_clicked();
    until("rename dialog", || ui.window.visible_dialog().is_some());
    // The list changes while the name is typed, so it is not sent.
    let focus = ui.pane().focus.get();
    ui.request(json!({"op":"remoteRefresh","view":focus.view,"attempt":focus.attempt}));
    until("list read again", || {
        known() && state()["remoteList"]["generation"] != generation
    });
    apply("renamed");
    let asked = || {
        let dialog = ui.window.visible_dialog();
        dialog.and_then(|d| d.downcast::<adw::AlertDialog>().ok())
    };
    until("name to check", || {
        asked().is_some_and(|d| d.body() == message("manage.review"))
    });
    capture(&ui, &dir, "remote-review.png");
    let entry = asked().unwrap().extra_child().unwrap();
    assert_eq!(entry.downcast::<gtk::Entry>().unwrap().text(), "renamed");
    assert_eq!(state()["remoteName"], "work");
    respond(&ui, &asked().unwrap(), "apply");
    until("renamed", || {
        login();
        state()["remoteName"] == "renamed" && ui.pane().screen.context().is_some()
    });
    let attached = ui.pane().focus.get().view;
    ui.split.set_show_sidebar(false);
    let terminal = || {
        ui.pane()
            .terminal_menu(ui.pane().focus.get(), (0., 0.), &Value::Null)
    };
    terminal().actions.activate_action("remote", None);
    until("remote list without sidebar", || {
        r.others.borrow().as_ref().is_some_and(|o| {
            let body = &o.browser.body;
            body.is_mapped() && body.width() > 0 && body.height() > 0
        }) && line("renamed").is_some()
            && r.idle()
    });
    let body = r.others.borrow().as_ref().unwrap().browser.body.clone();
    capture_part(&ui, &body, &dir, "terminal-remotes.png");
    ui.close_remotes();
    until("return to terminal", || {
        ui.pane().screen.context().is_some()
    });
    terminal().actions.activate_action("rename", None);
    until("rename without sidebar", || asked().is_some());
    let dialog = asked().unwrap();
    reachable(&ui, &dialog);
    capture(&ui, &dir, "terminal-rename.png");
    respond(&ui, &dialog, "cancel");
    ui.split.set_show_sidebar(true);
    until("return to sidebar", || {
        asked().is_none() && ui.pane().screen.context().is_some()
    });
    // The menu of its row opens the same list, and it stays open.
    let at = |p: &Pane| (p.view == attached).then(|| p.row.clone());
    let row = ui.panes.borrow().iter().find_map(at).unwrap();
    ui.row_menu(attached, &row, 40., 15.);
    let menu = row.last_child().and_downcast::<gtk::PopoverMenu>().unwrap();
    until("row menu", || menu.is_mapped());
    menu.popdown();
    menu.activate_action("context.remote", None).unwrap();
    until("menu gone", || !menu.is_mapped());
    until("reuse session", || known() && line("renamed").is_some());
    activate("renamed");
    until("reused", || {
        ui.pane().screen.context().is_some() && ui.pane().focus.get().view == attached
    });
    assert_eq!(ui.panes.borrow().len(), 2);
    // Until it is known that it was the one, there is no way back from closing it.
    until("chosen", || r.idle());
    ui.request_close(attached);
    until("disconnect check", || ui.window.visible_dialog().is_some());
    let dialog = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    respond(&ui, &dialog, "disconnect");
    until("detached", || {
        ui.pane().focus.get().view == local && ui.window.visible_dialog().is_none()
    });
    ui.open_pane(Some(host.clone()));
    until("retained session", || {
        known() && state()["remoteList"]["items"][0]["name"] == "renamed"
    });
    activate("renamed");
    until("reattached", || {
        login();
        ui.pane().screen.context().is_some() && state()["destination"] == "remote"
    });
    // The tab that was just closed still had it.
    assert_eq!(ui.pane().focus.get().view, attached);
    until("one tab for it", || ui.panes.borrow().len() == 2);
    enter(&ui, r#"printf '%s %s\n' session "$SAMPLE""#);
    until("same process", || {
        ui.pane().screen.output().contains("session retained")
    });
    capture(&ui, &dir, "remote-return.png");
    assert!(covered.get(), "nothing was asked for over a terminal");

    // A new destination on the same host must not inherit the old upload.
    enter(&ui, "tmux new-session -d -s other && echo made''other");
    until("another session", || {
        ui.pane().screen.output().contains("madeother")
    });
    let finish = hold_picture(&ui, &dir.join("remote-return.png"));
    enter(&ui, "exit");
    until("remote session ended", || {
        ui.pane().hint.action.is_visible()
            || ui.pane().remote.panel.is_visible()
            || ui.pane().focus.get().view == local
    });
    if ui.pane().focus.get().view == local {
        ui.open_pane(Some(host));
    } else if ui.pane().hint.action.is_visible() {
        ui.pane().hint.action.emit_clicked();
    }
    until("another choice", || {
        known() && ui.pane().remote.panel.is_visible() && line("other").is_some()
    });
    activate("other");
    until("other terminal", || {
        login();
        ui.pane().screen.context().is_some() && state()["remoteName"] == "other"
    });
    finish();
    until("previous upload settled", || {
        matches!(
            ui.upload_state(attached).as_str(),
            None | Some("failed" | "sent")
        )
    });
    enter(&ui, "echo other''ready");
    until("new session still usable", || {
        ui.pane().screen.output().contains("otherready")
    });
    assert!(!ui.pane().screen.output().contains("/tmp/moke-terminal-"));
    capture(&ui, &dir, "upload-other.png");
    ui.shutdown();
    until("stopped", || ui.host.drained());
}

fn settings_and_directory(ui: &Rc<Window>, dir: &Path) {
    let s = &ui.settings;
    ui.show_settings();
    until("settings", || s.ready() && s.dialog.is_mapped());
    s.font.set_value(12.);
    until("new font", || {
        s.ready() && ui.pane().screen.grid().font_size == 24 && ui.pane().screen.fitted()
    });
    until("settings controls", || {
        let Some(rect) = s.font.compute_bounds(&ui.window) else {
            return false;
        };
        ui.window
            .pick(
                (rect.x() + rect.width() / 2.).into(),
                (rect.y() + rect.height() / 2.).into(),
                gtk::PickFlags::DEFAULT,
            )
            .is_some_and(|w| w == s.font || w.is_ancestor(&s.font))
    });
    capture(ui, dir, "settings.png");
    s.colors.scheme.emit_by_name::<()>("activated", &[]);
    capture(ui, dir, "schemes.png");
    assert!(s.dialog.pop_subpage());
    s.theme.set_selected(2);
    s.colors.contrast.set_active(true);
    let catalog = moke_desktop::colors::schemes();
    let pair = &catalog.pairs[1];
    ui.patch(json!({"schemeDark":pair.dark,"schemeLight":pair.light}));
    until("paired colors", || {
        s.ready() && ui.pane().screen.has_colors(&pair.dark, true)
    });
    let extra = &catalog.more[0];
    ui.patch(json!({"schemeDark":extra.id}));
    until("extra dark colors", || {
        s.ready() && ui.pane().screen.has_colors(&extra.id, true)
    });
    s.theme.set_selected(1);
    s.colors.contrast.set_active(false);
    until("preserved light colors", || {
        s.ready() && ui.pane().screen.has_colors(&pair.light, false)
    });
    s.theme.set_selected(0);
    ui.patch(json!({"schemeDark":"default","schemeLight":"default_light"}));
    s.font.set_value(10.5);
    until("reset font", || {
        s.ready() && ui.pane().screen.grid().font_size == 21 && ui.pane().screen.fitted()
    });
    s.dialog.close();
    until("settings dismissed", || {
        ui.window.visible_dialog().is_none() && ui.pane().screen.context().is_some()
    });
    let original = ui.pane().focus.get().view;
    enter(
        ui,
        "mkdir nested && cd nested && printf '%s %s\\n' directory ready",
    );
    until("nested directory", || {
        ui.pane().screen.output().contains("directory ready")
    });
    for at_home in [false, true] {
        ui.patch(json!({"newTabAtHome":at_home}));
        until("preference saved", || {
            s.ready() && s.enabled("newTabAtHome") == at_home
        });
        ui.open_pane(None);
        until("new tab", || {
            ui.pane().screen.context().is_some() && !ui.pane().screen.output().trim().is_empty()
        });
        enter(ui, "pwd >$HOME/path; printf '%s %s\\n' path recorded");
        until("recorded path", || {
            ui.pane().screen.output().contains("path recorded")
        });
        let path = fs::read_to_string(dir.join("path")).unwrap();
        assert_eq!(
            Path::new(path.trim()),
            if at_home {
                dir.to_owned()
            } else {
                dir.join("nested")
            }
        );
        ui.close(ui.pane().focus.get().view);
        until("source tab", || {
            ui.pane().focus.get().view == original && ui.pane().screen.context().is_some()
        });
    }
    ui.patch(json!({"newTabAtHome":false}));
    enter(ui, "cd");
    until("reset preference", || {
        s.ready() && !s.enabled("newTabAtHome")
    });
}

fn remote_clipboard(ui: &Window, dir: &Path) {
    let screen = &ui.pane().screen;
    let uri = gio::File::for_path(dir.join("missing.png")).uri();
    let path = uri.as_str();
    let file = gdk::ContentProvider::for_bytes(
        "text/uri-list",
        &glib::Bytes::from_owned(format!("{path}\r\n").into_bytes()),
    );
    let plain = gdk::ContentProvider::for_value(&path.to_value());
    let board = screen.clipboard();
    board
        .set_content(Some(&gdk::ContentProvider::new_union(&[file, plain])))
        .unwrap();
    screen.paste(None);
    // The missing file must be handled as a file, never as its URI.
    // Its failure belongs to this action, before the next notice is tested.
    let missing = || {
        ui.messages
            .borrow()
            .iter()
            .filter_map(|m| m.upgrade())
            .find(|t| t.title().as_deref() == Some(message("upload.source")))
    };
    until("missing upload source", || missing().is_some());
    missing().unwrap().dismiss();
    until("dismissed file notice", || missing().is_none());
    board.set_text("text-only");
    screen.paste(None);
    until("remote text", || screen.output().contains("text-only"));
    assert!(!screen.output().contains(path));
    ui.pane().handle_key(
        ui.pane().focus.get(),
        VtInput::Character {
            scalar: 'u' as u32,
            physical: true,
            modifiers: 4,
        },
    );
    until("clear pasted text", || {
        !screen.output().contains("text-only")
    });
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn session_rows() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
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
    let mut views = Vec::new();
    for n in 1..=6 {
        if n > 1 {
            ui.open_pane(None);
        }
        until("shell", || {
            ui.pane().screen.context().is_some() && !ui.pane().screen.output().trim().is_empty()
        });
        let view = ui.pane().focus.get().view;
        views.push(view);
        enter(&ui, &format!("printf '%s %s\\n' session {n}"));
        until("session marker", || {
            ui.pane().screen.output().contains(&format!("session {n}"))
        });
    }
    let titles = || {
        ui.panes
            .borrow()
            .iter()
            .map(|p| p.row.title().to_string())
            .collect::<Vec<_>>()
    };
    until("distinct numbered rows", || {
        titles()
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            == 6
    });
    let home = dir.canonicalize().unwrap();
    until("shell home directory", || {
        let panes = ui.panes.borrow();
        let mut idle = panes.iter().map(|p| &p.session["idle"]);
        idle.all(|idle| idle.as_str().map(Path::new) == Some(&home))
    });
    let before = titles();
    capture(&ui, &dir, "six.png");
    ui.split.set_show_sidebar(false);
    let actions = ui
        .pane()
        .terminal_menu(ui.pane().focus.get(), (0., 0.), &Value::Null);
    actions.actions.activate_action("edit", None);
    until("title without a sidebar", || {
        ui.window.visible_dialog().is_some_and(|d| d.is_mapped())
    });
    let dialog = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    reachable(&ui, &dialog);
    let field = dialog
        .extra_child()
        .unwrap()
        .downcast::<gtk::Entry>()
        .unwrap();
    assert!(field.is_mapped() && field.width() > 0);
    capture(&ui, &dir, "title-dialog.png");
    respond(&ui, &dialog, "cancel");
    ui.split.set_show_sidebar(true);
    until("back to sessions", || {
        ui.window.visible_dialog().is_none() && ui.pane().screen.context().is_some()
    });

    let press = |key: gdk::Key, code: u32, state: gdk::ModifierType| {
        ui.window
            .observe_controllers()
            .iter::<glib::Object>()
            .filter_map(|item| item.ok()?.downcast::<gtk::EventControllerKey>().ok())
            .filter(|item| item.propagation_phase() == gtk::PropagationPhase::Capture)
            .any(|keys| keys.emit_by_name::<bool>("key-pressed", &[&key, &code, &state]))
    };
    let ctrl = gdk::ModifierType::CONTROL_MASK;
    let command = ctrl | gdk::ModifierType::SHIFT_MASK;
    assert!(ui.pane().screen.has_focus());
    let select = ctrl | gdk::ModifierType::ALT_MASK;
    ui.pane().screen.preedit("zhong");
    assert!(!press(gdk::Key::_1, 10, select));
    assert!(!press(gdk::Key::Tab, 23, ctrl));
    assert!(!press(gdk::Key::F, 41, command));
    assert!(ui.pane().screen.composing() && !ui.pane().find.bar.is_visible());
    assert_eq!(ui.pane().focus.get().view, views[5]);
    ui.pane().screen.preedit("");
    assert!(press(gdk::Key::_1, 10, select));
    ui.released(10);
    until("numbered session after composition", || {
        ui.pane().focus.get().view == views[0]
    });
    ui.select(views[5]);
    assert!(!press(gdk::Key::_9, 18, command));
    assert!(press(gdk::Key::Tab, 23, ctrl));
    until("cycle after composition", || {
        ui.pane().focus.get().view == views[0]
    });
    ui.select(views[5]);
    for (n, view) in views.iter().enumerate() {
        ui.cycle(false);
        until("correct session", || {
            ui.pane().screen.context().is_some()
                && ui.pane().focus.get().view == *view
                && ui
                    .pane()
                    .screen
                    .output()
                    .contains(&format!("session {}", n + 1))
        });
    }
    app.emit_by_name::<()>("query-end", &[]);
    ui.resume_session(gdk::EventType::FocusChange);
    assert!(ui.ending_session.get());
    ui.resume_session(gdk::EventType::KeyPress);
    assert!(!ui.ending_session.get());
    let last = views[5];
    let row = ui.panes.borrow()[5].row.clone();
    ui.row_menu(last, &row, 40., 15.);
    let menu = row
        .last_child()
        .unwrap()
        .downcast::<gtk::PopoverMenu>()
        .unwrap();
    until("row menu", || menu.is_mapped());
    menu.activate_action("context.edit", None).unwrap();
    menu.popdown();
    let field = ui.panes.borrow()[5].editor.clone();
    until("editing the title", || {
        gtk::prelude::WidgetExt::is_visible(&field)
    });
    capture(&ui, &dir, "edit-title.png");
    field.set_text("Build");
    field.emit_activate();
    until("rename", || {
        ui.title.title() == "Build" && titles()[5] == "Build"
    });
    // What the title would be without it.
    assert!(ui.edit_title(last));
    let automatic = ui.panes.borrow()[5].session["automaticTitle"].clone();
    assert_eq!(field.placeholder_text().as_deref(), automatic.as_str());
    assert_eq!(field.text(), "Build");
    field.emit_activate();
    ui.close(views[1]);
    until("stable marks", || {
        titles().len() == 5 && titles()[1] == before[2]
    });
    capture(&ui, &dir, "renamed.png");
    assert!(ui.edit_title(last));
    field.set_text("");
    field.emit_activate();
    until("restore automatic title", || {
        titles()[4] != "Build" && ui.pane().screen.context().is_some()
    });
    enter(
        &ui,
        "mkdir -p workspace/development/sources && cd workspace/development/sources",
    );
    until("directory title", || {
        ui.title.title() == "sources"
            && ui.panes.borrow()[4]
                .row
                .subtitle()
                .is_some_and(|s| s.ends_with("/sources"))
    });
    capture(&ui, &dir, "directory-title.png");
    let row = ui.panes.borrow()[4].row.clone();
    let detail = labelled(row.upcast_ref(), &row.subtitle().unwrap()).unwrap();
    assert!(detail.layout().is_ellipsized());
    assert_eq!(detail.ellipsize(), gtk::pango::EllipsizeMode::Start);
    // The same words can come from a program next.
    {
        let mut panes = ui.panes.borrow_mut();
        let pane = &mut panes[4];
        let directory = pane.session.clone();
        pane.session["message"] = row.subtitle().unwrap().as_str().into();
        pane.session["detailPath"] = false.into();
        pane.display();
        assert_eq!(detail.ellipsize(), gtk::pango::EllipsizeMode::End);
        pane.session = directory;
        pane.display();
        assert_eq!(detail.ellipsize(), gtk::pango::EllipsizeMode::Start);
    }
    // A fresh inspection after losing the guarantee of undo can still find an idle shell.
    ui.inspect_close(last, true);
    until("idle after inspection", || {
        ui.panes.borrow().len() == 4 || ui.confirming.get()
    });
    assert!(!ui.confirming.get());
    let view = ui.pane().focus.get().view;
    until("active terminal", || ui.pane().screen.context().is_some());
    enter(&ui, "sh -c 'echo running-\"\"now; exec cat'");
    until("program in foreground", || {
        ui.pane().screen.output().contains("running-now")
    });
    ui.inspect_close(view, true);
    until("running asks", || {
        ui.confirming.get() || ui.panes.borrow().len() < 4
    });
    assert!(ui.confirming.get());
    until("dialog presented", || {
        ui.window.visible_dialog().is_some_and(|d| d.is_mapped())
    });
    let question = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    let note = question.body();
    assert!(note.contains("cat"), "{note}");
    assert!(whole(&labelled(question.upcast_ref(), &note).unwrap()));
    let cancel = reachable(&ui, &question);
    capture(&ui, &dir, "confirm.png");
    ui.open_directory(dir.to_str().unwrap().to_owned());
    assert_eq!(ui.pane().focus.get().view, view);
    assert_eq!(ui.panes.borrow().len(), 4);
    cancel.emit_clicked();
    until("directory after cancelling close", || {
        !ui.confirming.get()
            && ui.panes.borrow().len() == 5
            && ui.pane().focus.get().view != view
            && ui.pane().screen.context().is_some()
    });
    ui.close(ui.pane().focus.get().view);
    until("previous session", || {
        ui.panes.borrow().len() == 4 && ui.pane().screen.context().is_some()
    });
    assert_eq!(ui.pane().focus.get().view, view);
    ui.show_hosts();
    until("editor available", || ui.controls.hosts.add.is_sensitive());
    ui.controls.hosts.add.emit_clicked();
    ui.controls.name.set_text("Unsaved");
    let path = crate::storage::desktop_profile(Some(&dir))
        .settings
        .join("window.json");
    let mut bytes = Vec::new();
    until("four saved tabs", || {
        let Ok(saved) = fs::read(&path) else {
            return false;
        };
        bytes = saved;
        moke_desktop::window::Window::decode(&bytes).is_ok_and(|window| window.tabs.len() == 4)
    });
    app.emit_by_name::<()>("query-end", &[]);
    ui.window.close();
    assert!(ui.closing.get() && !ui.confirming.get());
    assert!(ui.window.visible_dialog().is_none());
    assert!(ui.window.is_visible());
    until("stopped", || ui.host.drained());
    assert!(!ui.window.is_visible());
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
#[ignore = "requires an isolated desktop session"]
fn logout_drains_pending_saves_before_the_application_returns() {
    use moke_desktop::unix::storage::{ProfileData, Storage};
    use zeroize::Zeroizing;

    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let mut key = Zeroizing::new([0u8; 32]);
    getrandom::fill(key.as_mut()).unwrap();
    crate::fonts::register();
    adw::init().unwrap();
    let open = || {
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let path = dir.join("hosts");
        let key = key.clone();
        let ui = Window::with_store(&app, Some(dir.clone()), None, move || {
            let store = Storage::open_directory(&path, key.clone()).ok()?;
            Some(ProfileData::Saved(std::sync::Arc::new(store)))
        })
        .unwrap();
        until("initial shell", || ui.pane().screen.context().is_some());
        ui.show_hosts();
        until("host list", || ui.controls.hosts.add.is_sensitive());
        (app, ui)
    };
    let (app, ui) = open();
    let controls = &ui.controls;
    controls.hosts.add.emit_clicked();
    controls.address.set_text("logout.invalid");
    controls.user.set_text("tester");
    ui.window.set_default_size(860, 520);
    controls.save.emit_clicked();
    assert!(ui.saving.get().is_some());
    app.connect_activate(|app| {
        app.emit_by_name::<()>("query-end", &[]);
        app.quit();
    });
    assert_eq!(app.run_with_args(&["moke"]), glib::ExitCode::SUCCESS);
    assert!(ui.host.drained());
    drop(ui);
    drop(app);

    let (_app, ui) = open();
    assert_eq!(ui.window.default_size(), (860, 520));
    assert!(
        ui.controls
            .cards
            .borrow()
            .iter()
            .any(|h| h["address"] == "logout.invalid")
    );
    ui.shutdown();
    until("reopened host stopped", || ui.host.drained());
}

fn hint_geometry(ui: &Rc<Window>, dir: &Path) {
    let hint = &ui.pane().hint;
    let screen = &ui.pane().screen;
    let bounds = || (screen.width(), screen.height(), ui.pane().size.get());
    let before = bounds();
    let settings = json!({"stage":"ready","moshWait":"server","moshSeconds":12});
    let draw = |s: &Value, name: &str, expected| {
        hint.update(s, None, true);
        ui.pane().place_hint();
        until(name, || {
            let Some(bounds) = hint.bar.compute_bounds(screen) else {
                return false;
            };
            let centered = (2. * bounds.x() + bounds.width() - screen.width() as f32).abs() <= 2.;
            let below = bounds.y() > screen.height() as f32 / 2.;
            bounds.width() > 0. && centered && below == (expected == gtk::Align::End)
        });
        capture(ui, dir, name);
        assert!(hint.bar.is_visible());
        assert_eq!(hint.bar.valign(), expected);
        assert_eq!(bounds(), before);
        assert!(screen.context().is_some());
    };
    enter(ui, r#"printf '\033[2J\033[H%s %s\n' top line"#);
    until("first line", || screen.output().contains("top line"));
    draw(&settings, "hint-below.png", gtk::Align::End);
    assert!(hint.text.text().contains("12"));
    enter(
        ui,
        r#"printf '\033[2J\033[H%s %s\033[9;1H' last row; read -r"#,
    );
    until("last line near top", || {
        screen.output().contains("last row")
    });
    draw(&settings, "hint-last.png", gtk::Align::End);
    enter(ui, "");
    enter(ui, r#"printf '\033[2J\033[9;1H%s %s\n' lower text"#);
    until("lower lines", || screen.output().contains("lower text"));
    // Nothing drives it away from there, so it does not jump.
    draw(&settings, "hint-stays.png", gtk::Align::End);
    hint.hide();
    ui.pane().place_hint();
    draw(&settings, "hint-above.png", gtk::Align::Start);
    draw(
        &json!({"stage":"disconnected","phase":"ended"}),
        "hint-ended.png",
        gtk::Align::End,
    );
    draw(
        &json!({"stage":"connecting"}),
        "connecting.png",
        gtk::Align::Start,
    );
    hint.update(&json!({"stage":"ready"}), None, true);
    assert!(!hint.bar.is_visible());
    assert_eq!(bounds(), before);
}

/// A host of the SSH configuration asks there, as ssh does.
fn question_in_the_terminal(ui: &Rc<Window>, secret: &str) {
    let c = &ui.controls;
    let before = ui.pane().focus.get().view;
    ui.show_hosts();
    let listed = || c.configured.borrow().first().cloned();
    until("configuration", || {
        c.connect.is_sensitive() && listed().is_some_and(|h| h["name"] == "changed")
    });
    ui.open_pane(listed());
    until("its fingerprint", || {
        ui.pane().login.question.get().is_some() && ui.pane().login.detail.is_visible()
    });
    ui.pane().login.answer.emit_clicked();
    until("the question", || {
        ui.pane().focus.get().question != 0 && ui.pane().screen.context().is_some()
    });
    assert!(ui.pane().login.question.get().is_none());
    // Whatever an input method holds back is never seen, and nothing takes the keyboard away.
    let screen = &ui.pane().screen;
    let purpose = || screen.context().unwrap().input_purpose();
    assert_eq!(purpose(), gtk::InputPurpose::Password);
    screen.preedit("mi");
    assert!(screen.composing() && screen.composed().is_empty());
    screen.preedit("");
    ui.pane().open_find();
    assert!(!ui.pane().find.bar.is_visible() && screen.has_focus());
    let offered = |ui: &Rc<Window>| {
        ui.pane().keyboard_menu(ui.pane().focus.get());
        let pop = ui.pane().screen.last_child().unwrap();
        let pop = pop.downcast::<gtk::PopoverMenu>().unwrap();
        let model = pop.menu_model().unwrap();
        let first = model.item_link(0, gio::MENU_LINK_SECTION).unwrap();
        assert_eq!(first.n_items(), 4);
        let menu = ui
            .pane()
            .terminal_menu(ui.pane().focus.get(), (0., 0.), &Value::Null);
        let enabled =
            ["copy", "paste", "select", "find"].map(|name| menu.actions.is_action_enabled(name));
        pop.popdown();
        until("no menu", || ui.pane().screen.last_child().is_none());
        ui.pane().screen.grab_focus();
        enabled
    };
    assert_eq!(offered(ui), [false, true, false, false]);
    until("the keyboard is back", || screen.context().is_some());
    enter(ui, secret);
    until("its shell", || {
        ui.pane().focus.get().question == 0 && ui.pane().screen.context().is_some()
    });
    assert_ne!(purpose(), gtk::InputPurpose::Password);
    screen.preedit("mi");
    assert_eq!(screen.composed(), "mi");
    screen.preedit("");
    assert_eq!(offered(ui), [false, true, true, true]);
    until("the keyboard is back again", || screen.context().is_some());
    enter(ui, r#"printf '%s %s\n' 'answered' 'there'"#);
    until("its output", || {
        ui.pane().screen.output().contains("answered there")
    });
    ui.close(ui.pane().focus.get().view);
    until("closed", || {
        ui.pane().focus.get().view != 0 && ui.panes.borrow().len() == 2
    });
    ui.select(before);
    until("the session before", || {
        ui.pane().screen.context().is_some()
    });
}

fn background_trust_notice(ui: &Rc<Window>, dir: &Path, view: u64) {
    let active = ui.pane().focus.get();
    let size = ui.pane().size.get();
    let attempt = ui
        .panes
        .borrow()
        .iter()
        .find(|p| p.view == view)
        .unwrap()
        .session["attempt"]
        .as_u64()
        .unwrap();
    for (jump, host, port) in [
        (false, "target.invalid", 22),
        (true, "gateway.invalid", 2222),
    ] {
        let prompt =
            json!({"kind":"trust","attempt":attempt,"jump":jump,"address":host,"port":port});
        ui.panes
            .borrow_mut()
            .iter_mut()
            .find(|p| p.view == view)
            .unwrap()
            .trust = Trust::from_prompt(&prompt);
        let event = |n: u64, j: bool| json!({"event":"trustNotSaved","view":view,"value":{"attempt":n,"jump":j}});
        ui.receive(event(attempt + 1, jump));
        ui.receive(event(attempt, !jump));
        assert!(ui.messages.borrow().iter().all(|w| w.upgrade().is_none()));
        ui.receive(event(attempt, jump));
        let toast = ui.messages.borrow().last().unwrap().upgrade().unwrap();
        let text = toast.title().unwrap();
        assert!(text.contains(host) && text.contains(&port.to_string()));
        assert!(text.contains(if jump {
            tr("Jump host", "跳板机")
        } else {
            tr("Host", "主机")
        }));
        assert!(text.contains(message("trustNotSaved")));
        capture(
            ui,
            dir,
            if jump {
                "jump-notice.png"
            } else {
                "host-notice.png"
            },
        );
        assert_eq!(active, ui.pane().focus.get());
        assert_eq!(size, ui.pane().size.get());
        toast.dismiss();
        drop(toast);
        until("cleared notice", || {
            ui.messages.borrow().iter().all(|w| w.upgrade().is_none())
        });
    }
}

#[test]
#[ignore = "requires a disposable Wayland session with a virtual keyboard"]
fn terminal_keys() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    crate::fonts::register();
    adw::init().unwrap();
    let app = adw::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let ui = Window::open(&app, Some(dir.clone())).unwrap();
    let screen = &ui.pane().screen;
    until("keyboard", || {
        screen.context().is_some() && !screen.output().trim().is_empty()
    });
    let prompt = screen.output();
    send_key("s");
    until("first character", || {
        let output = screen.output();
        output != prompt && output.trim_end().ends_with('s')
    });
    enter(
        &ui,
        r#"tty raw -echo; printf '\033[?1049h\033[H%s %s' keys re''ady; IFS= read -r -d q keys; printf %s "$keys" >keys.bin; stty sane; printf '\033[?1049l%s %s\n' keys do''ne"#,
    );
    until("alternate screen", || {
        screen.output().contains("keys ready")
    });
    let send = |args: &[&str]| {
        assert!(
            std::process::Command::new("wtype")
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    // Only the dedicated menu key opens the terminal menu.
    send(&["-k", "Menu"]);
    until("terminal context menu", || {
        screen
            .last_child()
            .and_downcast::<gtk::PopoverMenu>()
            .is_some_and(|menu| menu.is_mapped())
    });
    let menu = screen
        .last_child()
        .and_downcast::<gtk::PopoverMenu>()
        .unwrap();
    let (set, at) = menu.pointing_to();
    let grid = screen.grid();
    // The prompt on the alternate screen starts at the first cell.
    assert!(set);
    assert_eq!(at.x(), PAD + "keys ready".len() as i32 * grid.width);
    assert_eq!(at.y(), PAD + grid.height);
    let cursor = screen.cursor_rect().unwrap();
    assert_eq!((cursor.x(), cursor.y() + grid.height), (at.x(), at.y()));
    send(&["-k", "Escape"]);
    until("back to terminal", || screen.has_focus());
    send_key("Tab");
    let mut input = std::process::Command::new("wtype");
    for n in 1..=12 {
        input.args(["-k", &format!("F{n}")]);
    }
    for (modifier, key) in [
        ("shift", "F10"),
        ("shift", "Page_Up"),
        ("shift", "Page_Down"),
        ("ctrl", "f"),
        ("ctrl", "b"),
        ("alt", "b"),
    ] {
        input.args(["-M", modifier, "-k", key, "-m", modifier]);
    }
    assert!(input.args(["-k", "q"]).status().unwrap().success());
    until("keys delivered", || screen.output().contains("keys done"));
    let actual = fs::read(dir.join("keys.bin")).unwrap();
    assert_eq!(actual,b"\t\x1bOP\x1bOQ\x1bOR\x1bOS\x1b[15~\x1b[17~\x1b[18~\x1b[19~\x1b[20~\x1b[21~\x1b[23~\x1b[24~\x1b[21;2~\x1b[5;2~\x1b[6;2~\x06\x02\x1bb");
    capture(&ui, &dir, "keys-delivered.png");
    enter(
        &ui,
        r#"for i in {1..90}; do echo row$i; done; printf '%s %s\n' last line"#,
    );
    until("normal screen", || screen.output().contains("last line"));
    capture(&ui, &dir, "keyboard-bottom.png");
    send(&["-M", "shift", "-k", "Page_Up", "-m", "shift"]);
    until("local history", || !screen.output().contains("last line"));
    capture(&ui, &dir, "keyboard-history.png");
    send(&["-M", "shift", "-k", "Page_Down", "-m", "shift"]);
    until("current screen", || screen.output().contains("last line"));
    send(&["-M", "ctrl", "-k", "F6", "-m", "ctrl"]);
    until("leave terminal", || !screen.has_focus());
    send(&["-k", "F6"]);
    until("return to terminal", || screen.context().is_some());
    pane::first_key(&ui);
    pane::covered_controls(&ui);
    ui.shutdown();
    until("shutdown", || ui.host.drained());
}

#[test]
#[ignore = "requires a disposable Wayland session and the application fonts"]
fn terminal_symbols() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    crate::fonts::register();
    adw::init().unwrap();
    let app = adw::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let ui = Window::open(&app, Some(dir.clone())).unwrap();
    let screen = &ui.pane().screen;
    until("symbol terminal", || {
        screen.context().is_some() && !screen.output().trim().is_empty()
    });
    enter(
        &ui,
        r#"printf '\033[2J\033[H\033[38;2;255;255;255;48;2;0;0;0m\uf115X \ue725X \u2714X \u2713X\n X  X  X  X\033[0m\n\u2713 X\n  X\n\uf115 src   \ue725 main   \u2714 ready\n\033[44m src \033[34;46m\ue0b0\033[30;46m main \033[36;49m\ue0b0\033[0m\n%s %s\n' sample ready"#,
    );
    until("symbol output", || screen.output().contains("sample ready"));
    capture(&ui, &dir, "symbols.png");
    let grid = screen.grid();
    let (w, h) = (grid.width, grid.height);
    // Some locales put a fallback family first even for a Latin letter.
    let context = screen.create_pango_context();
    context.set_language(Some(&gtk::pango::Language::from_string("zh-CN")));
    let latin = context
        .load_font(&crate::paint::text_font(&context, 21))
        .unwrap();
    assert!(latin.has_char('M') && latin.face().unwrap().family().is_monospace());
    let renderer = ui.window.renderer().unwrap();
    let pixels = |node: &gtk::gsk::RenderNode, x: i32, y: i32| {
        let area = gtk::graphene::Rect::new(x as f32, y as f32, w as f32, h as f32);
        let texture = renderer.render_texture(node, Some(&area));
        let mut data = vec![0; (w * h * 4) as usize];
        texture.download(&mut data, w as usize * 4);
        data
    };
    // Compare the terminal with a label layout at the same size and origin.
    let label = ui.pane().find.count.create_pango_layout(Some("X"));
    label.set_font_description(Some(&crate::paint::text_font(&label.context(), 21)));
    let reference = gtk::Snapshot::new();
    reference.append_color(
        &gdk::RGBA::BLACK,
        &gtk::graphene::Rect::new(0., 0., w as f32, h as f32),
    );
    reference.translate(&gtk::graphene::Point::new(0., 1.));
    reference.append_layout(&label, &gdk::RGBA::WHITE);
    let expected = pixels(&reference.to_node().unwrap(), 0, 0);
    let snap = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(screen)).snapshot(
        &snap,
        screen.width().into(),
        screen.height().into(),
    );
    let node = snap.to_node().unwrap();
    for col in [1, 4, 7, 10] {
        let beside = pixels(&node, PAD + col * w, PAD);
        let alone = pixels(&node, PAD + col * w, PAD + h);
        assert_eq!(beside, alone, "symbol changed column {col}");
        assert_eq!(alone, expected, "text smoothing changed in column {col}");
    }
    // A check mark from the text font should not use the space before the next letter.
    let face = label.iter().run().unwrap().item().analysis().font();
    if face.has_char('✓') && face.face().is_some_and(|f| f.family().is_monospace()) {
        assert_eq!(
            pixels(&node, PAD + w, PAD + 2 * h),
            pixels(&node, PAD + w, PAD + 3 * h),
            "the check mark covers the blank"
        );
    }
    assert_eq!(screen.grid().missing_symbols("\u{f115}\u{e725}\u{2714}"), 0);
    ui.shutdown();
    until("shutdown", || ui.host.drained());
}

/// Without the loader for SVG, a theme has none of its icons to show.
#[test]
#[ignore = "requires an isolated Wayland session"]
fn icons_need_no_loader() {
    crate::register_icons();
    gtk::init().unwrap();
    let has = |root: &str, name: &str| {
        let path = format!("{root}/16x16");
        let kinds = gio::resources_enumerate_children(&path, gio::ResourceLookupFlags::NONE);
        kinds.unwrap().iter().any(|kind| {
            let file = format!("{path}/{kind}{name}.symbolic.png");
            gio::resources_lookup_data(&file, gio::ResourceLookupFlags::NONE).is_ok()
        })
    };
    let mut folders = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut found = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            for name in source.split('"').filter(|text| {
                text.strip_suffix("-symbolic").is_some_and(|name| {
                    !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                })
            }) {
                found += 1;
                let known = ["/org/gtk/libgtk/icons", "/com/mokelabs/terminal/icons"];
                assert!(
                    known.iter().any(|root| has(root, name)),
                    "{name} in {} is only in the theme",
                    path.display()
                );
            }
        }
    }
    assert!(found > 0);
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn control_offer_returns_focus_to_the_terminal() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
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
    until("terminal", || ui.pane().screen.context().is_some());
    let view = ui.pane().focus.get().view;
    let f = ui.pane().focus.get();
    let offer = json!({"event":"controlRequired","view":view,
        "value":{"attempt":f.attempt,"challenge":false}});
    ui.receive(offer.clone());
    let hint = &ui.pane().hint;
    assert!(hint.dismiss.grab_focus());
    hint.dismiss.emit_clicked();
    assert!(ui.pane().screen.has_focus());

    // A saved credential can complete without a prompt.
    let start = || {
        ui.receive(offer.clone());
        let id = ui.next();
        ui.panes.borrow_mut()[0].control.as_mut().unwrap().command = Some(id);
        ui.pane().refresh();
        assert!(hint.login.grab_focus());
        id
    };
    let id = start();
    ui.completed(id, json!({"status":"ok"}));
    assert!(ui.pane().screen.has_focus());

    // Whoever went on elsewhere meanwhile stays there.
    until("title", || {
        ui.panes.borrow()[0].session["title"].is_string()
    });
    let id = start();
    assert!(ui.edit_title(view));
    let editor = ui.panes.borrow()[0].editor.clone();
    editor.set_text("Notes");
    ui.completed(id, json!({"status":"ok"}));
    assert!(gtk::prelude::WidgetExt::is_visible(&editor) && editor.text() == "Notes");

    let id = start();
    ui.show_hosts();
    ui.open_editor(None);
    let c = &ui.controls;
    assert!(c.name.grab_focus());
    ui.completed(id, json!({"status":"ok"}));
    assert!(c.name.focus_child().is_some() && !hint.bar.is_visible());
    ui.show_browse_page();
    ui.select(view);
    assert!(ui.pane().screen.has_focus());
    ui.shutdown();
    until("shutdown", || !ui.window.is_visible());
}

/// The port of a proxy stays as it was typed, too, and is only saved if there is one like that.
fn proxy_port(ui: &Rc<Window>, dir: &Path) {
    ui.show_networks(None);
    let dialog = ui.window.visible_dialog().unwrap().upcast::<gtk::Widget>();
    let button = |name: &str| {
        let mut found = None;
        until(name, || {
            found = find_widget::<gtk::Button>(&dialog, &|b| {
                b.is_mapped() && b.label().is_some_and(|l| l == name)
            });
            found.as_ref().is_some_and(|b| b.is_sensitive())
        });
        found.unwrap()
    };
    let text = |name: &str| {
        let row = find_widget::<adw::PreferencesRow>(&dialog, &|r| r.title() == name);
        row.unwrap().dynamic_cast::<gtk::Editable>().unwrap()
    };
    button(tr("Add proxy", "添加代理")).emit_clicked();
    let save = button(tr("Save", "保存"));
    let title = tr("Proxy type", "代理类型");
    let kind = find_widget::<adw::ComboRow>(&dialog, &|r| r.title() == title).unwrap();
    let port = text(tr("Port", "端口"));
    text(tr("Name", "名称")).set_text("Office");
    text(tr("Proxy address", "代理地址")).set_text("proxy.invalid");
    // The usual port follows the kind, and another one stays.
    for (choice, usual) in [(2, "8080"), (3, "443"), (0, "1080")] {
        kind.set_selected(choice);
        assert_eq!(port.text(), usual);
    }
    for wrong in ["abc", "70000"] {
        port.set_text(wrong);
        kind.set_selected(2);
        save.emit_clicked();
        button(tr("Save", "保存"));
        assert!(save.is_mapped() && port.text() == wrong, "{}", port.text());
        until("told why", || {
            find_widget::<gtk::Label>(&dialog, &|l| l.text() == message("network.port")).is_some()
        });
    }
    capture(ui, dir, "proxy-port.png");
    port.set_text("3128");
    save.emit_clicked();
    button(tr("Add proxy", "添加代理"));
    let name = |l: &gtk::Label| l.text() == "Office";
    let row = find_widget::<gtk::Label>(&dialog, &name).unwrap();
    let row = row.ancestor(adw::ActionRow::static_type()).unwrap();
    row.downcast::<adw::ActionRow>().unwrap().emit_activate();
    button(tr("Save", "保存"));
    assert_eq!(text(tr("Port", "端口")).text(), "3128");
    button(tr("Delete network", "删除网络")).emit_clicked();
    let sure = || {
        ui.window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>()
    };
    until("sure", || sure().is_some());
    respond(ui, &sure().unwrap(), "confirm");
    button(tr("Add proxy", "添加代理"));
    ui.window.visible_dialog().unwrap().close();
    until("closed", || ui.window.visible_dialog().is_none());
}

fn rest(time: u64) {
    let over = Rc::new(Cell::new(false));
    let flag = over.clone();
    glib::timeout_add_local_once(Duration::from_millis(time), move || flag.set(true));
    until("some time", || over.get());
}

/// Its top and bottom in the page that scrolls, once it has its place there.
fn lines(page: &gtk::ScrolledWindow, part: &impl IsA<gtk::Widget>) -> Option<(f32, f32)> {
    let placed = part.is_mapped() && part.height() > 0;
    let bounds = part.compute_bounds(page).filter(|_| placed)?;
    Some((bounds.y(), bounds.y() + bounds.height()))
}
fn seen(page: &gtk::ScrolledWindow, part: &impl IsA<gtk::Widget>) -> bool {
    lines(page, part)
        .is_some_and(|(top, end)| end > top && top >= 0. && end <= page.height() as f32)
}

/// What is wrong stands below its field, and that has the keyboard, wherever the page was. What is
/// wrong with none of them stands beside the buttons.
fn told_in_place(ui: &Rc<Window>, dir: &Path) {
    let c = &ui.controls;
    ui.window.set_default_size(1000, 520);
    // GTK follows the keyboard on its own way then.
    let settings = gtk::Settings::default().unwrap();
    settings.set_gtk_enable_animations(true);
    c.hosts.add.emit_clicked();
    let body = &c.hosts.editor_body;
    let page = body.ancestor(gtk::ScrolledWindow::static_type());
    let page = page.and_downcast::<gtk::ScrolledWindow>().unwrap();
    let scroll = page.vadjustment();
    let keyboard = |part: &gtk::Widget| {
        gtk::prelude::GtkWindowExt::focus(&ui.window)
            .is_some_and(|w| w == *part || w.is_ancestor(part))
    };
    until("more than fits", || {
        page.height() < 500 && scroll.upper() > scroll.page_size() + 200.
    });
    scroll.set_value(scroll.upper());
    until("scrolled past the name", || !seen(&page, &c.name));
    ui.cancel_editor();
    until("host list again", || {
        !c.hosts.editing_page() && !c.hosts.pages.is_transition_running()
    });
    c.hosts.add.emit_clicked();
    until("top of the new form", || {
        !c.hosts.pages.is_transition_running() && seen(&page, &c.name) && scroll.value() == 0.
    });
    c.name.set_text("Placed");
    c.address.set_text("box.invalid");
    c.user.set_text("ops");
    for (field, code, wrong) in [
        (&c.address, "address", "bad/host"),
        (&c.address, "address", " "),
        (&c.port, "port", "70000"),
        (&c.user, "user", ""),
        (&c.forward_ports, "forwardPorts", "http"),
    ] {
        let right = field.text();
        field.set_text(wrong);
        for bottom in [false, true] {
            // As far away from it as the page allows.
            scroll.set_value(if bottom { scroll.upper() } else { 0. });
            c.save.emit_clicked();
            until(code, || {
                ui.saving.get().is_none()
                    && c.invalid.text() == message(code)
                    && keyboard(field.upcast_ref())
                    && seen(&page, field)
                    && seen(&page, &c.invalid)
            });
            rest(400);
            assert!(seen(&page, field) && seen(&page, &c.invalid), "{code}");
            let below = lines(&page, &c.invalid).unwrap().0 - lines(&page, field).unwrap().1;
            assert!((0. ..=24.).contains(&below), "{code} is {below} below");
        }
        capture(ui, dir, &format!("told-{code}.png"));
        field.set_text(&right);
        assert!(!c.invalid.is_visible(), "{code}");
    }
    // A choice has the keyboard just as well.
    c.keys.auth.set_selected(1);
    until("keys", || c.keys.pending.get().is_none());
    c.save.emit_clicked();
    until("no key", || {
        keyboard(c.keys.choose.upcast_ref()) && seen(&page, &c.invalid)
    });
    assert_eq!(c.invalid.text(), message("selectKey"));
    // What went wrong with a key is told there as well.
    let id = ui.next();
    c.keys.pending.set(Some((id, keys::Action::Add)));
    ui.receive(json!({"id":id,"status":"error","code":"write"}));
    assert_eq!(c.invalid.text(), message("write"));
    until("below the keys", || {
        let (below, field) = (lines(&page, &c.invalid), lines(&page, &c.keys.choose));
        below
            .zip(field)
            .is_some_and(|(b, f)| (0. ..=24.).contains(&(b.0 - f.1)))
    });
    c.keys.auth.set_selected(0);
    assert!(!c.invalid.is_visible());

    // All single-line entries submit the form.
    c.port.set_text("70000");
    for field in [
        &c.address,
        &c.port,
        &c.user,
        &c.name,
        &c.group,
        c.change.upcast_ref(),
        &c.startup_command,
        &c.forward_ports,
    ] {
        c.invalid.set_visible(false);
        c.name.grab_focus();
        field.emit_by_name::<()>("entry-activated", &[]);
        assert!(c.invalid.is_visible() && keyboard(c.port.upcast_ref()));
    }
    c.port.set_text("22");

    // The answer to a save that has nothing to do with a field.
    for connect in [false, true] {
        let pressed = if connect { &c.connect } else { &c.save };
        let id = ui.next();
        scroll.set_value(0.);
        ui.saving.set(Some((id, connect)));
        ui.receive(json!({"id":id,"status":"error","code":"busy"}));
        until("beside the buttons", || {
            keyboard(pressed.upcast_ref()) && seen(&page, &c.invalid) && pressed.is_mapped()
        });
        assert_eq!(c.invalid.text(), message("busy"));
        let footer = pressed.compute_bounds(&page).unwrap();
        assert!(footer.y() >= page.height() as f32);
        assert!(footer.y() - lines(&page, &c.invalid).unwrap().1 <= 36.);
        capture(ui, dir, "told-busy.png");
    }
    let id = ui.next();
    scroll.set_value(0.);
    ui.saving.set(Some((id, false)));
    ui.receive(json!({"id":id,"status":"error","code":"write"}));
    until("not saved", || {
        !c.invalid.is_visible()
            && keyboard(c.conflict_box.upcast_ref())
            && seen(&page, &c.conflict_box)
            && c.save.is_mapped()
    });
    capture(ui, dir, "told-write.png");
    ui.show_browse_page();
    settings.set_gtk_enable_animations(false);
    ui.window.set_default_size(1280, 760);
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn hosts_parity() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    crate::fonts::register();
    adw::init().unwrap();
    gtk::Settings::default()
        .unwrap()
        .set_gtk_enable_animations(false);
    let app = adw::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(gio::Cancellable::NONE).unwrap();
    let ssh = dir.join(".ssh");
    fs::create_dir_all(&ssh).unwrap();
    fs::write(
        ssh.join("config"),
        "Host sample\n  HostName 10.0.0.5\n  User ops\n  IdentityFile none\nHost via\n  HostName 10.0.0.6\n  User ops\n  ProxyJump sample\n  IdentityFile none\nHost far\n  HostName 10.0.0.7\n  User ops\n  ProxyJump via\n  IdentityFile none\n",
    )
    .unwrap();
    let ui = Window::open(&app, Some(dir.clone())).unwrap();
    until("initial local shell", || {
        ui.pane().screen.context().is_some() && !ui.pane().screen.output().trim().is_empty()
    });
    let c = &ui.controls;

    fn all_labels(root: &gtk::Widget, out: &mut Vec<String>) {
        if let Some(l) = root.downcast_ref::<gtk::Label>()
            && l.is_visible()
        {
            out.push(l.text().to_string());
        }
        let mut child = root.first_child();
        while let Some(w) = child {
            all_labels(&w, out);
            child = w.next_sibling();
        }
    }

    // 1. Hosts page cards: Local shell card with active session count, add host flow, initial password.
    ui.show_hosts();
    until("hosts and shells ready", || {
        c.hosts.add.is_sensitive() && c.hosts.shells_loaded.get()
    });
    let mut initial_texts = Vec::new();
    all_labels(c.hosts.sections.upcast_ref(), &mut initial_texts);
    assert!(
        initial_texts.iter().any(|t| t == tr("Local", "本机")),
        "{initial_texts:?}"
    );
    assert!(
        initial_texts
            .iter()
            .any(|t| t.contains("1 session") || t.contains("1 个会话")),
        "missing active session count on local shell card: {initial_texts:?}"
    );

    assert!(
        !initial_texts
            .iter()
            .any(|t| t == tr("No hosts yet", "暂无主机"))
    );
    assert!(
        find_widget::<gtk::Button>(c.hosts.sections.upcast_ref(), &|button| {
            button.has_css_class("suggested-action")
        })
        .is_none()
    );

    assert_eq!(ui.title.title(), tr("Hosts", "主机"));
    assert!(c.hosts.back.is_ancestor(&ui.headers.bar));
    assert_eq!(
        c.hosts.back.icon_name().as_deref(),
        Some("go-previous-symbolic")
    );
    assert_eq!(
        c.hosts.back.tooltip_text().as_deref(),
        Some(tr("Back", "返回"))
    );
    assert!(ui.list.selected_row().is_none());

    // Interrupt the transition before the next frame. The destination
    // owns focus and accepts input without a completion callback.
    let settings = gtk::Settings::default().unwrap();
    let focused_in = |part: &gtk::Widget| {
        gtk::prelude::GtkWindowExt::focus(&ui.window)
            .is_some_and(|w| w == *part || w.is_ancestor(part))
    };
    for moving in [true, false] {
        settings.set_gtk_enable_animations(moving);
        c.hosts.add.emit_clicked();
        assert!(c.hosts.editing_page() && focused_in(c.address.upcast_ref()));
        if !moving {
            assert!(!c.hosts.pages.is_transition_running());
        }
        c.hosts.back.emit_clicked();
        assert!(!c.hosts.editing_page() && focused_in(c.hosts.filter.upcast_ref()));
    }

    // Neither launcher entry may silently replace an edited draft.
    for add in [false, true] {
        c.hosts.filter.set_text("sample");
        ui.open_editor(None);
        c.name.set_text("draft");
        ui.launch_hosts(add);
        let dialog = ui
            .window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>()
            .unwrap();
        respond(&ui, &dialog, "cancel");
        until("keep draft", || ui.window.visible_dialog().is_none());
        assert!(c.hosts.editing_page() && c.name.text() == "draft");
        ui.launch_hosts(add);
        let dialog = ui
            .window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>()
            .unwrap();
        respond(&ui, &dialog, "discard");
        until("discard draft", || {
            ui.window.visible_dialog().is_none() && c.hosts.editing_page() == add
        });
        if add {
            assert!(c.name.text().is_empty());
            ui.launch_hosts(false);
        }
        assert!(!c.hosts.editing_page() && c.hosts.filter.text().is_empty());
        assert!(focused_in(c.hosts.filter.upcast_ref()));
    }

    // 2. Create a new SSH host in group "Production" with initial password + startup + login + forwards.
    c.hosts.add.emit_clicked();
    assert!(c.hosts.editing_page());
    assert!(
        c.change.is_visible(),
        "initial password field visible on new host"
    );
    assert!(!c.clear.is_visible());
    c.name.set_text("Prod Bastion");
    c.group.set_text("Production");
    c.address.set_text("bastion.invalid");
    c.user.set_text("ops");
    c.port.set_text("22");
    c.change.set_text("initial-secret");
    c.startup_command.set_text("exec bash -l");
    c.login_command.buffer().set_text("echo hello\npwd");
    c.forward_ports.set_text("badport");
    c.save.emit_clicked();
    until("invalid forward ports rejected", || c.invalid.is_visible());
    assert_eq!(c.invalid.text(), message("forwardPorts"));
    // What was typed stays for the next attempt when a host is not saved.
    assert_eq!(c.change.text(), "initial-secret");
    // An error goes when the field it is about changes, and stays while another one does.
    c.name.set_text("Prod Bastion 2");
    c.address.set_text("bastion2.invalid");
    assert!(c.invalid.is_visible());
    c.forward_ports.set_text("5173, 8080");
    assert!(!c.invalid.is_visible());
    c.name.set_text("Prod Bastion");
    for (field, code) in [(&c.address, "address"), (&c.user, "user")] {
        let right = field.text();
        field.set_text(" ");
        c.save.emit_clicked();
        assert!(c.invalid.is_visible() && c.invalid.text() == message(code));
        field.set_text(&right);
        assert!(!c.invalid.is_visible());
    }
    // A port stays as it was typed, and is only saved if there is one like that.
    for wrong in ["abc", "70000", "0", "-1", "2 2", ""] {
        c.port.set_text(wrong);
        c.save.emit_clicked();
        assert!(ui.saving.get().is_none() && c.hosts.editing_page());
        assert_eq!(
            (c.port.text().as_str(), c.invalid.text().as_str()),
            (wrong, message("port"))
        );
        assert!(c.invalid.is_visible());
        c.port.set_text("22");
        assert!(!c.invalid.is_visible());
    }
    // It also goes with its field, but not while that is still there.
    c.user.set_text("");
    c.save.emit_clicked();
    c.protocol.set_selected(1);
    assert!(c.invalid.is_visible());
    c.protocol.set_selected(2);
    assert!(!c.invalid.is_visible(), "Telnet has no user");
    c.protocol.set_selected(0);
    c.user.set_text("ops");
    ui.prompt_password();
    assert!(c.invalid.is_visible());
    c.keys.auth.set_selected(2);
    assert!(!c.invalid.is_visible(), "an agent needs no password");
    c.keys.auth.set_selected(0);
    c.change.set_text("initial-secret");
    c.address.set_text("bastion.invalid");
    c.port.set_text(" 22 ");
    c.save.emit_clicked();
    until("saved prod bastion", || {
        !c.hosts.editing_page() && c.cards.borrow().iter().any(|h| h["name"] == "Prod Bastion")
    });
    assert!(c.change.text().is_empty(), "password gone with the form");
    let prod = c
        .cards
        .borrow()
        .iter()
        .find(|h| h["name"] == "Prod Bastion")
        .unwrap()
        .clone();
    assert_eq!(prod["port"], 22);
    assert_eq!(prod["group"], "Production");
    assert_eq!(prod["passwordSaved"], true);
    assert!(prod.get("password").is_none());
    assert_eq!(prod["startupCommand"], "exec bash -l");
    assert_eq!(prod["loginCommand"], "echo hello\npwd");
    assert_eq!(prod["forwardPorts"], "5173, 8080");

    // Verify editing Prod Bastion shows Clear saved password, and changing address hides it.
    ui.open_editor(Some(prod.clone()));
    assert!(c.clear.is_visible());
    c.address.set_text("other.invalid");
    assert!(
        !c.clear.is_visible(),
        "changing route invalidates saved password"
    );
    // Leaving dirty editor asks for confirmation.
    c.hosts.back.emit_clicked();
    until("dirty discard prompt", || {
        ui.window.visible_dialog().is_some()
    });
    let dialog = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    assert_eq!(dialog.default_response().as_deref(), Some("cancel"));
    respond(&ui, &dialog, "discard");
    until("discarded back to hosts", || {
        !c.hosts.editing_page() && ui.window.visible_dialog().is_none()
    });

    ui.open_editor(None);
    c.name.set_text("Temporary draft");
    let view = ui.pane().focus.get().view;
    assert!(!ui.select(view));
    let dialog = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    ui.request_close(0);
    assert_eq!(
        ui.window.visible_dialog().as_ref(),
        Some(dialog.upcast_ref())
    );
    respond(&ui, &dialog, "cancel");
    until("continue editing", || ui.window.visible_dialog().is_none());
    assert_eq!(c.name.text(), "Temporary draft");
    ui.request_close(0);
    let dialog = ui
        .window
        .visible_dialog()
        .unwrap()
        .downcast::<adw::AlertDialog>()
        .unwrap();
    respond(&ui, &dialog, "cancel");
    until("leave cancelled", || ui.window.visible_dialog().is_none());
    ui.cancel_editor();
    assert!(!c.hosts.editing_page() && ui.window.visible_dialog().is_none());

    proxy_port(&ui, &dir);
    // The first key is added from the list that has none yet.
    c.hosts.add.emit_clicked();
    c.keys.auth.set_selected(1);
    until("no keys", || c.keys.pending.get().is_none());
    assert!(c.keys.records.borrow().is_empty() && c.keys.add.is_sensitive());
    c.keys.auth.set_selected(0);
    ui.show_browse_page();
    told_in_place(&ui, &dir);

    // 3. Create Telnet host: verify port linkage 22->23->22, custom port preserved, SSH fields hidden.
    c.hosts.add.emit_clicked();
    assert_eq!(c.port.text(), "22");
    c.protocol.set_selected(2);
    assert_eq!(c.port.text(), "23");
    assert!(!c.user.is_visible());
    assert!(!c.keys.auth.is_visible());
    assert!(!c.remote.enable.is_visible());
    assert!(!c.startup_command.is_visible());
    assert!(!c.forward_ports.is_visible());
    assert!(c.telnet_warning.is_visible());
    assert!(c.telnet_charset.is_visible());
    assert!(c.telnet_backspace.is_visible());
    assert!(c.keys.jump.is_visible());
    c.protocol.set_selected(0);
    assert_eq!(c.port.text(), "22");
    c.port.set_text("2200");
    c.protocol.set_selected(2);
    assert_eq!(c.port.text(), "2200");
    c.port.set_text("23");
    c.name.set_text("Core Switch");
    c.group.set_text("Lab");
    c.address.set_text("switch.invalid");
    c.telnet_charset.set_selected(1);
    c.telnet_backspace.set_selected(1);
    c.login_command.buffer().set_text("show version");
    capture(&ui, &dir, "editor-telnet.png");
    c.save.emit_clicked();
    until("saved telnet host", || {
        !c.hosts.editing_page() && c.cards.borrow().iter().any(|h| h["name"] == "Core Switch")
    });
    let switch = c
        .cards
        .borrow()
        .iter()
        .find(|h| h["name"] == "Core Switch")
        .unwrap()
        .clone();
    assert_eq!(switch["protocol"], "telnet");
    assert_eq!(switch["auth"], "none");
    assert_eq!(switch["telnetCharset"], "GB18030");
    assert_eq!(switch["telnetBackspace"], "CTRL_H");
    assert_eq!(switch["loginCommand"], "show version");

    // Verify editing saved Telnet host succeeds!
    ui.open_editor(Some(switch.clone()));
    assert_eq!(c.protocol.selected(), 2);
    assert_eq!(ui.login_command_text(), "show version");
    c.login_command
        .buffer()
        .set_text("show version\nshow interfaces");
    c.save.emit_clicked();
    until("updated telnet host", || {
        !c.hosts.editing_page()
            && c.cards.borrow().iter().any(|h| {
                h["id"] == switch["id"] && h["loginCommand"] == "show version\nshow interfaces"
            })
    });

    // 4. Create mosh host with jump host: verify Telnet excluded from jump candidates, mosh+jump hint, tmux disables startup.
    c.hosts.add.emit_clicked();
    let jump_ids: Vec<String> = c
        .keys
        .jump_candidates
        .borrow()
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    assert!(jump_ids.contains(&prod["id"].as_str().unwrap().to_owned()));
    assert!(!jump_ids.contains(&switch["id"].as_str().unwrap().to_owned()));
    c.name.set_text("App Node");
    c.group.set_text("Production");
    c.protocol.set_selected(1);
    c.address.set_text("app.invalid");
    c.user.set_text("deploy");
    c.port.set_text("2222");
    c.keys.jump.set_selected(1);
    assert!(c.mosh_jump_hint.is_visible());
    c.remote.enable.set_active(true);
    assert!(!c.startup_command.is_sensitive());
    c.remote.enable.set_active(false);
    assert!(c.startup_command.is_sensitive());
    c.forward_ports.set_text("5173, 8080");
    c.login_command.buffer().set_text("cd /srv/app\nls -la");
    capture(&ui, &dir, "editor-mosh.png");
    c.save.emit_clicked();
    until("saved mosh host", || {
        !c.hosts.editing_page() && c.cards.borrow().iter().any(|h| h["name"] == "App Node")
    });

    // 5. Screenshot responsive 3-col (wide), 1-col (narrow), and dark theme Hosts page!
    ui.window.set_default_size(1280, 760);
    until("wide 3-col hosts", || c.hosts.columns.get() == 3);
    let inline = || {
        c.hosts
            .filter
            .parent()
            .unwrap()
            .downcast::<gtk::Box>()
            .unwrap()
            .orientation()
            == gtk::Orientation::Horizontal
    };
    until("search beside actions", inline);
    capture(&ui, &dir, "hosts-wide.png");
    let card_height = |name: &str| {
        find_widget::<gtk::Label>(c.hosts.sections.upcast_ref(), &|l| l.text() == name)
            .and_then(|l| l.ancestor(gtk::Button::static_type()))
            .and_then(|b| b.parent())
            .unwrap()
            .height()
    };
    assert!(card_height("App Node") > 0);
    assert_eq!(card_height("Core Switch"), card_height("App Node"));
    // A keyboard menu can bring the window back to the foreground.
    // Refreshing an unchanged source must keep its anchor alive.
    let more = find_widget::<gtk::MenuButton>(c.hosts.sections.upcast_ref(), &|_| true).unwrap();
    let menu = more
        .popover()
        .unwrap()
        .downcast::<gtk::PopoverMenu>()
        .unwrap();
    assert!(more.grab_focus());
    more.popup();
    until("host menu mapped", || menu.is_mapped());
    ui.reload_sources();
    until("unchanged sources", || {
        ui.listing.get().is_none() && c.hosts.shells_listing.get().is_none()
    });
    assert!(menu.is_mapped() && more.is_ancestor(&c.hosts.sections));
    // A real change must wait for the menu and then reach the list.
    ui.request(json!({
        "op":"saveHost", "name":"Added while open", "user":"dev",
        "address":"new.invalid", "protocol":"ssh", "port":22, "auth":"password"
    }))
    .unwrap();
    ui.reload_sources();
    until("changed source", || {
        ui.listing.get().is_none()
            && c.cards
                .borrow()
                .iter()
                .any(|h| h["name"] == "Added while open")
    });
    assert!(menu.is_mapped() && more.is_ancestor(&c.hosts.sections));
    menu.popdown();
    until("show queued host", || {
        find_widget::<gtk::Label>(c.hosts.sections.upcast_ref(), &|l| {
            l.text() == "Added while open"
        })
        .is_some()
    });

    ui.patch(json!({"theme": "dark"}));
    until("dark theme", || adw::StyleManager::default().is_dark());
    capture(&ui, &dir, "hosts-dark.png");
    ui.patch(json!({"theme": "light"}));
    until("light theme", || !adw::StyleManager::default().is_dark());

    ui.window.set_default_size(460, 720);
    until("narrow 1-col hosts", || c.hosts.columns.get() == 1);
    until("search under actions", || !inline());
    capture(&ui, &dir, "hosts-narrow.png");
    ui.window.set_default_size(1280, 760);
    until("restore wide", || c.hosts.columns.get() == 3);

    // 6. Save conflict side-by-side comparison UI: Refresh -> Keep current changes + Use saved details.
    let latest_prod = c
        .cards
        .borrow()
        .iter()
        .find(|h| h["id"] == prod["id"])
        .unwrap()
        .clone();
    ui.open_editor(Some(latest_prod.clone()));
    assert!(c.clear.is_visible());
    c.clear.set_active(true);
    // Mutate Prod Bastion in background via saveHost to advance its revision.
    let bump = json!({
        "op": "saveHost",
        "source": "saved",
        "id": latest_prod["id"],
        "revision": latest_prod["revision"],
        "name": "Prod Bastion Remote",
        "group": "Core",
        "address": "bastion.invalid",
        "user": "ops",
        "port": 22,
        "protocol": "ssh",
        "auth": "password",
        "tmux": false,
    });
    ui.request(bump).unwrap();
    let wait_for_write = |name: &str| {
        ui.request_hosts_data();
        until("background host update", || {
            ui.listing.get().is_none() && c.cards.borrow().iter().any(|h| h["name"] == name)
        });
    };
    wait_for_write("Prod Bastion Remote");
    c.name.set_text("Prod Bastion Draft");
    ui.window.set_default_size(760, 420);
    let editor = c
        .conflict_box
        .ancestor(gtk::ScrolledWindow::static_type())
        .and_downcast::<gtk::ScrolledWindow>()
        .unwrap();
    let scroll = editor.vadjustment();
    until("scrollable editor", || {
        editor.height() < 420 && scroll.upper() > scroll.page_size()
    });
    scroll.set_value(0.);
    c.save.emit_clicked();
    until("conflict box shown", || {
        c.conflict_blocked.get() && !c.save.is_sensitive() && seen(&editor, &c.conflict_box)
    });
    let refresh_label = tr("Refresh", "刷新");
    let refresh = find_widget::<gtk::Button>(c.conflict_box.upcast_ref(), &|b| {
        b.label().is_some_and(|t| t == refresh_label)
    })
    .unwrap();
    scroll.set_value(0.);
    refresh.emit_clicked();
    let keep_label = tr("Keep current changes", "保留当前修改");
    until("conflict comparison rendered", || {
        find_widget::<gtk::Button>(c.conflict_box.upcast_ref(), &|b| {
            b.label().is_some_and(|t| t == keep_label)
        })
        .is_some_and(|b| seen(&editor, &b))
    });
    ui.window.set_default_size(1280, 760);
    let mut conflict_texts = Vec::new();
    all_labels(c.conflict_box.upcast_ref(), &mut conflict_texts);
    assert!(
        conflict_texts
            .iter()
            .any(|t| t.contains("Prod Bastion Remote")),
        "{conflict_texts:?}"
    );
    capture(&ui, &dir, "editor-conflict.png");

    let keep_btn = find_widget::<gtk::Button>(c.conflict_box.upcast_ref(), &|b| {
        b.label().is_some_and(|t| t == keep_label)
    })
    .unwrap();
    keep_btn.emit_clicked();
    assert!(!c.conflict_blocked.get() && c.save.is_sensitive());
    assert_eq!(c.name.text(), "Prod Bastion Draft");
    assert_eq!(c.group.text(), "Core");
    assert!(c.clear.is_active());
    assert!(
        !conflict_texts
            .iter()
            .any(|t| t.contains("ops@bastion.invalid"))
    );
    c.save.emit_clicked();
    until("rebased draft saved", || {
        !c.hosts.editing_page()
            && c.cards
                .borrow()
                .iter()
                .any(|h| h["id"] == prod["id"] && h["name"] == "Prod Bastion Draft")
    });

    // Also test "Use saved details" path on a second conflict.
    let rebased = c
        .cards
        .borrow()
        .iter()
        .find(|h| h["id"] == prod["id"])
        .unwrap()
        .clone();
    assert_eq!(rebased["passwordSaved"], false);
    ui.open_editor(Some(rebased.clone()));
    let bump2 = json!({
        "op": "saveHost",
        "source": "saved",
        "id": rebased["id"],
        "revision": rebased["revision"],
        "name": "Prod Bastion Latest",
        "group": "Infra",
        "address": "bastion.invalid",
        "user": "ops",
        "port": 22,
        "protocol": "ssh",
        "auth": "password",
        "tmux": false,
    });
    ui.request(bump2).unwrap();
    wait_for_write("Prod Bastion Latest");
    c.name.set_text("Discarded Draft");
    c.save.emit_clicked();
    until("second conflict shown", || c.conflict_blocked.get());
    let refresh2 = find_widget::<gtk::Button>(c.conflict_box.upcast_ref(), &|b| {
        b.label().is_some_and(|t| t == refresh_label)
    })
    .unwrap();
    refresh2.emit_clicked();
    let load_label = tr("Use saved details", "使用已保存的内容");
    until("second comparison shown", || {
        find_widget::<gtk::Button>(c.conflict_box.upcast_ref(), &|b| {
            b.label().is_some_and(|t| t == load_label)
        })
        .is_some()
    });
    let load_btn = find_widget::<gtk::Button>(c.conflict_box.upcast_ref(), &|b| {
        b.label().is_some_and(|t| t == load_label)
    })
    .unwrap();
    load_btn.emit_clicked();
    assert_eq!(c.name.text(), "Prod Bastion Latest");
    assert_eq!(c.group.text(), "Infra");
    assert!(!c.conflict_blocked.get());

    // 7. A list that arrives while a host is edited doesn't drop its deleted jump host.
    c.hosts.back.emit_clicked();
    let card = |name: &str| {
        let cards = c.cards.borrow();
        cards.iter().find(|h| h["name"] == name).cloned()
    };
    ui.request_hosts_data();
    until("latest hosts", || card("Prod Bastion Latest").is_some());
    let mut gone = card("Prod Bastion Latest").unwrap();
    gone["op"] = "deleteHost".into();
    ui.request(gone).unwrap();
    ui.request_hosts_data();
    until("jump host deleted", || {
        card("Prod Bastion Latest").is_none()
    });
    ui.open_editor(card("App Node"));
    let deleted = c.keys.jump.selected();
    assert!(c.keys.has_jump());
    ui.request_hosts_data();
    until("hosts listed while editing", || ui.listing.get().is_none());
    assert_eq!(c.keys.jump.selected(), deleted);
    assert_eq!(c.keys.selected_jump_id(), prod["id"].as_str().unwrap());
    c.save.emit_clicked();
    assert_eq!(c.invalid.text(), message("jumpMissing"));
    assert!(c.invalid.is_visible());
    ui.request_hosts_data();
    until("hosts listed again", || ui.listing.get().is_none());
    assert!(c.invalid.is_visible(), "the same choice in a new list");
    c.keys.jump.set_selected(0);
    assert!(!c.invalid.is_visible());

    ui.cancel_editor();
    let removed = card("App Node").unwrap();
    ui.open_editor(Some(removed.clone()));
    c.keys.jump.set_selected(0);
    c.name.set_text("New node");
    let mut delete = removed.clone();
    delete["op"] = "deleteHost".into();
    ui.request(delete).unwrap();
    ui.request_hosts_data();
    until("node removed", || {
        ui.listing.get().is_none() && card("App Node").is_none()
    });
    c.save.emit_clicked();
    until("deleted while editing", || c.conflict_blocked.get());
    find_widget::<gtk::Button>(c.conflict_box.upcast_ref(), &|b| {
        b.label().is_some_and(|t| t == refresh_label)
    })
    .unwrap()
    .emit_clicked();
    until("offer new host", || ui.listing.get().is_none());
    until("beside the buttons", || {
        seen(&editor, &c.conflict_box) && c.save.is_mapped()
    });
    capture(&ui, &dir, "editor-missing.png");
    find_widget::<gtk::Button>(c.conflict_box.upcast_ref(), &|b| {
        b.label()
            .is_some_and(|t| t == tr("Save as new host", "另存为新主机"))
    })
    .unwrap()
    .emit_clicked();
    assert!(c.editing.borrow().is_none() && c.name.text() == "New node");
    c.save.emit_clicked();
    until("new id", || {
        card("New node").is_some_and(|h| h["id"] != removed["id"])
    });

    jump_refresh(&ui);
    editor_refresh(&ui);

    // 8. A session that is closed or comes back leaves an open page alone. The cards count it.
    ui.open_target(None, None);
    until("second shell", || {
        ui.panes.borrow().len() == 2 && ui.pane().screen.context().is_some()
    });
    let second = ui.pane().focus.get().view;
    ui.show_hosts();
    let counted = |n: usize| {
        let mut texts = Vec::new();
        all_labels(c.hosts.sections.upcast_ref(), &mut texts);
        let (en, zh) = (format!("{n} session"), format!("{n} 个会话"));
        texts.iter().any(|t| t.starts_with(&en) || t.contains(&zh))
    };
    until("two sessions", || counted(2));
    ui.unconfirmed_close(second, json!({"op":"close","view":second}));
    until("closed behind the page", || ui.panes.borrow().len() == 1);
    assert!(c.form.is_visible() && counted(1) && ui.pane().focus.get().view != second);
    ui.open_editor(None);
    c.name.set_text("Kept");
    ui.request(json!({"op":"undo","view":second})).unwrap();
    until("back behind the form", || ui.panes.borrow().len() == 2);
    assert!(c.hosts.editing_page() && c.name.text() == "Kept");
    // The page waits for a list that is being read, and is drawn with it.
    ui.request_hosts_data();
    ui.show_browse_page();
    until("list read", || ui.listing.get().is_none());
    assert!(counted(2));
    c.hosts.back.emit_clicked();
    until("the session that was left", || {
        ui.pane().screen.context().is_some()
    });

    // A server that accepts the socket but sends no banner leaves time
    // to cancel without racing an authentication or a timeout.
    let stalled = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let local = ui.pane().focus.get().view;
    ui.show_hosts();
    until("host editor available", || ui.listing.get().is_none());
    ui.open_editor(None);
    c.address
        .set_text(&std::net::Ipv4Addr::LOCALHOST.to_string());
    c.user.set_text("test");
    c.port
        .set_text(&stalled.local_addr().unwrap().port().to_string());
    c.connect.emit_clicked();
    until("cancellable connection", || {
        ui.pane().hint.cancel.is_mapped()
            && ui.pane().focus.get().view != local
            && ui.pane().focus.get().attempt != 0
    });
    let connection = ui.pane().focus.get().view;
    ui.pane().hint.cancel.emit_clicked();
    until("connection stopped", || {
        !ui.pane().hint.cancel.is_mapped()
            && ui
                .panes
                .borrow()
                .iter()
                .all(|p| p.view != connection || p.session["stage"] == "disconnected")
    });
    drop(stalled);
    if ui.panes.borrow().iter().any(|p| p.view == connection) {
        ui.close(connection);
    }
    until("original local sessions", || ui.panes.borrow().len() == 2);
    ui.select(local);

    // The last shell can exit while a host is being edited.
    ui.close(second);
    until("one shell", || ui.panes.borrow().len() == 1);
    let last = ui.pane().focus.get().view;
    ui.show_hosts();
    until("hosts again", || ui.listing.get().is_none());
    ui.open_editor(None);
    c.name.set_text("Unsaved");
    ui.close(last);
    until("last exit", || ui.panes.borrow().is_empty());
    assert!(!ui.closing.get() && c.hosts.editing_page() && c.name.text() == "Unsaved");
    assert_eq!(ui.pane().focus.get().view, 0);
    ui.show_browse_page();
    c.hosts.back.emit_clicked();
    until("replacement shell", || {
        ui.pane().focus.get().view != 0 && ui.pane().screen.focus().is_some()
    });

    // An unsupported default is still a remote tab. An explicit local card
    // must not try that default, even before the shell list arrives.
    ui.patch(json!({"defaultShell":{"sshConfig":"far"},"defaultHostName":"original"}));
    until("remote default", || ui.settings.ready());
    ui.open_pane(None);
    until("unsupported configuration", || {
        ui.pane().hint.action.is_visible()
    });
    let remote = ui.pane().focus.get().view;
    assert!(
        ui.panes
            .borrow()
            .iter()
            .any(|p| p.view == remote && p.group.is_some() && p.row.title() == "far")
    );
    assert_eq!(
        ui.pane().hint.action.label().as_deref(),
        Some(tr("Reconnect", "重新连接"))
    );
    capture(&ui, &dir, "unavailable.png");
    ui.open_target(None, Some(""));
    until("explicit local shell", || {
        ui.pane().screen.context().is_some()
    });
    assert_ne!(ui.pane().focus.get().view, remote);

    ui.patch(json!({"defaultShell":{"host":"removed"},"defaultHostName":"Build"}));
    until("saved default", || ui.settings.ready());
    ui.show_settings();
    until("missing default", || {
        ui.settings.ready() && ui.settings.dialog.is_mapped()
    });
    let choice = find_widget::<adw::ComboRow>(ui.settings.dialog.upcast_ref(), &|row| {
        row.title() == tr("Open by default", "默认打开")
    })
    .unwrap();
    let item = choice
        .selected_item()
        .and_downcast::<gtk::StringObject>()
        .unwrap();
    assert!(item.string().contains("Build"));
    until("default control visible", || {
        let Some(rect) = choice.compute_bounds(&ui.window) else {
            return false;
        };
        ui.window
            .pick(
                rect.center().x().into(),
                rect.center().y().into(),
                gtk::PickFlags::DEFAULT,
            )
            .is_some_and(|w| w == choice || w.is_ancestor(&choice))
    });
    capture(&ui, &dir, "missing-default.png");
    ui.settings.dialog.close();
    until("settings closed", || ui.window.visible_dialog().is_none());
    let local = ui.pane().focus.get().view;
    ui.open_pane(None);
    until("missing host opens local shell", || {
        ui.pane().focus.get().view != local && ui.pane().screen.context().is_some()
    });
    capture(&ui, &dir, "fallback.png");
    ui.shutdown();
    until("shutdown", || ui.host.drained());
}

#[test]
#[ignore = "requires a disposable account, compositor and SSH server"]
fn upload_clipboard() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let user = env::var("MOKE_TEST_USER").unwrap();
    let secret = fs::read_to_string(dir.join("password")).unwrap();
    let fingerprint = fs::read_to_string(dir.join("fingerprint")).unwrap();
    let port = env::var("MOKE_TEST_PORT").unwrap().parse::<u16>().unwrap();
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
    let screen = &ui.pane().screen;
    until("shell", || screen.context().is_some());
    ui.show_hosts();
    let c = &ui.controls;
    until("host list", || c.hosts.add.is_sensitive());
    c.hosts.add.emit_clicked();
    c.address
        .set_text(&std::net::Ipv4Addr::LOCALHOST.to_string());
    c.user.set_text(&user);
    c.port.set_text(&port.to_string());
    until("connect", || c.connect.is_sensitive());
    c.connect.emit_clicked();
    until("fingerprint", || {
        ui.pane().login.question.get().is_some() && ui.pane().login.detail.is_visible()
    });
    assert!(ui.pane().login.detail.text().contains(fingerprint.trim()));
    ui.pane().login.answer.emit_clicked();
    until("password", || {
        ui.pane().login.password.is_visible() && ui.pane().login.answer.is_sensitive()
    });
    ui.pane().login.password.set_text(&secret);
    ui.pane().login.answer.emit_clicked();
    until("remote prompt", || {
        screen.context().is_some() && !screen.output().trim().is_empty()
    });
    let shape = (screen.width(), screen.height());
    let path = dir.join("中文 sample.txt");
    fs::write(&path, "sample").unwrap();
    let offer = |paths: &[gio::File]| {
        let files = gdk::FileList::from_array(paths);
        let files = gdk::ContentProvider::for_value(&files.to_value());
        let text = gdk::ContentProvider::for_value(&path.to_str().unwrap().to_value());
        screen
            .clipboard()
            .set_content(Some(&gdk::ContentProvider::new_union(&[files, text])))
            .unwrap();
        screen.paste(None);
    };
    let bar = &ui.pane().uploads.body;
    let decide = |primary| {
        let buttons = bar.last_child().unwrap();
        let button = if primary {
            buttons.last_child()
        } else {
            buttons.first_child()
        };
        button
            .unwrap()
            .downcast::<gtk::Button>()
            .unwrap()
            .emit_clicked();
    };
    let batch: Vec<_> = (1..=7)
        .map(|i| {
            let item = dir.join(format!("sample {i}.txt"));
            fs::write(&item, "sample").unwrap();
            gio::File::for_path(item)
        })
        .collect();
    offer(&batch);
    until("upload preview", || bar.is_visible());
    let f = ui.pane().focus.get();
    ui.cover(true);
    ui.cover(false);
    assert_eq!(ui.pane().focus.get(), f);
    assert_eq!(ui.upload_state(f.view), "asking");
    capture(&ui, &dir, "upload.png");
    assert_eq!(shape, (screen.width(), screen.height()));
    assert!(screen.has_focus() && !screen.output().contains(path.to_str().unwrap()));
    decide(false);
    until("cancel", || !bar.is_visible());
    offer(&[gio::File::for_path(&path)]);
    until("confirm", || bar.is_visible());
    decide(true);
    until("remote path", || {
        screen.output().contains("/tmp/moke-terminal-")
    });
    assert!(!screen.output().contains(path.to_str().unwrap()));
    capture(&ui, &dir, "inserted.png");
    let clear_line = || {
        ui.pane().handle_key(
            ui.pane().focus.get(),
            VtInput::Character {
                scalar: 117,
                physical: true,
                modifiers: 4,
            },
        );
    };
    clear_line();
    until("clear", || !screen.output().contains("/tmp/moke-terminal-"));
    let picture = dir.join("upload.png");
    let finish = hold_picture(&ui, &picture);
    ui.cover(true);
    assert!(!ui.pane().has_picture());
    ui.cover(false);
    assert_eq!(ui.pane().focus.get(), f);
    finish();
    until("insert after uncovering", || {
        screen.output().contains(".png") && !bar.is_visible()
    });
    clear_line();
    until("clear picture", || {
        !screen.output().contains("/tmp/moke-terminal-")
    });

    let finish = hold_picture(&ui, &picture);
    ui.show_hosts();
    until("hosts open", || {
        c.form.is_visible() && ui.listing.get().is_none()
    });
    assert!(!ui.pane().has_picture());
    finish();
    until("upload behind hosts", || ui.upload_state(f.view) == "sent");
    c.hosts.back.emit_clicked();
    until("uninserted upload", || {
        screen.context().is_some() && bar.is_visible()
    });
    assert_ne!(ui.pane().focus.get().binding, f.binding);
    assert_eq!(ui.upload_state(f.view), "sent");
    assert!(!screen.output().contains("/tmp/moke-terminal-"));
    capture(&ui, &dir, "upload-after-hosts.png");
    decide(false);
    until("dismiss receipt", || !bar.is_visible());

    let texture = gdk::Texture::from_file(&gio::File::for_path(dir.join("upload.png"))).unwrap();
    screen.preedit("text");
    assert!(
        ui.pane()
            .receive_offer(ui.pane().focus.get(), content::Offer::Picture(texture))
    );
    until("manual insertion", || {
        bar.is_visible()
            && bar
                .first_child()
                .unwrap()
                .downcast::<gtk::Label>()
                .unwrap()
                .text()
                .contains(tr("Uploaded", "已上传"))
    });
    capture(&ui, &dir, "manual.png");
    screen.preedit("");
    decide(true);
    until("remote picture", || {
        screen.output().contains(".png") && !bar.is_visible()
    });
    assert!(!screen.output().contains(dir.to_str().unwrap()));

    // A failed upload can arrive before the disconnect snapshot.
    let failed = json!({"state":"failed","token":101,"code":"disconnected",
        "title":message("upload.disconnected"),"dismiss":tr("Close","关闭"),"button":tr("Retry","重试"),"action":"confirm"});
    ui.upload_event(ui.pane().focus.get().view, &failed);
    let buttons = || bar.last_child().unwrap().observe_children().n_items();
    assert_eq!(buttons(), 2);
    clear_line();
    enter(&ui, "exit");
    until("disconnected", || ui.pane().hint.action.is_visible());
    assert!(bar.is_visible());
    assert_eq!(buttons(), 1);
    capture(&ui, &dir, "interrupted.png");
    ui.pane().hint.action.emit_clicked();
    until("new login", || {
        ui.pane().login.password.is_visible() && ui.pane().login.answer.is_sensitive()
    });
    assert!(!bar.is_visible());
    ui.pane().login.password.set_text(&secret);
    ui.pane().login.answer.emit_clicked();
    until("retry available", || {
        screen.context().is_some() && bar.is_visible()
    });
    assert_eq!(buttons(), 2);
    capture(&ui, &dir, "retry.png");
    ui.shutdown();
}

fn jump_refresh(ui: &Rc<Window>) {
    let c = &ui.controls;
    let saved = c.cards.borrow().clone();
    let target =
        json!({"id":"target","auth":"password","address":"node.invalid","port":22,"user":"ops"});
    let mut via =
        json!({"id":"via","auth":"password","address":"old.invalid","port":22,"user":"ops"});
    for original in [None, Some(target.clone())] {
        c.cards.replace(vec![target.clone(), via.clone()]);
        ui.open_editor(original.clone());
        let index = c
            .keys
            .jump_candidates
            .borrow()
            .iter()
            .position(|(id, _)| id == "via")
            .unwrap();
        c.keys.jump.set_selected(index as u32 + 1);
        c.change.set_text("typed");
        via["port"] = (via["port"].as_u64().unwrap() + 1).into();
        c.conflict_refreshing.set(true);
        ui.hosts(&json!({"status":"ok","data":{"hosts":[target,via]}}));
        if original.is_some() {
            assert!(c.conflict_blocked.get());
            ui.keep_draft(original);
        }
        assert!(c.change.text().is_empty() && c.invalid.is_visible());
        assert_eq!(c.keys.selected_jump_id(), "via");
        ui.cancel_editor();
    }
    c.cards.replace(saved);
}

fn editor_refresh(ui: &Rc<Window>) {
    let c = &ui.controls;
    let keys = &c.keys;
    ui.open_editor(None);
    keys.auth.set_selected(1);
    until("initial keys", || keys.pending.get().is_none());
    let generate = |name: &str| {
        let cmd = json!({"op":"saveKey","name":name,"method":"ed25519"});
        let request = ui
            .secret_command(cmd, &[("passphrase", ""), ("pem", "")])
            .unwrap();
        keys.pending.set(Some((request, keys::Action::Add)));
        until("key generated", || keys.pending.get().is_none());
        keys.records
            .borrow()
            .iter()
            .find(|k| k["name"] == name)
            .unwrap()
            .clone()
    };
    let first = generate("First");
    let local = generate("Local");
    let old_list = json!({"status":"ok","data":{"keys":[first,local]}});
    let other = generate("Other");
    let mut original = json!({"id":"target","auth":"key","keyId":first["id"],"name":"Original","address":"node.invalid","port":22,"user":"ops"});
    let mut latest = original.clone();
    latest["keyId"] = other["id"].clone();
    let choose = |key: &Value| {
        let i = keys
            .records
            .borrow()
            .iter()
            .position(|k| k["id"] == key["id"])
            .unwrap();
        keys.choose.set_selected(i as u32);
    };
    // A key that was refused stays so when the keys are listed again.
    ui.open_editor(Some(original.clone()));
    until("refused key", || keys.pending.get().is_none());
    choose(&local);
    ui.host_error("keyMissing");
    ui.reload_editor_keys();
    until("keys listed again", || keys.pending.get().is_none());
    assert!(c.invalid.is_visible());
    choose(&first);
    assert!(!c.invalid.is_visible());
    for keep in [true, false] {
        ui.open_editor(Some(original.clone()));
        until("initial key selected", || keys.pending.get().is_none());
        // Reproduce the cached list from before the other editor added its key.
        ui.key_result(keys::Action::List, &old_list);
        c.name.set_text("Local name");
        if keep {
            ui.keep_draft(Some(latest.clone()));
        } else {
            ui.open_editor(Some(latest.clone()));
        }
        until("reloaded keys", || keys.pending.get().is_none());
        assert_eq!(
            keys.selected().map(|k| k["id"].clone()),
            Some(other["id"].clone())
        );
        let mut command = json!({});
        keys.apply(&mut command, false).unwrap();
        assert_eq!(command["keyId"], other["id"]);
    }
    ui.open_editor(Some(original.clone()));
    until("local choice", || keys.pending.get().is_none());
    choose(&local);
    ui.keep_draft(Some(latest));
    until("local choice kept", || keys.pending.get().is_none());
    assert_eq!(keys.selected().unwrap()["id"], local["id"]);
    ui.open_editor(None);
    keys.auth.set_selected(1);
    until("switch to key", || keys.pending.get().is_none());
    choose(&local);
    keys.auth.set_selected(0);
    assert_eq!(ui.review_host(&Value::Null, false)["ask"], false);
    ui.open_editor(Some(original.clone()));
    c.protocol.set_selected(2);
    c.startup_command.set_text("exec bash");
    ui.keep_draft(Some(original.clone()));
    c.protocol.set_selected(0);
    until("key after switching back", || keys.pending.get().is_none());
    assert_eq!(keys.auth.selected(), 1);
    assert_eq!(keys.selected().unwrap()["id"], first["id"]);
    assert_eq!(c.startup_command.text(), "exec bash");
    original["auth"] = "unsupported".into();
    ui.cancel_editor();
    ui.open_editor(Some(original));
    assert!(!c.hosts.editing_page());
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn backup_session() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = sidebar::window(&dir);
    until("local shell", || ui.pane().screen.context().is_some());
    backup::exercise(&ui, &dir);
    ui.shutdown();
    until("shutdown", || !ui.window.is_mapped());
}

#[test]
#[ignore = "requires an isolated desktop with the file inspector enabled"]
fn file_inspector() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = sidebar::window(&dir);
    sidebar::shell(&ui, true, "");
    files::exercise(&ui, &dir);
    ui.shutdown();
    until("shutdown", || !ui.window.is_mapped());
}

#[test]
#[ignore = "requires a disposable desktop with the file inspector enabled"]
fn file_actions() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = sidebar::window(&dir);
    sidebar::shell(&ui, true, "");
    files::actions(&ui, &dir);
    ui.shutdown();
    until("shutdown", || !ui.window.is_mapped());
}
