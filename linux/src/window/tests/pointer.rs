// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the user does with a mouse and a touchpad, through a device of the compositor.
use super::*;
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
};

const RIGHT: u32 = 0x111;
const LEFT: u32 = 0x110;

/// A pointer over the unstable protocol of wlroots for virtual ones. It goes when this is dropped.
struct Mouse(UnixStream);

impl Mouse {
    const DEVICE: u32 = 5;

    fn new() -> Self {
        let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap());
        let socket = runtime.join(env::var_os("WAYLAND_DISPLAY").unwrap());
        let mut mouse = Self(UnixStream::connect(socket).unwrap());
        let timeout = Some(Duration::from_secs(10));
        mouse.0.set_read_timeout(timeout).unwrap();
        // The display is object 1. Ask for its registry and for word once all of that was told.
        mouse.send(1, 1, &[2]);
        mouse.send(1, 0, &[3]);
        let mut global = None;
        loop {
            let mut word = || {
                let mut bytes = [0; 4];
                mouse.0.read_exact(&mut bytes).unwrap();
                u32::from_ne_bytes(bytes)
            };
            let (object, head) = (word(), word());
            let body: Vec<u32> = (2..head >> 18).map(|_| word()).collect();
            if object == 3 {
                break;
            }
            let text: Vec<u8> = body.iter().skip(2).flat_map(|w| w.to_ne_bytes()).collect();
            if object == 2 && text.starts_with(b"zwlr_virtual_pointer_manager_v1\0") {
                global = Some(body[0]);
            }
        }
        let name = b"zwlr_virtual_pointer_manager_v1\0";
        let mut bind = vec![global.expect("virtual pointers"), name.len() as u32];
        bind.extend(
            name.chunks(4)
                .map(|c| u32::from_ne_bytes(c.try_into().unwrap())),
        );
        bind.extend([1, 4]);
        mouse.send(2, 0, &bind);
        mouse.send(4, 0, &[0, Self::DEVICE]);
        mouse
    }

    fn send(&mut self, object: u32, request: u32, body: &[u32]) {
        let head = (8 + 4 * body.len() as u32) << 16 | request;
        let words = [&[object, head], body].concat();
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_ne_bytes()).collect();
        self.0.write_all(&bytes).unwrap();
    }

    fn frame(&mut self, request: u32, body: &[u32]) {
        self.send(Self::DEVICE, request, body);
        self.send(Self::DEVICE, 4, &[]);
    }

    fn time() -> u32 {
        (glib::monotonic_time() / 1000) as u32
    }

    /// The window has to fill the only screen.
    fn go(&mut self, ui: &Window, (x, y): (u32, u32)) {
        let size = (ui.window.width() as u32, ui.window.height() as u32);
        self.frame(1, &[Self::time(), x, y, size.0, size.1]);
    }

    fn button(&mut self, button: u32, down: bool) {
        self.frame(2, &[Self::time(), button, down.into()]);
    }

    /// Two fingers push the page up and leave the pad, so it glides on. The times are those of a
    /// quick movement, however long this takes. GTK joins what comes within a frame, so `pause`.
    fn fling(&mut self, pause: impl Fn()) {
        let start = Self::time();
        for n in 0..6 {
            self.send(Self::DEVICE, 5, &[1]);
            self.frame(3, &[start + 8 * n, 0, (-10_i32 * 256) as u32]);
            pause();
        }
        self.send(Self::DEVICE, 5, &[1]);
        self.frame(6, &[start + 48, 0]);
    }
}

fn walk(root: &gtk::Widget, see: &mut impl FnMut(&gtk::Widget)) {
    see(root);
    let mut child = root.first_child();
    while let Some(widget) = child {
        walk(&widget, see);
        child = widget.next_sibling();
    }
}

fn menus(ui: &Window) -> Vec<gtk::PopoverMenu> {
    let mut found = Vec::new();
    walk(ui.window.upcast_ref(), &mut |w| {
        found.extend(
            w.downcast_ref::<gtk::PopoverMenu>()
                .filter(|m| m.is_visible())
                .cloned(),
        );
    });
    found
}

/// Where its middle is on the screen, which the window fills. A popover has a surface of its own.
fn middle(widget: &impl IsA<gtk::Widget>) -> (u32, u32) {
    let native = widget.native().unwrap();
    let center = widget.compute_bounds(&native).unwrap().center();
    let popup = native.surface().and_downcast::<gdk::Popup>();
    let (x, y) = popup.map_or((0, 0), |p| (p.position_x(), p.position_y()));
    let (left, top) = native.surface_transform();
    let x = f64::from(center.x()) + left + f64::from(x);
    let y = f64::from(center.y()) + top + f64::from(y);
    (x as u32, y as u32)
}

fn full(ui: &Window) {
    ui.window.fullscreen();
    until("the whole screen", || ui.window.width() == 1600);
}

fn reveal_header(ui: &Window, mouse: &mut Mouse) {
    mouse.go(ui, (500, 0));
    let main = ui
        .split
        .content()
        .unwrap()
        .downcast::<adw::ToolbarView>()
        .unwrap();
    until("show the top bar", || {
        main.reveals_top_bars() && main.top_bar_height() > 20
    });
}

/// Once it is under the pointer, everything before that has been taken in.
fn arrive(ui: &Window, mouse: &mut Mouse, widget: &impl IsA<gtk::Widget>) {
    let mut step = 0;
    until("the pointer", || {
        // What opens below a pointer that rests hears nothing of it.
        step ^= 1;
        let (x, y) = middle(widget);
        mouse.go(ui, (x + step, y));
        widget.state_flags().contains(gtk::StateFlags::PRELIGHT)
    });
}

fn pressed(row: &adw::ActionRow) -> bool {
    row.state_flags().contains(gtk::StateFlags::ACTIVE)
}

