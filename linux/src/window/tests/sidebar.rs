// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the list of sessions tells while the user looks at another one.
use super::*;

pub(super) fn window(dir: &Path) -> Rc<Window> {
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
pub(super) fn shell(ui: &Rc<Window>, first: bool, command: &str) -> u64 {
    if !first {
        ui.open_pane(None);
    }
    until("shell", || {
        ui.pane().screen.context().is_some() && !ui.pane().screen.output().trim().is_empty()
    });
    enter(ui, "printf 'at %s\\n' work");
    until("prompt", || ui.pane().screen.output().contains("at work"));
    if !command.is_empty() {
        enter(ui, command);
        // What the terminal shows of the command itself is no news.
        let (echoed, over) = (Rc::new(Cell::new(false)), Duration::from_millis(300));
        let flag = echoed.clone();
        glib::timeout_add_local_once(over, move || flag.set(true));
        until("echo", || echoed.get());
    }
    ui.pane().focus.get().view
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
    assert_eq!(ui.pane().focus.get().view, views[0]);
    until("seen", || shows(0, "none", ""));
    assert_ne!(button.tooltip_text().as_deref(), Some(tip));
    // Nothing else needs the user, so it stays where it is.
    ui.next_waiting();
    assert_eq!(ui.pane().focus.get().view, views[0]);
    ui.shutdown();
    until("stopped", || ui.host.drained());
}

/// While nobody can see the terminal, nothing is drawn, and what happens there is news.
#[test]
#[ignore = "requires an isolated Wayland session"]
fn session_out_of_sight() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = window(&dir);
    let view = shell(&ui, true, "seq 200; printf 'the %s\\n' end");
    let mark = || ui.panes.borrow()[0].session["mark"].clone();
    until("output", || ui.pane().screen.output().contains("the end"));

    ui.window.present();
    until("in front", || ui.window.is_active());
    enter(&ui, "sleep 1; printf '\\007'; echo ra''ng");
    ui.show_hosts();
    until("news behind the form", || mark() == "attention");
    ui.cancel_form();
    ui.pane().refresh();
    ui.restore_page_focus();
    until("seen", || mark() == "none");
    until("drawn again", || ui.pane().screen.output().contains("rang"));
    until("takes input", || ui.pane().screen.context().is_some());

    // The place in the history is the same afterwards.
    until("presented", || ui.pane().screen.presented().is_some());
    let page = ui.pane().screen.history_page().unwrap();
    ui.pane().page(2 * page);
    until("scrolled", || !ui.pane().screen.output().contains("rang"));
    let before = ui.pane().screen.output();
    let workspace = |name: &str| {
        let mut command = std::process::Command::new("swaymsg");
        let done = command.args(["-q", "workspace", name]).status();
        assert!(done.unwrap().success());
    };
    workspace("elsewhere");
    until("away", || !ui.pane().has_picture());
    workspace("1");
    until("back", || ui.pane().has_picture());
    until("same place", || ui.pane().screen.output() == before);
    until("presented again", || ui.pane().screen.presented().is_some());
    ui.pane().page(-4 * page);
    until("at the end", || ui.pane().screen.output().contains("rang"));

    enter(
        &ui,
        "for i in $(seq 40); do echo $i; sleep 0.1; done; printf '\\007'; echo do''ne",
    );
    workspace("elsewhere");
    until("away again", || !ui.pane().has_picture());
    let last = ui.pane().screen.output();
    until("bell", || mark() == "attention");
    assert_eq!(ui.pane().screen.output(), last, "nothing is drawn");
    workspace("1");
    until("seen again", || mark() == "none");
    until("all of it", || ui.pane().screen.output().contains("done"));
    assert_eq!(ui.pane().focus.get().view, view);
    ui.shutdown();
    until("stopped", || ui.host.drained());
}

fn toast_above_hint(ui: &Window, dir: &Path, name: &str) {
    let bar = &ui.pane().hint.bar;
    let message = || {
        find_widget::<gtk::Widget>(ui.toast.upcast_ref(), &|w| {
            w.css_name() == "toast" && w.is_mapped()
        })
    };
    until("toast and notice", || {
        bar.is_mapped() && message().is_some()
    });
    capture(ui, dir, name);
    assert_eq!(bar.valign(), gtk::Align::End);
    let notice = bar.compute_bounds(&ui.window).unwrap();
    let toast = message().unwrap().compute_bounds(&ui.window).unwrap();
    assert!(toast.height() > 0. && notice.height() > 0.);
    assert!(
        toast.y() + toast.height() < notice.y(),
        "{name}: {toast:?} {notice:?}"
    );
}

