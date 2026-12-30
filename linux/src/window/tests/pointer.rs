// Copyright (C) 2026 briqt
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
    mouse.go(&ui, middle(&ui.screen));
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
        ui.screen.upcast_ref(),
    );
    ui.show_form();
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
    until("the click", || ui.focus.get().view == view);
    arrive(&ui, &mut mouse, &row(2));
    assert!(menus(&ui).is_empty());
    capture(&ui, &dir, "pulled-out.png");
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
    // GTK moves the page by 150 pixels for the fingers, and the rest is gliding. A shell that starts late changes the list,
    // which takes that back to its session.
    let glides = (0..10).any(|_| {
        place.set_value(end());
        wait(100_000);
        mouse.fling(|| wait(30_000));
        let start = clock.frame_time();
        until("the fling", || {
            ui.window.queue_draw();
            place.value() < end() - 200. || clock.frame_time() > start + 1_000_000
        });
        place.value() < end() - 200. && place.value() > 100.
    });
    assert!(glides);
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