/// Holds the right button down on a row. Nothing opens yet.
fn down(ui: &Window, mouse: &mut Mouse, row: &adw::ActionRow) {
    arrive(ui, mouse, row);
    mouse.button(RIGHT, true);
    until("the press", || pressed(row));
    assert!(menus(ui).is_empty());
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn a_menu_opens_where_the_click_ends() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    fs::create_dir(dir.join(".ssh")).unwrap();
    fs::write(
        dir.join(".ssh/config"),
        "Host sample\n  IdentityFile none\n",
    )
    .unwrap();
    let ui = sidebar::window(&dir);
    glib::log_set_always_fatal(glib::LogLevels::LEVEL_ERROR | glib::LogLevels::LEVEL_CRITICAL);
    for first in [true, false, false, false] {
        sidebar::shell(&ui, first, "");
    }
    full(&ui);
    let mut mouse = Mouse::new();
    let row = |index: usize| ui.panes.borrow()[index].row.clone();

    // Let go on another row, it was not meant.
    down(&ui, &mut mouse, &row(0));
    mouse.go(&ui, middle(&row(1)));
    mouse.button(RIGHT, false);
    arrive(&ui, &mut mouse, &row(2));
    assert!(!pressed(&row(0)) && menus(&ui).is_empty());

    // Another button calls it off, as everywhere in GTK.
    down(&ui, &mut mouse, &row(0));
    mouse.button(LEFT, true);
    mouse.button(LEFT, false);
    mouse.button(RIGHT, false);
    arrive(&ui, &mut mouse, &row(2));
    assert!(!pressed(&row(0)) && menus(&ui).is_empty());

    down(&ui, &mut mouse, &row(0));
    mouse.button(RIGHT, false);
    until("the menu of the row", || menus(&ui).len() == 1);
    assert_eq!(menus(&ui)[0].parent().as_ref(), Some(row(0).upcast_ref()));
    assert!(!pressed(&row(0)));
    menus(&ui)[0].popdown();
    until("closed", || menus(&ui).is_empty());

    // The row goes while the button is down on it.
    let gone = row(3);
    down(&ui, &mut mouse, &gone);
    let view = ui.panes.borrow()[3].view;
    ui.close(view);
    until("gone", || !gone.is_mapped());
    mouse.button(RIGHT, false);
    arrive(&ui, &mut mouse, &row(1));
    assert!(menus(&ui).is_empty());

    // The terminal and the cards of hosts and local shells.
    mouse.go(&ui, middle(&ui.pane().screen));
    mouse.button(RIGHT, true);
    mouse.go(&ui, middle(&row(1)));
    mouse.button(RIGHT, false);
    arrive(&ui, &mut mouse, &row(1));
    assert!(menus(&ui).is_empty());
    let open = |mouse: &mut Mouse, what: &str, on: &gtk::Widget| {
        mouse.go(&ui, middle(on));
        mouse.button(RIGHT, true);
        mouse.button(RIGHT, false);
        until(what, || menus(&ui).len() == 1);
        menus(&ui)[0].popdown();
        until("closed", || menus(&ui).is_empty());
    };
    open(
        &mut mouse,
        "the menu of the terminal",
        ui.pane().screen.upcast_ref(),
    );
    ui.show_hosts();
    let sections = &ui.controls.hosts.sections;
    let named = |root: &gtk::Widget, name: &str| {
        let mut label = None;
        until(name, || {
            walk(root, &mut |w| {
                if let Some(l) = w.downcast_ref::<gtk::Label>().filter(|l| l.text() == name) {
                    label = Some(l.clone());
                }
            });
            label
                .as_ref()
                .is_some_and(|l| l.is_mapped() && l.width() > 0)
        });
        label.unwrap()
    };
    for name in ["sample", "bash"] {
        open(
            &mut mouse,
            name,
            named(sections.upcast_ref(), name).upcast_ref(),
        );
    }
    // The shells beside the button for a new session.
    reveal_header(&ui, &mut mouse);
    let mut add = None;
    walk(ui.window.upcast_ref(), &mut |w| {
        let arrow = w
            .downcast_ref::<gtk::MenuButton>()
            .filter(|b| b.is_mapped() && b.parent().is_some_and(|p| p.is::<adw::SplitButton>()));
        add = add.take().or(arrow.cloned());
    });
    let list = add.unwrap();
    arrive(&ui, &mut mouse, &list);
    mouse.button(LEFT, true);
    mouse.button(LEFT, false);
    let shell = named(list.upcast_ref(), tr("bash · default", "bash · 默认"));
    arrive(&ui, &mut mouse, &shell);
    mouse.button(RIGHT, true);
    mouse.button(RIGHT, false);
    until("the menu of the shell", || menus(&ui).len() == 2);
    capture(&ui, &dir, "below-the-menus.png");
    ui.shutdown();
    until("stopped", || ui.host.drained());
}

fn count(ui: &Window, fits: impl Fn(&gtk::Widget) -> bool) -> usize {
    let mut count = 0;
    walk(ui.window.upcast_ref(), &mut |w| {
        count += usize::from(w.is_mapped() && fits(w));
    });
    count
}

/// How many menus are open, and whether GTK tells what the widget under the pointer is for.
fn above(ui: &Window) -> (usize, usize) {
    (
        count(ui, |w| w.is::<gtk::Popover>()),
        count(ui, |w| w.css_name() == "tooltip"),
    )
}

// Exercise the normal window as well as the split workspace. In particular
// Ctrl+F6 must never strand focus on a hidden button.
fn check_fullscreen_access(ui: &Rc<Window>) {
    let main = &ui.headers.main;
    let side = &ui.headers.side;
    let hidden =
        || !main.reveals_top_bars() && !side.reveals_top_bars() && main.top_bar_height() == 0;
    let shown = || main.reveals_top_bars() && side.reveals_top_bars() && main.top_bar_height() > 0;
    until("bars hidden in full screen", hidden);
    for sidebar in [false, true] {
        ui.split.set_show_sidebar(sidebar);
        until("sidebar settled", || {
            (main.width() < ui.split.width()) == sidebar && ui.pane().screen.fitted()
        });
        ui.pane().focus_terminal();
        assert!(
            std::process::Command::new("wtype")
                .args(["-M", "ctrl", "-k", "F6", "-m", "ctrl"])
                .status()
                .unwrap()
                .success()
        );
        until("visible keyboard destination", || {
            shown()
                && gtk::prelude::GtkWindowExt::focus(&ui.window).is_some_and(|w| {
                    w.is_mapped() && (w.is_ancestor(side) || w.is_ancestor(&ui.headers.bar))
                })
        });
        send_key("F6");
        until("terminal hides the bars", || {
            hidden() && ui.pane().screen.has_focus()
        });
    }
    let gesture = ui
        .window
        .observe_controllers()
        .iter::<glib::Object>()
        .filter_map(|item| item.ok()?.downcast::<gtk::GestureClick>().ok())
        .find(|tap| tap.is_touch_only())
        .unwrap();
    let tap = |y: f64| gesture.emit_by_name::<()>("pressed", &[&1i32, &400.0f64, &y]);
    tap(5.);
    until("touch the top edge", shown);
    tap(180.);
    until("touch the terminal", hidden);
}