/// What an attempt found out is told before the answer that it failed, and stays. One that never
/// began has only its reason to tell.
fn failures(ui: &Rc<Window>, dir: &Path) {
    let home = ui.pane().focus.get().view;
    let hint = &ui.pane().hint;
    let details = &ui.pane().details;
    let action = || hint.action.label().unwrap();
    let save = |name: &str, jump: &Value| {
        let address = std::net::Ipv4Addr::LOCALHOST.to_string();
        let host = json!({"op":"saveHost","name":name,"address":address,"port":1,"user":"u","jumpHostId":jump});
        ui.request(host).unwrap();
        ui.request_hosts_data();
        let find = || {
            let cards = ui.controls.cards.borrow();
            cards.iter().find(|c| c["name"] == name).cloned()
        };
        until("saved", || find().is_some());
        find().unwrap()
    };
    let hop = save("hop", &json!(""));
    let card = save("here", &hop["id"]);
    ui.open_pane(Some(card.clone()));
    let view = ui.pane().focus.get().view;
    let told = |code: &str| {
        let panes = ui.panes.borrow();
        let p = panes.iter().find(|p| p.view == view).unwrap();
        let hop = json!({"address":std::net::Ipv4Addr::LOCALHOST.to_string(),"port":1,"user":"u"});
        p.opening == 0 && hint.text.text() == concerning(&hop, message(code))
    };
    until("refused by the jump host", || told("jumpRefused"));
    assert!(details.is_visible());
    assert_eq!(action(), tr("Reconnect", "重新连接"));
    capture(ui, dir, "failed-jump.png");
    let mut state = ui
        .panes
        .borrow()
        .iter()
        .find(|p| p.view == view)
        .unwrap()
        .session
        .clone();
    for mut gone in [card, hop] {
        gone["op"] = "deleteHost".into();
        ui.request(gone).unwrap();
    }
    {
        let mut panes = ui.panes.borrow_mut();
        let p = panes.iter_mut().find(|p| p.view == view).unwrap();
        p.session["oldFingerprint"] = "old".into();
        p.session["newFingerprint"] = "new".into();
    }
    ui.restart(false);
    until("only why", || {
        hint.text.text() == message("session.missing") && !details.is_visible()
    });
    assert_eq!(action(), tr("Hosts", "主机"));
    // No server changes its key here, so what is told of that is made up, in the order it comes in.
    let id = ui.next();
    ui.panes
        .borrow_mut()
        .iter_mut()
        .find(|p| p.view == view)
        .unwrap()
        .opening = id;
    state["attempt"] = (state["attempt"].as_u64().unwrap() + 1).into();
    for (field, value) in [
        ("reason", "changed"),
        ("oldFingerprint", "old"),
        ("newFingerprint", "new"),
    ] {
        state[field] = value.into();
    }
    ui.receive(json!({"event":"session","view":view,"value":state}));
    ui.receive(json!({"id":id,"status":"error","code":"changed"}));
    assert_eq!(hint.text.text(), message("changed"));
    assert_eq!(action(), tr("Verify fingerprint", "核实指纹"));
    assert!(details.is_visible());
    let panes = ui.panes.borrow();
    let jump = panes.iter().find(|p| p.view == view).unwrap().session["jump"].clone();
    drop(panes);
    assert_eq!(jump, true, "the dialog names the hop");
    capture(ui, dir, "failed-changed.png");
    // With a live terminal, replies to an earlier clear may overtake
    // snapshots from either hop. Check every ordering and every prefix.
    let mut live = state.clone();
    live["phase"] = "ready".into();
    live["stage"] = "ready".into();
    live["reason"] = "".into();
    let mut target = live.clone();
    target["jump"] = false.into();
    target["oldFingerprint"] = "server".into();
    target["newFingerprint"] = "replacement".into();
    let mut retired = target.clone();
    retired.as_object_mut().unwrap().remove("oldFingerprint");
    retired.as_object_mut().unwrap().remove("newFingerprint");
    let snapshot = |value: &Value| ui.receive(json!({"event":"session","view":view,"value":value}));
    let clear = || {
        ui.pane().verify_change();
        let dialog = ui.pane().fingerprint_dialog.upgrade().unwrap();
        dialog.set_default_response(Some("clear"));
        let button = reachable(ui, &dialog);
        let before = ui.sequence.get();
        button.emit_clicked();
        let request = ui.sequence.get();
        assert!(request > before, "each comparison can submit its own clear");
        request
    };
    for warning in 0..4 {
        for withdrawal in 0..4 {
            for reply in 0..4 {
                if warning == withdrawal || warning == reply || withdrawal == reply {
                    continue;
                }
                snapshot(&live);
                let request = clear();
                let mut last = live.clone();
                for step in 0..4 {
                    if step == reply {
                        // Deliver the result synchronously on the UI thread. Ignore
                        // the later rejection from the disconnected test transport.
                        ui.receive(json!({"id":request,"status":"ok"}));
                        ui.retired.borrow_mut().insert(request);
                    } else {
                        if step == warning {
                            last = target.clone();
                        } else if step == withdrawal {
                            last = retired.clone();
                        } else {
                            last["title"] = "renamed".into();
                        }
                        snapshot(&last);
                    }
                    assert_eq!(
                        hint.bar.is_visible(),
                        last["oldFingerprint"].is_string(),
                        "warning {warning}, withdrawal {withdrawal}, reply {reply}, step {step}"
                    );
                }
            }
        }
    }
    snapshot(&live);
    ui.pane().verify_change();
    assert!(ui.pane().fingerprint_dialog.upgrade().is_some());
    snapshot(&target);
    until("obsolete comparison closed", || {
        ui.window.visible_dialog().is_none()
    });
    assert!(ui.pane().fingerprint_dialog.upgrade().is_none());
    assert!(hint.action.is_visible());
    capture(ui, dir, "live-key-replaced.png");
    // Hold the old reply while the new comparison is acted on.
    snapshot(&target);
    let pending = clear();
    ui.retired.borrow_mut().insert(pending);
    snapshot(&state);
    let second = clear();
    ui.receive(json!({"id":second,"status":"error","code":"busy"}));
    ui.retired.borrow_mut().insert(second);
    assert!(
        ui.messages
            .borrow()
            .iter()
            .filter_map(|m| m.upgrade())
            .any(|toast| toast.title().as_deref() == Some(message("busy")))
    );
    assert!(hint.action.is_visible());
    until("closed after clear", || {
        ui.window.visible_dialog().is_none()
    });
    toast_above_hint(ui, dir, "busy-disconnected.png");
    ui.close(view);
    until("closed", || {
        ui.panes.borrow().iter().all(|p| p.view != view)
    });
    ui.select(home);
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn session_sections() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = window(&dir);
    let first = shell(&ui, true, "");
    let second = shell(&ui, false, "sleep 2; printf '\\007'");
    // Two hosts can have the same address.
    let host = |id: &str| {
        let address = std::net::Ipv4Addr::LOCALHOST.to_string();
        let card =
            json!({"source":"saved","id":id,"revision":"r","address":address,"user":"u","port":1});
        ui.open_pane(Some(card));
        let view = ui.pane().focus.get().view;
        until("no such host", || {
            let panes = ui.panes.borrow();
            let pane = panes.iter().find(|p| p.view == view).unwrap();
            pane.session["stage"] == "disconnected"
        });
        view
    };
    failures(&ui, &dir);
    let (one, two) = (host("one"), host("two"));
    // The host is not there, so the way on is to the hosts.
    let hint = &ui.pane().hint;
    until("no way to connect", || hint.action.is_visible());
    assert_eq!(hint.text.text(), message("session.missing"));
    assert!(!ui.pane().details.is_visible());
    assert_eq!(hint.action.label().unwrap(), tr("Hosts", "主机"));
    toast_above_hint(&ui, &dir, "missing-host.png");
    hint.action.emit_clicked();
    assert!(ui.controls.form.is_visible());
    ui.select(first);
    let third = shell(&ui, false, "");
    // The lines that can be seen: the views, and the headings as 0.
    let lines = || {
        let rows = (0..).map_while(|i| ui.list.row_at_index(i));
        let panes = ui.panes.borrow();
        rows.filter(gtk::prelude::WidgetExt::is_visible)
            .map(|row| {
                let own = |p: &&Pane| *p.row.upcast_ref::<gtk::ListBoxRow>() == row;
                panes.iter().find(own).map_or(0, |p| p.view)
            })
            .collect::<Vec<_>>()
    };
    until("in sections", || {
        lines() == [0, first, third, second, 0, one, 0, two]
    });
    let order: Vec<_> = ui.panes.borrow().iter().map(|p| p.view).collect();
    assert_eq!(order, [first, third, second, one, two]);
    ui.select(one);
    let press = |index| {
        let row = ui.list.row_at_index(index).unwrap();
        ui.list.emit_by_name::<()>("row-activated", &[&row]);
    };
    press(0);
    assert_eq!(lines(), [0, 0, one, 0, two]);
    until("bell in there", || {
        let panes = ui.panes.borrow();
        let mut waiting = panes.iter().filter(|p| p.wants_user());
        waiting.any(|p| p.view == second)
    });
    capture(&ui, &dir, "sections-folded.png");
    // Going there shows it.
    ui.next_waiting();
    assert_eq!(ui.pane().focus.get().view, second);
    assert_eq!(lines(), [0, first, third, second, 0, one, 0, two]);
    assert_eq!(ui.list.selected_row().unwrap().index(), 3);
    capture(&ui, &dir, "sections.png");
    // The last session of this computer gives way to the one above it, not to a host.
    ui.close(second);
    until("still on this computer", || {
        lines() == [0, first, third, 0, one, 0, two]
    });
    assert_eq!(ui.pane().focus.get().view, third);
    // The next host in sight, not the one that is folded away.
    press(3);
    ui.select(two);
    ui.close(two);
    until("section gone", || lines() == [0, first, third, 0]);
    assert_eq!(ui.pane().focus.get().view, third);
    ui.close(one);
    until("only this computer", || lines() == [0, first, third]);
    // One that was deleted before the window was opened again has lost its name as well.
    ui.add_row(99, Some(&json!({"source":"saved","id":"gone","name":""})));
    let name = tr("Unavailable host", "主机不可用");
    assert!(labelled(ui.list.upcast_ref(), name).is_some());
    ui.remove(99);
    // An entry of the configuration can't be added in Hosts.
    let mut entry = json!({"source":"config","id":"gone","revision":"r","mode":"native"});
    entry["address"] = std::net::Ipv4Addr::LOCALHOST.to_string().into();
    ui.open_pane(Some(entry));
    until("no such entry", || {
        hint.text.text() == message("session.config.missing")
    });
    assert_ne!(hint.text.text(), message("session.missing"));
    assert_eq!(hint.action.label().unwrap(), tr("Hosts", "主机"));
    // The row left before the next sections event. A stale list must
    // not leave an empty heading while we wait.
    ui.sections(&json!([
        {"host":"","views":[first,third]},
        {"host":"one","views":[one],"remote":{"view":one,"state":"idle"}}
    ]));
    assert_eq!(lines(), [0, first, third, 0, ui.pane().focus.get().view]);
    // The remote member stands under the local heading. Its own host
    // still offers a list of remote sessions, without a second copy of it.
    use moke_desktop::layout::{Layout, Side};
    let remote = ui.pane().focus.get().view;
    let tree = Layout::single(first)
        .split(first, Side::Right, remote)
        .zoom(Some(remote));
    ui.tabs(&json!({"revision":100,"tabs":[tree,Layout::single(third)]}));
    for old in [99, 100] {
        ui.tabs(&json!({"revision":old,"tabs":[]}));
    }
    ui.sections(&json!([
        {"host":"","views":[first,remote,third]},
        {"host":"gone","views":[],"remote":{"view":remote,"state":"idle"}}
    ]));
    assert_eq!(lines(), [0, first, remote, third, 0, 0]);
    assert_eq!(ui.first_view(remote), first);
    assert_eq!(ui.neighbor(third, &json!({"tabClosed":true})), Some(remote));
    assert_eq!(
        ui.neighbor(remote, &json!({"tabClosed":false,"recipients":[first]})),
        Some(first)
    );
    ui.shutdown();
    until("stopped", || ui.host.drained());
}

