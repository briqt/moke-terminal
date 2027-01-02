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