/// What a widget is for is told over everything, also over a menu that was opened from it.
#[test]
#[ignore = "requires an isolated Wayland session"]
fn nothing_covers_an_open_menu() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    fs::create_dir(dir.join(".ssh")).unwrap();
    fs::write(
        dir.join(".ssh/config"),
        "Host sample\n  IdentityFile none\n",
    )
    .unwrap();
    let ui = sidebar::window(&dir);
    sidebar::shell(&ui, true, "");
    full(&ui);
    check_fullscreen_access(&ui);
    let mut mouse = Mouse::new();
    // GTK tells nothing while a button is down. A hand holds it for a moment.
    let click = |mouse: &mut Mouse, button: u32| {
        mouse.button(button, true);
        rest(150);
        mouse.button(button, false);
    };
    let told = |text: &str| {
        let mut found = None;
        walk(ui.window.upcast_ref(), &mut |w| {
            if w.is_mapped() && w.tooltip_text().is_some_and(|t| t.starts_with(text)) {
                found = Some(w.clone());
            }
        });
        found.unwrap_or_else(|| panic!("nothing is told of {text}"))
    };
    let close = || {
        walk(ui.window.upcast_ref(), &mut |w| {
            if let Some(menu) = w.downcast_ref::<gtk::Popover>().filter(|m| m.is_mapped()) {
                menu.popdown();
            }
        });
        until("closed", || above(&ui).0 == 0);
    };
    reveal_header(&ui, &mut mouse);
    let hosts = told(tr("Hosts", "主机"));
    let beside = |mouse: &mut Mouse| {
        let (x, y) = middle(&hosts);
        for step in 0..4 {
            mouse.go(&ui, (x + step, y));
        }
        rest(1000);
    };
    arrive(&ui, &mut mouse, &hosts);
    until("told of a button", || above(&ui) == (0, 1));
    // The pointer can still go to the button from every menu.
    let clear = |mouse: &mut Mouse, button: u32, on: &gtk::Widget, what: &str| {
        arrive(&ui, mouse, on);
        click(mouse, button);
        until(what, || above(&ui).0 == 1);
        beside(mouse);
        assert_eq!(above(&ui), (1, 0), "{what}");
        close();
    };
    let row = ui.panes.borrow()[0].row.clone();
    clear(&mut mouse, RIGHT, row.upcast_ref(), "of a session");
    clear(
        &mut mouse,
        RIGHT,
        ui.pane().screen.upcast_ref(),
        "of the terminal",
    );
    reveal_header(&ui, &mut mouse);
    let main = told(tr("Main menu", "主菜单"));
    clear(&mut mouse, LEFT, &main, "of the window");
    reveal_header(&ui, &mut mouse);
    let more = told(tr("Choose a shell or host", "选择 Shell 或主机"));
    clear(&mut mouse, LEFT, &more, "of shells and hosts");

    ui.show_hosts();
    until("both lists", || {
        ui.listing.get().is_none() && ui.controls.hosts.shells_listing.get().is_none()
    });
    // The page finds its place.
    rest(500);
    clear(
        &mut mouse,
        LEFT,
        ui.controls.hosts.files.upcast_ref(),
        "of files",
    );
    ui.open_editor(None);
    rest(500);
    let protocol = ui.controls.protocol.upcast_ref();
    clear(&mut mouse, LEFT, protocol, "of the form");
    ui.cancel_editor();
    rest(500);
    // At rest where a menu was opened.
    let card = told("test@sample");
    arrive(&ui, &mut mouse, &card);
    until("told of a card", || above(&ui) == (0, 1));
    click(&mut mouse, RIGHT);
    until("of a card", || above(&ui).0 == 1);
    rest(2000);
    capture(&ui, &dir, "menu-of-a-card.png");
    assert_eq!(above(&ui), (1, 0), "of a card");
    beside(&mut mouse);
    assert_eq!(above(&ui), (1, 0), "beside the menu of a card");
    close();
    arrive(&ui, &mut mouse, &card);
    until("told again", || above(&ui) == (0, 1));
    ui.shutdown();
    until("stopped", || ui.host.drained());
}

/// The next click elsewhere has nothing to do with one that never ended.
#[test]
#[ignore = "requires an isolated Wayland session"]
fn a_mouse_that_is_pulled_out_opens_no_menu() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = sidebar::window(&dir);
    for first in [true, false, false] {
        sidebar::shell(&ui, first, "");
    }
    full(&ui);
    let mut mouse = Mouse::new();
    let row = |index: usize| ui.panes.borrow()[index].row.clone();
    down(&ui, &mut mouse, &row(0));
    drop(mouse);
    let mut mouse = Mouse::new();
    arrive(&ui, &mut mouse, &row(1));
    let view = ui.panes.borrow()[1].view;
    mouse.button(LEFT, true);
    mouse.button(LEFT, false);
    until("the click", || ui.pane().focus.get().view == view);
    arrive(&ui, &mut mouse, &row(2));
    assert!(menus(&ui).is_empty());
    capture(&ui, &dir, "pulled-out.png");
    until("shell after click", || ui.pane().screen.context().is_some());
    ui.pane()
        .receive(view, "pasteConfirm", &json!({"token":71,"first":["test"]}));
    let accept = ui.pane().pasting.borrow().as_ref().unwrap().accept.clone();
    until("preview button", || {
        accept.has_focus() && accept.width() > 0
    });
    let heading = ui.list.row_at_index(0).unwrap();
    arrive(&ui, &mut mouse, &heading);
    mouse.button(LEFT, true);
    mouse.button(LEFT, false);
    until("sidebar after click", || ui.list.focus_child().is_some());
    send_key("F6");
    until("F6 returns to the preview", || accept.has_focus());
    ui.pane()
        .receive(view, "pasteConfirm", &json!({"token":71,"closed":true}));
    ui.shutdown();
    until("stopped", || ui.host.drained());
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn a_gliding_list_stops_for_the_session_on_show() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = sidebar::window(&dir);
    sidebar::shell(&ui, true, "");
    for _ in 0..40 {
        ui.open_pane(None);
    }
    full(&ui);
    let place = ui.list.adjustment().unwrap();
    let end = || place.upper() - place.page_size();
    let clock = ui.window.frame_clock().unwrap();
    let wait = |time: i64| {
        let start = clock.frame_time();
        until("some time", || {
            ui.window.queue_draw();
            clock.frame_time() > start + time
        });
    };
    // The rows grow a second line while the shells start.
    let size = Cell::new(0.);
    while size.replace(place.upper()) != place.upper() || end() < 400. {
        wait(1_000_000);
    }
    assert!(place.value() > end() - 1.);
    let mut mouse = Mouse::new();
    let last = ui.panes.borrow().last().unwrap().row.clone();
    arrive(&ui, &mut mouse, &last);
    // GTK moves the page by 150 pixels for the fingers, and the rest is gliding.
    mouse.fling(|| wait(30_000));
    until("the fling", || {
        ui.window.queue_draw();
        place.value() < end() - 200.
    });
    assert!(place.value() > 100.);
    let current = ui.list.selected_row().unwrap();
    ui.cycle(true);
    wait(1_000_000);
    let row = ui.list.selected_row().unwrap();
    assert!(row != current);
    let bounds = row.compute_bounds(&ui.list.parent().unwrap()).unwrap();
    assert!(
        bounds.y() >= -0.5 && f64::from(bounds.y() + bounds.height()) <= place.page_size() + 0.5
    );
    capture(&ui, &dir, "after-gliding.png");
    ui.shutdown();
    until("stopped", || ui.host.drained());
}