/// The list goes along with the session on show until the user scrolls it, and marks no other one.
#[test]
#[ignore = "requires an isolated Wayland session"]
fn current_session_in_view() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = window(&dir);
    let first = shell(&ui, true, "");
    for _ in 0..16 {
        ui.open_pane(None);
    }
    let last = ui.pane().focus.get().view;
    let place = ui.list.adjustment().unwrap();
    let selected = || ui.list.selected_row().unwrap();
    // What of the row on show is out of sight.
    let hidden = || {
        let view = ui.list.parent().unwrap();
        let bounds = selected().compute_bounds(&view).unwrap();
        let (top, bottom) = (bounds.y(), bounds.y() + bounds.height());
        (-top).max(bottom - place.page_size() as f32)
    };
    let shows = |view: u64| ui.pane().focus.get().view == view && hidden() <= 0.5;
    until("the new one in view", || {
        place.upper() > place.page_size() && shows(last)
    });
    // Scrolling to the new row can finish before the shell has drawn
    // anything. Compare the list with all titles and the prompt in place.
    until("last prompt", || {
        ui.panes
            .borrow()
            .iter()
            .all(|p| p.session["stage"] == "ready")
            && ui.pane().screen.presented().is_some()
            && !ui.pane().screen.output().trim().is_empty()
    });
    capture(&ui, &dir, "current-in-view.png");
    let frames = |n: u32| {
        let clock = ui.window.frame_clock().unwrap();
        let end = clock.frame_counter() + i64::from(n);
        ui.window.queue_draw();
        until("frames", || {
            ui.window.queue_draw();
            clock.frame_counter() >= end
        });
    };
    place.set_value(0.);
    frames(2);
    // News of a session is no reason to take the list away from the user.
    ui.arrange();
    ui.pane().refresh();
    frames(3);
    assert_eq!(place.value(), 0.);
    // Nor is a row that changes its height in the very frame in which the user scrolls.
    let taller = ui.list.row_at_index(2).unwrap();
    for (from, to, margin) in [(0., 40., 12), (40., 0., 0)] {
        assert_eq!(place.value(), from);
        ui.cycle(false);
        ui.cycle(true);
        until("in view for the change", || shows(last));
        place.set_value(to);
        taller.set_margin_bottom(margin);
        frames(3);
        assert_eq!(place.value(), to);
    }
    // Who opens the list again looks for the session on show.
    ui.split.set_show_sidebar(false);
    frames(3);
    assert_eq!(place.value(), 0.);
    ui.split.set_show_sidebar(true);
    until("in view again", || shows(last));
    ui.cycle(false);
    until("around to the first", || shows(first));
    ui.cycle(true);
    until("back to the last", || shows(last));
    // Also in a frame in which the list was scrolled before that.
    ui.cycle(false);
    until("at the first", || shows(first));
    place.set_value(20.);
    ui.cycle(true);
    until("from there to the last", || shows(last));

    let row = selected();
    let other = ui.list.row_at_index(2).unwrap();
    other.child_focus(gtk::DirectionType::TabForward);
    assert!(other.has_focus() && !other.is_selected());
    assert_eq!(selected(), row);

    // Undo reuses the row that was selected when it left the list.
    ui.select(first);
    ui.unconfirmed_close(first, json!({"op":"close","view":first}));
    until("closed", || ui.last_closed() == Some(first));
    ui.request(json!({"op":"undo","view":first})).unwrap();
    until("reopened", || {
        ui.pane().focus.get().view == first && ui.pane().screen.has_focus()
    });
    for pane in ui.panes.borrow().iter() {
        assert_eq!(
            pane.row.state_flags().contains(gtk::StateFlags::SELECTED),
            pane.view == first
        );
    }
    // Inspecting another shell disables the window. The next keystroke
    // must reach the session that was left open without clicking again.
    ui.request_close(last);
    until("other session closed", || ui.last_closed() == Some(last));
    assert_eq!(ui.pane().focus.get().view, first);
    assert!(ui.pane().screen.has_focus());
    assert!(
        std::process::Command::new("wtype")
            .arg("kept-focus")
            .status()
            .unwrap()
            .success()
    );
    until("type after closing another session", || {
        ui.pane().screen.output().contains("kept-focus")
    });
    ui.shutdown();
    until("stopped", || ui.host.drained());
}
