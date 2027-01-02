// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::window::tests::{capture, until};
use std::{fs, path::Path};

pub(in crate::window) fn exercise(ui: &Rc<Window>, dir: &Path) {
    let files = ui.files.as_ref().unwrap();
    let picture = |ui: &Window, dir: &Path, name: &str| {
        let frames = Rc::new(Cell::new(0));
        let watch = frames.clone();
        let clock = ui.window.frame_clock().unwrap();
        let handle = clock.connect_after_paint(move |_| watch.set(watch.get() + 1));
        for i in 1..=3 {
            ui.window.queue_draw();
            until("frame", || frames.get() >= i);
        }
        clock.disconnect(handle);
        capture(ui, dir, name);
    };
    let ctrl = gdk::ModifierType::CONTROL_MASK;
    let command = ctrl | gdk::ModifierType::SHIFT_MASK;
    let key = |value, mods| files.key(ui, value, mods);
    let root = dir.join("Studio_Files/Atlas");
    fs::create_dir_all(&root).unwrap();
    for name in ["Assets", "Docs", "Sources", "Tests"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    std::os::unix::fs::symlink("Docs", root.join("Guide")).unwrap();
    for (name, size) in [
        ("README.md", 3200),
        ("build.sh", 658),
        ("CHANGELOG.md", 13500),
        ("design-tokens-production.json", 12400),
        ("icon.png", 14200),
        ("layout.png", 255900),
        ("notes.txt", 841),
        ("Package.swift", 2710),
        ("Preview.html", 12200),
        ("project.json", 15400),
        (".version", 6),
    ] {
        fs::write(root.join(name), vec![b'x'; size]).unwrap();
    }
    super::super::tests::enter(
        ui,
        &format!(
            "cd '{}' && PS1='Atlas › ' && printf '\\033[2J\\033[H' && ls -F",
            root.display()
        ),
    );
    until("sample files", || {
        ui.pane().screen.output().contains("project.json")
    });
    ui.window.set_default_size(1310, 740);
    until("resized", || ui.window.width() >= 1300);
    assert_eq!(files.sent.get(), 0);
    ui.pane().focus_terminal();
    files.toggle.emit_clicked();
    until("open", || {
        files.sent.get() != 0 && files.model.borrow().complete
    });
    assert!(ui.pane().screen.has_focus());
    assert!(!key(gdk::Key::F6, gdk::ModifierType::empty()));
    assert!(!key(gdk::Key::a, ctrl));
    files.focus();
    assert!(key(gdk::Key::l, ctrl));
    let path_text = files.path.delegate().and_downcast::<gtk::Text>().unwrap();
    path_text.emit_preedit_changed("wen");
    assert!(!files.key(ui, gdk::Key::Escape, gdk::ModifierType::empty()));
    path_text.emit_preedit_changed("");
    files.path.set_text(&root.to_string_lossy());
    files.path.emit_activate();
    until("directory", || {
        !gtk::prelude::WidgetExt::is_visible(&files.path)
            && files.model.borrow().complete
            && files.model.borrow().rows.len() == 15
    });
    let key = json!("README.md");
    let index = files.model.borrow().index(&key).unwrap();
    files.selection.select_item(index, true);
    until("selection", || files.model.borrow().selected.contains(&key));
    picture(ui, dir, "01-local.png");
    assert!(files.selection.select_all());
    until("all selected", || {
        files.selecting.get().is_none() && files.model.borrow().selected.len() == 15
    });
    assert!(!files.selection.is_selected(0));
    files.selection.select_item(index, true);
    until("one selected", || {
        files.selecting.get().is_none() && files.model.borrow().selected.len() == 1
    });
    files.adjust(454);
    until("wider", || files.wide.get());
    picture(ui, dir, "02-wide.png");
    let bound = files.bound.borrow();
    let mut edges = bound
        .values()
        .flatten()
        .filter(|c| c.time.is_mapped())
        .filter_map(|c| c.time.compute_bounds(&files.list))
        .map(|r| (r.x() + r.width()).round() as i32)
        .collect::<Vec<_>>();
    assert!(edges.len() > 2);
    edges.dedup();
    assert_eq!(edges.len(), 1);
    drop(bound);
    let doc = json!("Docs");
    let pos = files.model.borrow().index(&doc).unwrap();
    files.list.scroll_to(pos, gtk::ListScrollFlags::FOCUS, None);
    until("keyboard row", || {
        files.cursor().is_some_and(|c| c.1 == doc)
    });
    fs::create_dir(root.join("Another")).unwrap();
    files.send("refresh", json!({}));
    until("follow keyboard row", || {
        files.model.borrow().rows.len() == 16 && files.cursor() == Some((pos + 1, doc.clone()))
    });
    fs::remove_dir(root.join("Another")).unwrap();
    files.send("refresh", json!({}));
    until("after removal", || {
        files.model.borrow().rows.len() == 15 && files.cursor() == Some((pos, doc.clone()))
    });
    files.refresh.grab_focus();
    files.refresh.emit_clicked();
    assert!(files.list.focus_child().is_some() || files.list.has_focus());
    // A path button is rebuilt after the host accepts navigation. Its
    // disappearance must not strand keyboard focus.
    let leaf = files
        .crumbs
        .last_child()
        .and_downcast::<gtk::Button>()
        .unwrap();
    leaf.grab_focus();
    leaf.emit_clicked();
    until("list after breadcrumb", || {
        files.list.focus_child().is_some() || files.list.has_focus()
    });
    files.adjust(340);
    let segments = files.model.borrow().location["segments"]
        .as_array()
        .unwrap()
        .clone();
    files.trail_menu(&files.more, &segments);
    let pop = files.menu.borrow().clone().unwrap();
    until("folder menu", || pop.is_mapped());
    assert!(crate::window::tests::labelled(pop.upcast_ref(), "Studio_Files").is_some());
    pop.popdown();
    until("folder menu dismissed", || files.menu.borrow().is_none());
    files.search.emit_clicked();
    let filter_text = files.filter.delegate().and_downcast::<gtk::Text>().unwrap();
    filter_text.emit_preedit_changed("wen");
    assert!(!files.key(ui, gdk::Key::Escape, gdk::ModifierType::empty()));
    filter_text.emit_preedit_changed("");
    files.filter.set_text("json");
    until("filter", || files.model.borrow().rows.len() == 2);
    picture(ui, dir, "05-filter.png");
    files.filter.emit_stop_search();
    assert!(files.list.focus_child().is_some() || files.list.has_focus());
    until("filter cleared", || files.model.borrow().rows.len() == 15);
    files.edit_path();
    files.path.set_text("~/Studio/Archive");
    files.path.emit_activate();
    until("path not found", || {
        files.model.borrow().error["code"] == "files.pathNotFound"
    });
    assert_eq!(files.path.text().as_str(), "~/Studio/Archive");
    picture(ui, dir, "06-path.png");
    files.end_path();
    files.more.emit_clicked();
    until("menu", || {
        files.menu.borrow().as_ref().is_some_and(|m| m.is_mapped())
    });
    let menu = files.menu.borrow().clone().unwrap();
    menu.popdown();
    until("menu closed", || files.menu.borrow().is_none());
    ui.window.set_default_size(586, 606);
    until("overlay", || {
        files.split.is_collapsed() && files.split.shows_sidebar() && files.list.is_mapped()
    });
    picture(ui, dir, "03-narrow.png");
    assert!(files.key(ui, gdk::Key::Escape, gdk::ModifierType::empty()));
    assert!(!files.shown.get());
    ui.window.set_default_size(1370, 740);
    until("wide", || ui.window.width() > 1300);
    assert!(files.key(ui, gdk::Key::e, command));
    until("file focus", || {
        files.inside() && files.model.borrow().complete
    });
    assert!(files.key(ui, gdk::Key::e, command));
    until("terminal focus", || ui.pane().screen.has_focus());
    assert!(files.shown.get());
    assert!(files.key(ui, gdk::Key::e, command));
    assert!(!files.shown.get());
    ui.cover(true);
    files.show(true);
    assert_eq!(files.sent.get(), 0);
    ui.cover(false);
    until("restored files", || {
        files.sent.get() != 0 && files.model.borrow().complete
    });
    if ui.deck.is_some() {
        let first = ui.pane().focus.get().view;
        ui.split_pane(first, "right");
        until("sibling", || {
            ui.views().len() == 2
                && ui.pane().focus.get().view != first
                && ui.pane().screen.context().is_some()
        });
        ui.select(first);
        until("first again", || {
            files.current.get() == first && files.model.borrow().complete
        });
        picture(ui, dir, "04-split.png");
    }
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    picture(ui, dir, "09-dark.png");
    files.show(false);
    assert_eq!(files.sent.get(), 0);
}

pub(in crate::window) fn actions(ui: &Rc<Window>, dir: &Path) {
    use gdk::{Key, ModifierType};
    let p = ui.files.as_ref().unwrap();
    let first = ui.pane().focus.get().view;
    // Replaying geometry (including another window's saved layout)
    // does not install a second entry point.
    let button = p.toggle.clone();
    let parent = button.parent().unwrap();
    let items = parent.observe_children();
    let n = items.n_items();
    for width in [280, 560, 340] {
        p.restore(&json!({"filesOpen":false,"filesWidth":width}));
        assert_eq!(items.n_items(), n);
        assert_eq!(button.parent(), Some(parent.clone()));
    }
    let root = dir.join("Project");
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(root.join("notes.txt"), b"Hello\nsource text\nmore").unwrap();
    fs::write(root.join("readme.txt"), b"more").unwrap();
    fs::write(root.join("roll.txt"), b"another").unwrap();
    let bytes = (0..240)
        .flat_map(|y| (0..480).flat_map(move |x| [x as u8, y as u8, 180]))
        .collect::<Vec<_>>();
    gdk::MemoryTexture::new(
        480,
        240,
        gdk::MemoryFormat::R8g8b8,
        &glib::Bytes::from_owned(bytes),
        480 * 3,
    )
    .save_to_png(root.join("colors.png"))
    .unwrap();
    fs::write(root.join("broken.png"), b"\x89PNG\r\n\x1a\ninvalid").unwrap();
    let compact = format!("{}ab🙂cd\r\n{}", "x".repeat(4094), "y".repeat(8000));
    fs::write(root.join("compact.txt"), compact.as_bytes()).unwrap();
    let plain = |key| p.key(ui, key, ModifierType::empty());
    p.show(true);
    until("home", || p.model.borrow().complete);
    p.send("navigate", json!({"path":root}));
    let index = |name: &str| p.model.borrow().index(&json!(name));
    until("project", || {
        p.model.borrow().complete && index("notes.txt").is_some()
    });
    let select = |name: &str| {
        let i = index(name).unwrap();
        until("mapped rows", || p.list.is_mapped() && p.list.width() > 100);
        p.focus();
        p.list.scroll_to(i, gtk::ListScrollFlags::FOCUS, None);
        p.selection.select_item(i, true);
        until("selected file focused", || {
            p.cursor().is_some_and(|v| v.1 == name)
        });
        until("selection reply", || {
            p.selecting.get().is_none() && p.selected.borrow().contains(&json!(name))
        });
    };
    select("notes.txt");
    assert!(plain(Key::r));
    assert_eq!(p.cursor().unwrap().1, "readme.txt");
    assert!(plain(Key::r));
    assert_eq!(p.cursor().unwrap().1, "roll.txt");
    select("notes.txt");
    assert!(plain(Key::space));
    until("text", || {
        p.preview.active() && p.preview.text.buffer().char_count() == 22
    });
    assert!(plain(Key::space));
    assert!(!p.pending.borrow().values().any(|op| op.action == "back"));
    p.release_key(Some(Key::space));
    capture(ui, dir, "11-text.png");
    p.preview.wrap();
    assert_eq!(p.preview.text.wrap_mode(), gtk::WrapMode::WordChar);
    p.preview.find();
    p.preview.search.set_text("more");
    until("found", || p.preview.text.buffer().has_selection());
    p.preview.close_search();
    ui.open_pane(None);
    until("other shell", || {
        ui.pane().focus.get().view != first && ui.pane().screen.context().is_some()
    });
    ui.select(first);
    until("restore preview", || {
        p.preview.active() && p.preview.text.buffer().char_count() == 22
    });
    assert!(ui.pane().screen.has_focus());
    crate::window::tests::enter(ui, "echo a-restored-'tab'");
    until("keyboard still in terminal", || {
        ui.pane().screen.output().contains("a-restored-tab")
    });
    p.preview.focus();
    assert!(plain(Key::Escape));
    until("back", || !p.preview.active() && p.model.borrow().complete);
    select("notes.txt");
    ui.pane().focus_terminal();
    ui.pane()
        .screen
        .context()
        .unwrap()
        .emit_by_name::<()>("commit", &[&"printf 'inserted<%s>\\n' "]);
    p.focus();
    p.row_action("insert");
    until("path inserted", || {
        ui.pane().screen.has_focus() && ui.pane().screen.output().contains("notes.txt")
    });
    assert!(!ui.pane().screen.output().contains("inserted</"));
    crate::window::tests::enter(ui, "");
    until("quoted path", || {
        ui.pane()
            .screen
            .output()
            .contains(&format!("inserted<{}>", root.join("notes.txt").display()))
    });
    select("compact.txt");
    p.row_action("preview");
    let preview = &p.preview;
    until("bounded paragraphs", || {
        preview.is_text() && preview.text.buffer().line_count() >= 4
    });
    preview.find();
    preview.search.set_text("ab🙂cd");
    let buffer = preview.text.buffer();
    until("find across a display break", || buffer.has_selection());
    let (a, b) = buffer.selection_bounds().unwrap();
    assert_eq!(buffer.text(&a, &b, false), "ab🙂cd");
    preview.close_search();
    let (a, b) = buffer.bounds();
    buffer.select_range(&a, &b);
    preview.text.emit_by_name::<()>("copy-clipboard", &[]);
    let copied = Rc::new(RefCell::new(None));
    let result = copied.clone();
    preview
        .text
        .clipboard()
        .read_text_async(gio::Cancellable::NONE, move |v| {
            result.replace(v.unwrap());
        });
    until("copy source", || copied.borrow().is_some());
    assert!(copied.borrow().as_deref() == Some(compact.as_str()));
    assert!(plain(Key::Escape));
    until("return from long paragraph", || !preview.active());
    select("colors.png");
    assert!(plain(Key::space));
    p.release_key(Some(Key::space));
    until("image", || p.preview.showing("image"));
    assert_eq!(
        p.preview.picture.paintable().unwrap().intrinsic_width(),
        480
    );
    capture(ui, dir, "14-image.png");
    assert!(plain(Key::Return));
    assert!(!p.preview.picture.can_shrink());
    assert!(plain(Key::Escape));
    until("return from image", || !p.preview.active());
    select("broken.png");
    assert!(plain(Key::space));
    p.release_key(Some(Key::space));
    until("decode failed", || {
        p.preview.message.label() == label("imageError")
    });
    assert!(p.preview.showing("info"));
    assert!(plain(Key::Escape));
    until("return from info", || !p.preview.active());
    select("notes.txt");
    assert!(plain(Key::F2));
    until("inline field", || p.editor.held());
    p.editor.field.set_text("discard.txt");
    assert!(plain(Key::Escape));
    until("cancel edit", || {
        !p.editor.active() && p.pending.borrow().is_empty()
    });
    assert!(!root.join("discard.txt").exists());
    assert!(plain(Key::F2));
    until("rename", || p.editor.active() && p.editor.held());
    assert_eq!(p.editor.field.selection_bounds(), Some((0, 5)));
    p.editor.field.set_text("readme.txt");
    p.editor.field.emit_activate();
    until("duplicate", || p.editor.error.is_visible());
    capture(ui, dir, "12-duplicate.png");
    ui.pane().focus_terminal();
    p.editor.field.grab_focus();
    ui.pane().focus_terminal();
    assert!(!p.pending.borrow().values().any(|op| op.action == "submit"));
    p.editor.field.grab_focus();
    p.editor.field.set_text("renamed.txt");
    p.editor.field.emit_activate();
    until("renamed", || {
        !p.editor.active() && index("renamed.txt").is_some()
    });
    assert_eq!(fs::read(root.join("readme.txt")).unwrap(), b"more");
    p.action("newFolder", &p.target(presentation::Menu::More));
    until("create", || p.editor.active() && p.editor.held());
    p.editor.field.set_text("assets");
    p.editor.field.emit_activate();
    until("created", || index("assets").is_some());
    let input = dir.join("sample.txt");
    fs::write(&input, b"copy").unwrap();
    let y = f64::from(index("assets").unwrap() * HEIGHT) + 10.;
    assert_eq!(p.drag_at(45., y), gdk::DragAction::COPY);
    assert!(p.activity.drag.label().contains("Project"));
    assert!(!p.activity.drag.label().contains("assets"));
    capture(ui, dir, "15-drop.png");
    assert!(p.deliver(vec![json!(input)]));
    until("drop", || index("sample.txt").is_some());
    assert_eq!(fs::read(root.join("sample.txt")).unwrap(), b"copy");
    select("sample.txt");
    assert!(plain(Key::Delete));
    assert!(plain(Key::Delete));
    assert_eq!(
        p.pending
            .borrow()
            .values()
            .filter(|v| v.action == "delete")
            .count(),
        1
    );
    p.release_key(Some(Key::Delete));
    until("trash", || index("sample.txt").is_none());
    assert!(input.exists());
    assert!(!root.join("sample.txt").exists());
    p.open(index("assets").unwrap());
    until("empty directory", || {
        p.model.borrow().complete && p.model.borrow().rows.is_empty() && p.status.is_visible()
    });
    capture(ui, dir, "10-empty.png");
    assert!(p.list.is_mapped());
    assert!(p.drop_area.is_mapped() && p.drop_area.height() > 100);
    assert_eq!(p.drag_at(45., 44.), gdk::DragAction::COPY);
    assert!(p.activity.drag.label().contains("assets"));
    assert!(p.deliver(vec![json!(input)]));
    until("copy to empty directory", || index("sample.txt").is_some());
    let many = root.join("Many");
    for i in 0..220 {
        fs::create_dir_all(many.join(format!("{i:04}"))).unwrap();
    }
    let deep = many.join("0200");
    for i in 0..240 {
        fs::write(deep.join(format!("{i:04}.txt")), b"x").unwrap();
    }
    p.send("navigate", json!({"path":many}));
    until("long directory", || {
        p.model.borrow().complete && index("0200").is_some()
    });
    select("0200");
    until("bottom of list", || p.scroll.vadjustment().value() > 3000.);
    p.open(index("0200").unwrap());
    until("child", || {
        p.model.borrow().complete && index("0239.txt").is_some()
    });
    capture(ui, dir, "13-enter.png");
    assert!(p.scroll.vadjustment().value() < 1.);
    let focused = p.list.focus_child().unwrap();
    assert!(
        p.bound.borrow().keys().any(|slot| slot.position() == 0
            && slot.child().and_then(|w| w.parent()).as_ref() == Some(&focused)),
        "new folder starts on the first row"
    );
    assert!(plain(Key::BackSpace));
    until("parent", || {
        p.model.borrow().complete && index("0200").is_some()
    });
    capture(ui, dir, "16-parent.png");
    assert!(p.scroll.vadjustment().value() < 1.);
    select("0200");
    until("scrolled down", || p.scroll.vadjustment().value() > 3000.);
    p.remember();
    let top = p.top().unwrap();
    p.show(false);
    p.show(true);
    until("replayed", || {
        p.model.borrow().complete && index("0200").is_some()
    });
    capture(ui, dir, "17-restored.png");
    assert_eq!(p.top(), Some(top.clone()));
    let top_index = p.model.borrow().index(&top.0).unwrap();
    assert!(
        p.bound.borrow().iter().any(|(item, cell)| {
            item.position() == top_index
                && cell
                    .as_ref()
                    .is_some_and(|cell| cell.name.is_mapped() && cell.name.label() == text(&top.0))
        }),
        "anchored row has a visible name"
    );
    p.activity.check_stop(p);
    transfer_issues(ui, p);
    fs::remove_file(root.join("colors.png")).unwrap();
    fs::remove_file(root.join("broken.png")).unwrap();
    p.show(false);
    let dialog = || {
        ui.window
            .visible_dialog()
            .and_downcast::<adw::AlertDialog>()
    };
    let close = || {
        assert!(ui.close_with_files(
            first,
            "Foreground process",
            json!({"op":"close","view":first}),
            false
        ));
        until("close confirmation", || dialog().is_some());
        dialog().unwrap()
    };
    crate::window::tests::respond(ui, &close(), "cancel");
    until("abort close", || !ui.confirming.get() && dialog().is_none());
    assert_eq!(ui.pane().focus.get().view, first);
    ui.request_close(first);
    until("close session", || {
        ui.last_closed() == Some(first) && !ui.confirming.get()
    });
    ui.request(json!({"op":"undo","view":first}));
    until("undo", || {
        ui.pane().focus.get().view == first && ui.last_closed().is_none()
    });
}

fn transfer_issues(ui: &Window, p: &Rc<Files>) {
    use crate::window::tests::labelled;
    let view = p.sent.get();
    let part = |task: &str, start: usize, end: bool, body: &str| {
        p.receive(
            view,
            json!({"kind":"transferIssues","task":task,"start":start,"end":end,
            "text":body,"title":"Transfer details","copy":"Copy","close":"Close"}),
        );
    };
    for task in ["first", "second"] {
        p.receive(
            0,
            json!({"kind":"transfer","task":task,"buttons":[
            {"action":"issues","title":"View","enabled":true},
            {"action":"resume","title":"Resume","enabled":false},
            {"action":"remove","title":"Remove","enabled":true}]}),
        );
    }
    p.receive(0, json!({"kind":"transfers"}));
    part("first", 0, false, "a\nb\n");
    part("second", 0, false, "other\n");
    assert!(ui.window.visible_dialog().is_none());
    part("first", 2, true, "子目录/文档\n");
    until("transfer details", || {
        ui.window.visible_dialog().is_some_and(|d| d.is_mapped())
    });
    let dialog = ui.window.visible_dialog().unwrap();
    let button = |name| {
        labelled(dialog.upcast_ref(), name)
            .unwrap()
            .ancestor(gtk::Button::static_type())
            .and_downcast::<gtk::Button>()
            .unwrap()
    };
    let copy = button("Copy");
    crate::window::tests::wait_button(ui, &copy);
    copy.emit_clicked();
    let copied = Rc::new(RefCell::new(None));
    let result = copied.clone();
    dialog
        .clipboard()
        .read_text_async(gio::Cancellable::NONE, move |v| {
            result.replace(v.unwrap());
        });
    until("copy transfer details", || copied.borrow().is_some());
    assert_eq!(copied.borrow().as_deref(), Some("a\nb\n子目录/文档\n"));
    button("Close").emit_clicked();
    until("close transfer details", || {
        ui.window.visible_dialog().is_none()
    });
    p.receive(0, json!({"kind":"removeTransfer","task":"second"}));
    p.receive(0, json!({"kind":"resetTransfers"}));
    p.receive(0, json!({"kind":"transfers"}));
    part("second", 1, true, "late\n");
    assert!(ui.window.visible_dialog().is_none());
}