#[test]
#[ignore = "requires an isolated display"]
fn split_terminals() {
    use gdk::{Key, ModifierType as M};
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = sidebar::window(&dir);
    let first = sidebar::shell(&ui, true, "");
    let d = ui.deck.as_ref().expect("split workspace");
    let initial = ui.pane().size.get().unwrap();
    if ui.window.scale_factor() == 1 {
        assert_eq!((initial.cols, initial.rows), (120, 30));
    }
    until("first tab", || {
        ui.tab(first).is_some() && d.area.width() > 0
    });
    let ready = |count| {
        until("visible terminals", || {
            ui.views().len() == count
                && ui
                    .views()
                    .iter()
                    .all(|v| v.bound() && v.screen.fitted() && v.screen.presented().is_some())
                && ui.pane().screen.context().is_some()
        })
    };
    let split = |key, count| {
        assert!(ui.pane_shortcut(key, 15, M::ALT_MASK | M::SHIFT_MASK));
        ui.released(15);
        ready(count);
        ui.pane().focus.get().view
    };
    assert!(!ui.pane_shortcut(Key::Left, 0, M::ALT_MASK));
    assert!(!ui.pane_shortcut(Key::Right, 0, M::ALT_MASK | M::SHIFT_MASK));
    assert!(!ui.pane_shortcut(Key::Z, 0, M::CONTROL_MASK | M::SHIFT_MASK));
    assert!(!ui.pane_shortcut(Key::F10, 0, M::SHIFT_MASK));
    let right = split(Key::plus, 2);
    assert_ne!(first, right);
    let left = ui.pane_for(first).unwrap();
    let second = ui.pane();
    let views = [left.clone(), second.clone()];
    let start_reader = |id| {
        ui.select(id);
        // The foreground reader reports SIGINT itself. Writing another
        // command immediately after Ctrl+C can race the terminal input flush.
        enter(
            &ui,
            r#"stty -echo; sh -c 'trap "echo stopped-$1; exit" INT; echo read$2; cat' sh cat ing"#,
        );
        until("reader", || ui.pane().screen.output().contains("reading"));
    };
    start_reader(first);
    start_reader(right);
    let title = |id| {
        d.titles
            .borrow()
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .buttons
            .clone()
    };
    let actions = |id| title(id).iter().map(|b| b.is_visible()).collect::<Vec<_>>();
    let focus_title = |id| {
        let bar = d
            .titles
            .borrow()
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .bar
            .clone();
        assert!(bar.grab_focus());
        until("focus in the title", || {
            bar.has_focus()
                && d.titles
                    .borrow()
                    .iter()
                    .find(|t| t.id == id)
                    .unwrap()
                    .shown
                    .get()
        });
    };
    focus_title(right);
    capture(&ui, &dir, "pair.png");
    assert_eq!(actions(right), [true; 4]);
    for button in title(right) {
        let image = button.child().and_downcast::<gtk::Image>().unwrap();
        assert!(image.is_mapped() && image.width() > 1 && image.height() > 1);
    }
    second.focus_terminal();
    until("focus back from title", || {
        second.screen.context().is_some()
    });
    assert!(second.screen.context().is_some() && left.screen.context().is_none());
    cursor_edges(&ui, &left, &dir, false);
    cursor_edges(&ui, &second, &dir, true);
    second.open_find();
    until("focus in find", || {
        second.find.entry.focus_child().is_some()
    });
    cursor_edges(&ui, &second, &dir, false);
    // The old find editor can still have focus while keyboard ownership
    // changes. Closing it must not reclaim the keyboard for its terminal.
    ui.turn_to(first);
    assert!(second.find.bar.focus_child().is_some());
    second.close_find(true);
    assert!(!second.screen.has_focus());
    ui.select(right);
    ready(2);
    let old = second.screen.context().unwrap();
    second.screen.preedit("draft");
    assert!(!ui.pane_shortcut(Key::Left, 0, M::ALT_MASK));
    assert!(!ui.pane_shortcut(Key::Left, 0, M::ALT_MASK | M::SHIFT_MASK));
    assert!(second.current() && second.screen.composed() == "draft");
    second.screen.preedit("");
    assert!(ui.pane_shortcut(Key::Left, 0, M::ALT_MASK));
    assert!(!second.screen.composing() && left.screen.context().is_some());
    old.emit_by_name::<()>("commit", &[&"stale"]);
    enter(&ui, "only-left");
    until("first key", || left.screen.output().contains("only-left"));
    assert!(!second.screen.output().contains("only-left"));
    left.text(left.focus.get(), "unsafe\ninput\n", true);
    until("paste preview", || left.pasting.borrow().is_some());
    ui.select(right);
    assert!(left.pasting.borrow().is_none());
    enter(&ui, "only-right");
    until("new keyboard", || {
        second.screen.output().contains("only-right")
    });
    assert!(!left.screen.output().contains("unsafe"));
    assert!(views.iter().all(|p| !p.screen.output().contains("stale")));
    let file = dir.join("drop-test");
    fs::write(&file, []).unwrap();
    let list = gdk::FileList::from_array(&[gio::File::for_path(&file)]);
    let target = left
        .screen
        .observe_controllers()
        .iter::<glib::Object>()
        .filter_map(Result::ok)
        .find_map(|c| c.downcast::<gtk::DropTarget>().ok())
        .unwrap();
    assert!(target.emit_by_name::<bool>(
        "drop",
        &[&glib::BoxedValue(list.to_value()), &1.0f64, &1.0f64]
    ));
    assert!(left.current());
    left.handle_key(
        left.focus.get(),
        VtInput::Physical {
            key: "ENTER".into(),
            modifiers: 0,
        },
    );
    until("file in target", || {
        left.screen.output().contains("drop-test")
    });
    assert!(!second.screen.output().contains("drop-test"));
    ui.select(right);
    let prompt = json!({"attempt":left.focus.get().attempt,"ask":7,"kind":"password"});
    ui.receive(json!({"event":"ask","view":first,"value":prompt}));
    assert!(left.login.ask.is_visible() && second.screen.has_focus());
    ui.select(first);
    left.login.password.set_text("unsent");
    ui.show_hosts();
    assert!(!left.bound() && !second.bound());
    ui.back_to_terminal();
    assert_eq!(left.login.password.text(), "unsent");
    ui.show_hosts();
    ui.receive(json!({"event":"dismiss","view":first,"value":prompt}));
    assert!(left.login.password.text().is_empty());
    ui.select(right);
    ready(2);
    assert!(left.login.password.text().is_empty());
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        full(&ui);
        ready(2);
        let mut mouse = Mouse::new();
        let toolbar = ui
            .split
            .content()
            .unwrap()
            .downcast::<adw::ToolbarView>()
            .unwrap();
        until("titles inside fullscreen", || {
            d.slot(right).y() == 0
                && !toolbar.reveals_top_bars()
                && d.area.width() > 1200
                && d.slot(right).width() > 600
                && views.iter().all(|p| {
                    p.screen.width() == d.slot(p.focus.get().view).width()
                        && p.screen.fitted()
                        && p.size.get()
                            == d.layout
                                .borrow()
                                .as_ref()
                                .unwrap()
                                .size(&p.screen.grid(), p.focus.get().view)
                })
        });
        let sizes = views.each_ref().map(|p| p.size.get());
        mouse.go(&ui, (1000, 0));
        until("top edge reveals toolbar", || {
            toolbar.reveals_top_bars() && toolbar.top_bar_height() > 0
        });
        capture(&ui, &dir, "fullscreen-revealed.png");
        mouse.go(&ui, middle(&second.screen));
        until("fullscreen toolbar hides", || {
            !toolbar.reveals_top_bars()
                && toolbar.top_bar_height() == 0
                && actions(right) == [true; 4]
        });
        capture(&ui, &dir, "fullscreen-hidden.png");
        assert_eq!(views.each_ref().map(|p| p.size.get()), sizes);
        let draws = || views.each_ref().map(|p| p.screen.draws());
        let before = draws();
        let resizes = views.each_ref().map(|p| p.resizes.get());
        for _ in 0..6 {
            for (pane, id, other) in [(&left, first, right), (&second, right, first)] {
                mouse.go(&ui, middle(&pane.screen));
                until("actions follow the pointer", || {
                    actions(id) == [true; 4] && actions(other) == [false; 4]
                });
                let frame = ui.window.frame_clock().unwrap();
                let start = frame.frame_counter();
                until("paint title", || {
                    ui.window.queue_draw();
                    frame.frame_counter() > start
                });
                assert!(second.current() && second.screen.has_focus());
            }
        }
        assert_eq!(draws(), before, "revealing actions redrew a terminal");
        assert_eq!(views.each_ref().map(|p| p.resizes.get()), resizes);
        eprintln!(
            "hover 12 moves: terminal draws {before:?} -> {:?}, resizes {resizes:?} -> {:?}",
            draws(),
            views.each_ref().map(|p| p.resizes.get())
        );
        mouse.go(&ui, middle(&left.screen));
        let more = title(first)[2].clone();
        until("inactive menu button", || {
            more.is_mapped() && more.width() > 0
        });
        arrive(&ui, &mut mouse, &more);
        mouse.button(LEFT, true);
        mouse.button(LEFT, false);
        until("inactive pane menu", || {
            menus(&ui)
                .iter()
                .any(|pop| pop.is_mapped() && pop.width() > 0)
        });
        mouse.go(&ui, middle(&second.screen));
        assert!(second.current() && more.is_visible());
        send_key("Escape");
        until("menu dismissed", || {
            menus(&ui).is_empty() && second.screen.has_focus()
        });
        mouse.go(&ui, middle(&left.screen));
        let close = title(first)[3].clone();
        until("background close", || {
            close.is_mapped() && close.width() > 0
        });
        arrive(&ui, &mut mouse, &close);
        mouse.button(LEFT, true);
        mouse.button(LEFT, false);
        let dialog = || {
            ui.window
                .visible_dialog()
                .and_downcast::<adw::AlertDialog>()
        };
        until("ask about running command", || dialog().is_some());
        assert!(second.current());
        respond(&ui, &dialog().unwrap(), "cancel");
        until("keep both sessions", || {
            dialog().is_none() && second.screen.has_focus()
        });
        assert_eq!(ui.views().len(), 2);
        arrive(&ui, &mut mouse, &left.screen);
        mouse.button(LEFT, true);
        until("press selects the pane", || {
            left.current() && left.screen.has_focus()
        });
        let drag_motion = gtk::EventControllerMotion::new();
        drag_motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        let crossed = Rc::new(Cell::new(false));
        let signal = crossed.clone();
        drag_motion.connect_motion(move |_, x, _| {
            if x > 1000. {
                signal.set(true)
            }
        });
        ui.window.add_controller(drag_motion.clone());
        mouse.go(&ui, middle(&second.screen));
        until("drag across panes", || crossed.get());
        ui.window.remove_controller(&drag_motion);
        assert_eq!(actions(first), [true; 4]);
        mouse.button(LEFT, false);
        until("release updates actions", || {
            actions(right) == [true; 4] && actions(first) == [false; 4]
        });
        arrive(&ui, &mut mouse, &left.screen);
        mouse.button(RIGHT, true);
        mouse.button(RIGHT, false);
        until("context menu", || !menus(&ui).is_empty());
        send_key("Escape");
        until("focus after menu", || {
            menus(&ui).is_empty() && left.screen.context().is_some()
        });
        let bounds = d.area.compute_bounds(&ui.window).unwrap();
        let x = bounds.x() as u32 + left.screen.width() as u32;
        let y = bounds.center().y() as u32;
        let original = left.size.get().unwrap();
        let old = views.each_ref().map(|p| p.resizes.get());
        mouse.go(&ui, (x, y));
        mouse.button(LEFT, true);
        until("divider hit", || d.drag.borrow().is_some());
        mouse.go(&ui, (x + 50, y));
        until("resize preview", || {
            d.drag
                .borrow()
                .as_ref()
                .is_some_and(|p| p.preview.is_some())
        });
        assert_eq!(left.size.get(), Some(original));
        capture(&ui, &dir, "preview.png");
        assert_eq!(views.each_ref().map(|p| p.resizes.get()), old);
        mouse.button(LEFT, false);
        until("resize committed", || {
            left.size.get().unwrap().cols > original.cols
        });
        ready(2);
        assert_eq!(
            views.each_ref().map(|p| p.resizes.get()),
            old.map(|n| n + 1)
        );
        ui.window.unfullscreen();
        until("normal", || ui.window.width() < 1600);
    }
    ui.select(right);
    for p in &views {
        ui.select(p.focus.get().view);
        p.handle_key(
            p.focus.get(),
            VtInput::Character {
                scalar: 99,
                physical: true,
                modifiers: 4,
            },
        );
        until("interrupt", || p.screen.output().contains("stopped-cat"));
    }
    // At some display scales twenty default columns need over 200 points.
    // Choose a smaller terminal font to reach both compact header sizes.
    ui.patch(json!({"font":16}));
    until("compact grid", || {
        ui.views()
            .iter()
            .all(|v| v.screen.grid().font_size == 16 && v.screen.fitted())
    });
    let resize = |delta: i32| {
        let mut cmd = d.layout.borrow().as_ref().unwrap().measurements.clone();
        let old = ui.sidebar.revision.get();
        cmd["divider"] = 0.into();
        cmd["delta"] = (delta * d.area.scale_factor()).into();
        ui.edit_layout(right, "resize", cmd);
        until("new size", || ui.sidebar.revision.get() != old);
        ready(2);
    };
    for (width, actions_wanted) in [
        (245, vec![false, false, true, false]),
        (184, vec![false; 4]),
    ] {
        let previous = d.slot(right).width();
        resize(previous - width);
        assert!((d.slot(right).width() - width).abs() <= 1);
        focus_title(right);
        assert_eq!(actions(right), actions_wanted);
        second.focus_terminal();
        capture(&ui, &dir, &format!("compact-{width}.png"));
        check_compact_pane(&ui, &dir, width);
        ready(2);
    }
    ui.edit_layout(right, "equalize", json!({}));
    until("two equal panes", || {
        (d.slot(right).width() - d.slot(first).width()).abs() <= 1
    });
    ready(2);
    ui.patch(json!({"font":21}));
    until("initial grid", || {
        ui.views()
            .iter()
            .all(|v| v.screen.grid().font_size == 21 && v.screen.fitted())
    });
    let bottom = split(Key::underscore, 3);
    capture(&ui, &dir, "three.png");
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        pane_title_clicks(&ui, first, bottom);
        ready(3);
    }
    ui.select(first);
    let last = split(Key::minus, 4);
    capture(&ui, &dir, "four.png");
    ui.fold_tab(first);
    assert_eq!(
        ui.panes
            .borrow()
            .iter()
            .filter(|p| p.row.is_visible())
            .count(),
        1
    );
    capture(&ui, &dir, "fold.png");
    ui.fold_tab(first);
    ui.patch(json!({"theme":"dark"}));
    until("dark", || {
        ui.settings.ready() && adw::StyleManager::default().is_dark()
    });
    capture(&ui, &dir, "dark.png");
    let hidden = ui
        .views()
        .into_iter()
        .filter(|p| !p.current())
        .collect::<Vec<_>>();
    ui.zoom(last);
    ready(1);
    assert!(
        hidden
            .iter()
            .all(|p| !p.bound() && p.screen.presented().is_none())
    );
    capture(&ui, &dir, "zoom.png");
    ui.show_hosts();
    ui.select(bottom);
    until("zoom another", || {
        ui.views().len() == 1
            && ui.pane().focus.get().view == bottom
            && ui.pane().screen.context().is_some()
    });
    // Queue a layout change without draining its reply. Selecting the
    // covered pane must retry with the new revision and return the keyboard.
    assert!(ui.zoom(last));
    assert!(ui.select(first));
    assert!(!ui.pane().bound());
    until("stale selection retried", || {
        d.edits.borrow().is_empty()
            && ui.pane().focus.get().view == first
            && ui.pane().screen.has_focus()
    });
    assert_eq!(ui.tab(first).unwrap().zoom, Some(first));
    ui.zoom(first);
    ready(4);
    ui.select(bottom);
    ui.pane().open_find();
    let search = ui.pane().find.entry.clone();
    ui.close(last);
    until("close a sibling", || ui.views().len() == 3);
    assert!(search.focus_child().is_some());
    ui.pane().close_find(true);
    ready(3);
    until("undoable", || ui.last_closed() == Some(last));
    ui.request(json!({"op":"undo","view":last})).unwrap();
    ready(4);
    assert_eq!(ui.pane().focus.get().view, last);
    let menu = context::Menu::new();
    ui.pane_actions(&menu, last);
    assert!(menu.actions.is_action_enabled("detach"));
    menu.actions.activate_action("detach", None);
    until("detach", || {
        ui.tab(last).is_some_and(|t| t.views.len() == 1) && ui.can_undo_layout()
    });
    let menu = context::Menu::new();
    ui.pane_actions(&menu, last);
    menu.actions.activate_action("undo-layout", None);
    ready(4);
    ui.zoom(last);
    ready(1);
    let app = ui
        .window
        .application()
        .unwrap()
        .downcast::<adw::Application>()
        .unwrap();
    ui.patch(json!({"restoreWindow":true}));
    until("restore enabled", || ui.settings.ready());
    ui.shutdown();
    until("closed", || ui.host.drained());
    std::mem::drop(ui);
    let restored = Window::open(&app, Some(dir.clone())).unwrap();
    until("restored zoom", || {
        restored.views().len() == 1
            && restored.panes.borrow().len() == 4
            && restored
                .panes
                .borrow()
                .iter()
                .all(|p| p.session["stage"] == "ready")
            && restored
                .tab(restored.pane().focus.get().view)
                .is_some_and(|t| t.zoom.is_some())
    });
    restored.zoom(restored.pane().focus.get().view);
    until("reveal", || {
        restored.views().len() == 4 && restored.views().iter().all(|p| p.screen.fitted())
    });
    // A split clears zoom. Select a covered sibling in the same UI turn,
    // before consuming either reply. A later split must still be admitted.
    let source = restored.pane().focus.get().view;
    let other = restored.views()[1].focus.get().view;
    assert!(restored.zoom(source));
    until("cover siblings again", || restored.views().len() == 1);
    restored.split_pane(source, "bottom");
    assert!(restored.select(other));
    until("select sibling after split", || {
        restored.views().len() == 5
            && restored.pane().focus.get().view == other
            && restored.pane().screen.has_focus()
            && restored.deck.as_ref().unwrap().edits.borrow().is_empty()
    });
    assert!(restored.split_request(other, "bottom").is_some());
    restored.split_pane(other, "bottom");
    until("split again", || restored.views().len() == 6);
    restored.shutdown();
    until("restored window stopped", || restored.host.drained());
}

// Use the compositor's pointer. Direct invocation of a click handler
// would miss a competing window gesture on the same press.
fn pane_title_clicks(ui: &Rc<Window>, top: u64, lower: u64) {
    full(ui);
    let d = ui.deck.as_ref().unwrap();
    let mut mouse = Mouse::new();
    let mut click = |id, text: bool, button, twice| {
        let bar = d
            .titles
            .borrow()
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .bar
            .clone();
        let clock = ui.window.frame_clock().unwrap();
        let start = clock.frame_counter();
        until("title allocation", || {
            ui.window.queue_draw();
            clock.frame_counter() >= start + 2
                && bar.is_mapped()
                && bar.width() > 200
                && ui.views().iter().all(|p| p.screen.fitted())
        });
        let (x, y) = middle(&bar);
        let x = if text {
            x - bar.width() as u32 / 2 + 38
        } else {
            x
        };
        mouse.go(ui, (x, y));
        mouse.button(button, true);
        mouse.button(button, false);
        if twice {
            mouse.button(button, true);
            mouse.button(button, false);
        }
    };
    for (id, other, text) in [(lower, top, false), (top, lower, true)] {
        ui.select(other);
        click(id, text, LEFT, false);
        until("select by title", || ui.pane().focus.get().view == id);
        assert_eq!(ui.tab(id).unwrap().zoom, None);
        click(id, text, RIGHT, false);
        until("pane menu", || {
            menus(ui).iter().any(|pop| {
                pop.is_mapped()
                    && pop.width() > 0
                    && pop.parent().is_some_and(|w| w.has_css_class("pane-head"))
            })
        });
        send_key("Escape");
        until("dismiss pane menu", || {
            menus(ui).is_empty() && ui.pane().screen.has_focus()
        });
        click(id, text, LEFT, true);
        until("zoom by title", || ui.tab(id).unwrap().zoom == Some(id));
        assert!(!ui.window.is_maximized());
        ui.zoom(id);
        until("restore by command", || {
            ui.tab(id).unwrap().zoom.is_none() && ui.views().len() == 3
        });
    }
    ui.window.unfullscreen();
    until("leave fullscreen", || ui.window.width() < 1600);
}

fn check_compact_pane(ui: &Rc<Window>, dir: &Path, width: i32) {
    // Use the actual split allocation, with a separate widget tree so
    // incoming shell status cannot replace the simulated remote panels.
    let live = ui.pane();
    let v = PaneView::new(
        Rc::downgrade(ui),
        ui.host.clone(),
        ui.window.clone(),
        Terminal::new(),
    );
    v.install();
    v.fit_panels(width);
    v.focus.set(live.focus.get());
    live.screen.set_opacity(0.);
    live.content.add_overlay(&v.body);
    let attempt = v.focus.get().attempt;
    let bounds = |child: &gtk::Widget| {
        assert!(
            (v.body.width() - width).abs() <= 1,
            "panel width {} in {width}",
            v.body.width()
        );
        let rect = child.compute_bounds(&v.body).unwrap();
        assert!(
            child.is_mapped()
                && rect.width() > 0.
                && rect.x() >= -0.5
                && rect.x() + rect.width() <= v.body.width() as f32 + 0.5,
            "{} outside {}: {rect:?}",
            child.type_(),
            v.body.width()
        );
    };
    for kind in ["password", "trust"] {
        let fingerprint = "SHA256:0123456789012345678901234567890123456789012";
        let value = json!({"attempt":attempt,"ask":32,"kind":kind,"user":"dev","address":"server.example.com","port":22228,
            "algorithm":"ssh-ed25519","fingerprint":fingerprint});
        v.show_prompt(Some(&value));
        until("login panel", || {
            v.login.ask.is_mapped() && v.login.answer.width() > 0
        });
        capture(ui, dir, &format!("{kind}-{width}.png"));
        for child in [
            v.login.ask.upcast_ref(),
            v.login.answer.upcast_ref(),
            v.login.cancel_login.upcast_ref(),
        ] {
            bounds(child);
            let rect = child.compute_bounds(&v.body).unwrap();
            assert!(
                rect.height() > 0.
                    && rect.y() >= -0.5
                    && rect.y() + rect.height() <= v.body.height() as f32 + 0.5
            );
        }
        if kind == "password" {
            bounds(v.login.password.upcast_ref());
        } else {
            bounds(v.login.title.upcast_ref());
            let label = &v.login.detail;
            bounds(label.upcast_ref());
            let port = label.text().find("22228").unwrap() as i32;
            let layout = label.layout();
            assert_eq!(
                layout.index_to_pos(port).y(),
                layout.index_to_pos(port + 4).y()
            );
            assert!(label.text().contains(fingerprint) && !label.layout().is_ellipsized());
            assert!(label.layout().pixel_size().1 <= label.height());
        }
        v.show_prompt(None);
    }
    let rows = (0..10)
        .map(|n| json!({"name":format!("session {n}"),"windows":1}))
        .collect::<Vec<_>>();
    let state = json!({"stage":"selecting","attempt":attempt,"remoteList":{"state":"known","items":rows,"shell":true}});
    v.remote_panel(ui, &state, false);
    v.show_prompt(None);
    capture(ui, dir, &format!("picker-{width}.png"));
    bounds(v.remote.panel.upcast_ref());
    bounds(v.remote.browser.list.upcast_ref());
    let empty = json!({"stage":"selecting","attempt":attempt,"remoteList":{"state":"known","items":[],"canCreate":true,"defaultName":"shell"}});
    v.remote_panel(ui, &empty, false);
    capture(ui, dir, &format!("new-remote-{width}.png"));
    bounds(v.remote.browser.list.upcast_ref());
    v.remote.panel.set_visible(false);
    v.show_prompt(None);
    v.screen.accept(Some(v.focus.get()));
    v.open_find();
    capture(ui, dir, &format!("find-{width}.png"));
    bounds(v.find.bar.upcast_ref());
    bounds(v.find.entry.upcast_ref());
    assert!(v.find.entry.width() >= 80);
    v.close_find(true);
    v.hint.update(
        &json!({"stage":"disconnected"}),
        Some(tr("Connection closed.", "连接已断开。")),
        true,
    );
    v.details.set_visible(true);
    v.place_hint();
    capture(ui, dir, &format!("hint-{width}.png"));
    bounds(v.hint.bar.upcast_ref());
    assert!(!v.hint.text.layout().is_ellipsized());
    live.content.remove_overlay(&v.body);
    live.screen.set_opacity(1.);
    live.focus_terminal();
}

fn cursor_edges(ui: &Window, pane: &PaneView, dir: &Path, filled: bool) {
    let screen = &pane.screen;
    let cursor = screen.cursor_rect().unwrap();
    capture_part(ui, screen, dir, "caret.png");
    let texture = gdk::Texture::from_file(&gio::File::for_path(dir.join("caret.png"))).unwrap();
    let stride = texture.width() as usize * 4;
    let mut data = vec![0; stride * texture.height() as usize];
    texture.download(&mut data, stride);
    let y = (cursor.y() + cursor.height() / 2) as usize;
    let pixel = |x: i32| &data[y * stride + x as usize * 4..][..4];
    let ink = pixel(cursor.x());
    assert_ne!(ink, pixel(0), "the cursor outline must be visible");
    assert_eq!(pixel(cursor.x() + cursor.width() / 2) == ink, filled);
}

#[test]
#[ignore = "requires an isolated Wayland session"]
fn drag_panes() {
    let dir = PathBuf::from(env::var_os("MOKE_TEST_HOME").unwrap());
    let ui = sidebar::window(&dir);
    let d = ui.deck.as_ref().unwrap();
    let first = sidebar::shell(&ui, true, "");
    let second = sidebar::shell(&ui, false, "");
    let third = sidebar::shell(&ui, false, "");
    // The previous frame can still fit its old allocation after undo.
    // Pick the title and the drop point only once GTK has placed both.
    let placed = |widget: &gtk::Box, rect: gdk::Rectangle| {
        widget.compute_bounds(&d.area).is_some_and(|b| {
            (b.x() as i32, b.y() as i32, widget.width(), widget.height())
                == (rect.x(), rect.y(), rect.width(), rect.height())
        })
    };
    let allocated = || {
        let layout = d.layout.borrow();
        let Some(layout) = layout.as_ref() else {
            return false;
        };
        ui.views().iter().all(|v| {
            layout
                .body(v.focus.get().view)
                .is_some_and(|r| placed(&v.body, r))
        }) && d
            .titles
            .borrow()
            .iter()
            .all(|t| placed(&t.bar, t.rect.get()))
    };
    let focused = |id, n| {
        until("selected pane", || {
            ui.pane().focus.get().view == id
                && ui.views().len() == n
                && (n == 1 || allocated())
                && d.edits.borrow().is_empty()
                && ui.views().iter().all(|v| v.bound() && v.screen.fitted())
                && ui.pane().screen.has_focus()
        });
    };
    let row = |view| {
        ui.panes
            .borrow()
            .iter()
            .find(|p| p.view == view)
            .unwrap()
            .row
            .clone()
    };
    let mut mouse = Mouse::new();
    full(&ui);
    mouse.go(&ui, (1100, 540));
    assert!(ui.select(first));
    focused(first, 1);
    until("fullscreen content", || {
        d.area.height() > 840 && ui.tab(third).is_some()
    });
    let down_at = |m: &mut Mouse, widget: &gtk::Widget| {
        m.go(&ui, middle(widget));
        m.button(LEFT, true);
        until("press", || d.motion.tracking().is_some());
    };
    let action = |kind: &str| {
        until(kind, || {
            d.motion
                .tracking()
                .is_some_and(|(drag, action)| drag && action.is_some_and(|a| a["kind"] == kind))
        })
    };
    let title = |id| {
        let titles = d.titles.borrow();
        let title = titles.iter().find(|t| t.id == id).unwrap();
        find_widget::<gtk::Image>(title.bar.upcast_ref(), &|item| {
            title.drag_source(item.upcast_ref())
        })
        .unwrap()
    };
    // A lone pane has no other destination in this tab. The title must
    // still receive a native title bar press (move or double-click).
    reveal_header(&ui, &mut mouse);
    let name = |id| {
        let titles = d.titles.borrow();
        let title = titles.iter().find(|t| t.id == id).unwrap();
        find_widget::<gtk::Label>(title.bar.upcast_ref(), &|item| {
            title.drag_source(item.upcast_ref())
        })
        .unwrap()
    };
    let label = name(first);
    until("single title", || {
        label.is_mapped() && label.width() > 0 && middle(&label).1 > 0
    });
    let received = Rc::new(Cell::new(false));
    let handle = label
        .ancestor(gtk::WindowHandle::static_type())
        .expect("native title bar");
    let press = gtk::EventControllerLegacy::new();
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    let reached = received.clone();
    press.connect_event(move |_, event| {
        if event.event_type() == gdk::EventType::ButtonPress {
            reached.set(true);
        }
        Propagation::Proceed
    });
    handle.add_controller(press.clone());
    mouse.go(&ui, middle(&label));
    mouse.button(LEFT, true);
    until("native press", || {
        received.get() || d.motion.tracking().is_some()
    });
    assert!(received.get() && d.motion.tracking().is_none());
    mouse.button(LEFT, false);
    handle.remove_controller(&press);
    mouse.button(RIGHT, true);
    mouse.button(RIGHT, false);
    until("title menu", || menus(&ui).len() == 1);
    menus(&ui)[0].popdown();
    until("title menu closed", || menus(&ui).is_empty());
    mouse.go(&ui, (1100, 540));
    focused(first, 1);
    capture(&ui, &dir, "01-tabs.png");
    down_at(&mut mouse, row(second).upcast_ref());
    let before = ui.pane().screen.output();
    send_key("x");
    until("key on press", || ui.pane().screen.output() != before);
    assert_eq!(ui.pane().focus.get().view, first);
    mouse.go(&ui, (1550, 410));
    action("merge");
    assert_eq!(ui.views().len(), 1);
    capture(&ui, &dir, "02-merge.png");
    // A new virtual keyboard can first take focus away from the window.
    // Exercise cancellation while the pointer still has its grab.
    assert!(ui.drag_key(gdk::Key::x));
    assert!(ui.drag_key(gdk::Key::Escape));
    until("cancel drag", || d.motion.tracking().is_none());
    mouse.button(LEFT, false);
    focused(first, 1);
    down_at(&mut mouse, row(second).upcast_ref());
    mouse.go(&ui, (1550, 410));
    action("merge");
    mouse.button(LEFT, false);
    focused(second, 2);
    capture(&ui, &dir, "03-merged.png");

    // Move one pane below the other. Undo restores the same selection
    // and pane count, so wait for the actual change in placement.
    let stacked = || d.slot(second).y() > d.slot(first).y();
    down_at(&mut mouse, name(second).upcast_ref());
    mouse.go(&ui, (580, 860));
    action("move");
    assert!(!stacked());
    mouse.button(LEFT, false);
    until("stacked", || stacked() && ui.can_undo_layout());
    focused(second, 2);
    assert!(ui.edit_layout(second, "undo", json!({})));
    until("beside", || d.slot(second).x() > d.slot(first).x());
    focused(second, 2);
    down_at(&mut mouse, title(second).upcast_ref());
    mouse.go(&ui, middle(&ui.pane_for(first).unwrap().screen));
    action("swap");
    capture(&ui, &dir, "04-swap.png");
    mouse.button(LEFT, false);
    until("swapped", || ui.first_view(first) == second);
    focused(second, 2);
    capture(&ui, &dir, "05-swapped.png");
    down_at(&mut mouse, title(first).upcast_ref());
    mouse.go(&ui, (116, 635));
    action("detach");
    capture(&ui, &dir, "06-sidebar.png");
    mouse.button(LEFT, false);
    focused(first, 1);
    until("undo offered", || ui.can_undo_layout());
    capture(&ui, &dir, "07-detached.png");
    let undo = find_widget::<gtk::Button>(ui.headers.side.upcast_ref(), &|b| {
        b.label().as_deref() == Some(tr("Undo", "撤销"))
    })
    .unwrap();
    undo.emit_clicked();
    focused(second, 2);
    capture(&ui, &dir, "08-undo.png");
    down_at(&mut mouse, row(first).upcast_ref());
    mouse.go(&ui, middle(&row(third)));
    action("detach");
    mouse.button(LEFT, false);
    focused(first, 1);
    arrive(&ui, &mut mouse, &row(third));
    mouse.button(LEFT, true);
    mouse.button(LEFT, false);
    focused(third, 1);
    mouse.button(LEFT, true);
    mouse.button(LEFT, false);
    until("rename on double click", || {
        ui.panes
            .borrow()
            .iter()
            .any(|p| p.view == third && gtk::prelude::WidgetExt::is_visible(&p.editor))
    });
    let editor = ui
        .panes
        .borrow()
        .iter()
        .find(|p| p.view == third)
        .unwrap()
        .editor
        .clone();
    until("editor focused", || {
        editor.is_mapped() && editor.focus_child().is_some()
    });
    editor.set_text("Checks");
    editor.emit_activate();
    until("renamed", || {
        row(third).title() == "Checks" && ui.pane().screen.has_focus()
    });
    down(&ui, &mut mouse, &row(first));
    mouse.button(RIGHT, false);
    until("context menu", || menus(&ui).len() == 1);
    menus(&ui)[0].popdown();
    until("closed", || menus(&ui).is_empty());
    assert!(ui.edit_layout(third, "undo", json!({})));
    focused(second, 2);
    ui.fold_tab(ui.first_view(second));
    assert!(ui.select(third));
    focused(third, 1);
    let folded = if row(second).is_mapped() {
        second
    } else {
        first
    };
    down_at(&mut mouse, row(folded).upcast_ref());
    mouse.go(&ui, (1550, 410));
    action("merge");
    capture(&ui, &dir, "09-folded.png");
    mouse.button(LEFT, false);
    focused(folded, 3);
    capture(&ui, &dir, "10-whole.png");

    // Keep the pointer still at the bottom of the list. Scrolling must
    // move the insertion point too, even without another motion event.
    for _ in 0..20 {
        ui.open_pane(None);
    }
    let place = ui.list.adjustment().unwrap();
    until("long list", || {
        ui.panes
            .borrow()
            .iter()
            .all(|p| p.session["stage"] == "ready" && ui.tab(p.view).is_some())
            && place.upper() > place.page_size() + 120.
    });
    assert!(ui.select(third));
    focused(third, 3);
    place.set_value(0.);
    until("back at the top", || {
        title(third).is_mapped()
            && title(third).width() > 0
            && row(third)
                .compute_bounds(&ui.list.parent().unwrap())
                .is_some_and(|r| r.y() >= 0.)
    });
    down_at(&mut mouse, title(third).upcast_ref());
    let scroller = ui
        .list
        .ancestor(gtk::ScrolledWindow::static_type())
        .unwrap();
    let (x, y) = middle(&scroller);
    mouse.go(&ui, (x, y + scroller.height() as u32 / 2 - 6));
    action("detach");
    let insertion = || d.motion.tracking().and_then(|(_, a)| a?["at"].as_u64());
    let initial = insertion().unwrap();
    let last = ui.panes.borrow().last().unwrap().view;
    let end = ui.tab(last).unwrap().index as u64 + 1;
    assert!(initial < end, "first insertion {initial}, end {end}");
    until("autoscroll", || {
        place.value() + place.page_size() >= place.upper() && insertion() == Some(end)
    });
    assert!(ui.drag_key(gdk::Key::Escape));
    mouse.button(LEFT, false);
    focused(third, 3);
    assert!(d.motion.tracking().is_none());
    ui.shutdown();
    until("stopped", || ui.host.drained());
}
