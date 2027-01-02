// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

mod backup;
mod clipboard;
mod colors;
pub(crate) mod content;
mod context;
mod controls;
mod deck;
mod defaults;
mod dividers;
mod drag;
mod editor;
mod files;
mod find;
mod header;
mod hint;
mod hosts;
mod http;
mod import;
mod keys;
mod launcher;
mod layout;
mod links;
mod login;
mod marks;
mod network;
mod operations;
mod pane_actions;
mod pane_titles;
mod pane_view;
mod paste;
pub(crate) use pane_view::PaneView;
mod placement;
mod pointer;
mod remote;
mod reports;
mod restoration;
mod rows;
mod settings;
mod shortcuts;
mod sidebar;
mod sight;
mod telnet;
#[cfg(test)]
mod tests;
mod transport;
mod update_http;
mod updates;
mod uploads;

use crate::{
    paint::PAD,
    storage::{Profile, State},
    terminal::Terminal,
};
use adw::prelude::*;
use gtk::{
    gdk, gio,
    glib::{self, ControlFlow, Propagation},
};
use moke_desktop::{
    protocol::{self, Wake},
    unix::host::{Focus, Host},
};
use moke_vt::{Size, engine::VtInput};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    io::{self, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    rc::Rc,
};

pub(super) struct Bell(UnixStream);

impl Wake for Bell {
    fn signal(&self) {
        // A full socket already has a wake pending. Never wait for the UI.
        let _ = (&self.0).write(&[1]);
    }
}

struct Pane {
    view: u64,
    /// The host by its identity. None on this computer.
    group: Option<String>,
    /// It is an entry of the SSH configuration.
    config: bool,
    address: String,
    row: adw::ActionRow,
    tab_button: Option<gtk::Button>,
    host_icon: Option<gtk::Image>,
    path_detail: Cell<bool>,
    editor: gtk::Entry,
    edit_attempt: Cell<Option<u64>>,
    mark: marks::Mark,
    session: Value,
    control: Option<transport::Offer>,
    /// When that was told.
    told: Cell<std::time::Instant>,
    prompt: Option<Value>,
    trust: Option<Trust>,
    opening: u64,
    /// A successful edit from this pane may authorize one explicit restart.
    edited: Option<Value>,
    deferred: bool,
    failure: Option<&'static str>,
}

// The question can be dismissed before the storage result arrives.
// Keep only the endpoint the user approved, even for a provisional pane.
struct Trust {
    attempt: u64,
    command: Option<u64>,
    owner: Option<u64>,
    jump: bool,
    address: String,
    port: u64,
}

impl Trust {
    fn from_prompt(q: &Value) -> Option<Self> {
        if q["kind"] != "trust" {
            return None;
        }
        Some(Self {
            attempt: q["attempt"].as_u64()?,
            // Only remote management has a separate login owner. Control
            // reauthentication still verifies the pane's own host.
            command: q["ownerAttempt"].as_u64().and(q["command"].as_u64()),
            owner: q["ownerAttempt"].as_u64(),
            jump: q["jump"].as_bool()?,
            address: q["address"].as_str()?.to_owned(),
            port: q["port"].as_u64()?,
        })
    }

    fn matches(&self, data: &Value) -> bool {
        data["attempt"] == self.attempt
            && data["jump"] == self.jump
            && data["command"].as_u64() == self.command
            && data["ownerAttempt"].as_u64() == self.owner
    }

    fn notice(&self) -> String {
        let label = if self.jump {
            tr("Jump host", "跳板机")
        } else {
            tr("Host", "主机")
        };
        format!(
            "{label} {} · {} — {}",
            self.address,
            self.port,
            message("trustNotSaved")
        )
    }
}

pub struct Window {
    pub(super) host: Rc<Host<Bell>>,
    // The keyboard owner is first. Take a snapshot before calling into GTK.
    views: RefCell<Vec<Rc<PaneView>>>,
    deck: Option<deck::Deck>,
    toast: adw::ToastOverlay,
    messages: RefCell<Vec<glib::WeakRef<adw::Toast>>>,
    uploads: RefCell<std::collections::HashMap<u64, Value>>,
    pub(super) window: adw::ApplicationWindow,
    split: adw::OverlaySplitView,
    headers: header::Headers,
    placement: placement::Placement,
    files: Option<Rc<files::Files>>,
    title: adw::WindowTitle,
    list: gtk::ListBox,
    sidebar: sidebar::Sidebar,
    sight: sight::Sight,
    clipboard: clipboard::Clipboard,
    settings: settings::Settings,
    backups: backup::Backups,
    shortcuts: shortcuts::Shortcuts,
    import: RefCell<Option<Rc<import::Panel>>>,
    picking_import: Cell<bool>,
    transport: RefCell<Option<transport::Watch>>,
    controls: controls::Controls,
    panes: RefCell<Vec<Pane>>,
    closed: RefCell<operations::ClosedTabs>,
    sequence: Cell<u64>,
    starting: Cell<bool>,
    restore_request: Cell<Option<u64>>,
    directories: RefCell<std::collections::VecDeque<String>>,
    retired: RefCell<std::collections::HashSet<u64>>,
    saving: Cell<Option<(u64, bool)>>,
    listing: Cell<Option<u64>>,
    launcher: RefCell<Option<launcher::Launcher>>,
    networks: network::Networks,
    profile: Option<Profile>,
    checking: Cell<Option<(u64, u64, bool)>>,
    closing: Cell<bool>,
    ending_session: Cell<bool>,
    confirming: Cell<bool>,
}

fn chinese() -> bool {
    glib::language_names()
        .first()
        .is_some_and(|s| s.starts_with("zh_CN") || s.starts_with("zh_Hans"))
}

fn tr(en: &'static str, zh: &'static str) -> &'static str {
    if chinese() { zh } else { en }
}

/// Breaks what is too long for a line without a hyphen. In a fingerprint, an address or a path it
/// would read as a part of it. Takes every label inside, as those of a row or a dialog.
fn unhyphenated<W: IsA<gtk::Widget>>(root: W) -> W {
    each_label(root.as_ref(), &|label| {
        let own = label.attributes().and_then(|list| list.copy());
        let whole = own.unwrap_or_default();
        whole.insert(gtk::pango::AttrInt::new_insert_hyphens(false));
        label.set_attributes(Some(&whole));
    });
    root
}

fn each_label(root: &gtk::Widget, visit: &impl Fn(&gtk::Label)) {
    if let Some(label) = root.downcast_ref::<gtk::Label>() {
        visit(label);
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        each_label(&widget, visit);
    }
}

/// Asks before something is lost. Return stays with Cancel.
fn destructive(title: &str, note: &str, action: &str, label: &str) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(title), Some(note));
    // It has its labels only once it is shown.
    dialog.connect_map(|dialog| {
        unhyphenated(dialog.clone());
    });
    dialog.add_response("cancel", tr("Cancel", "取消"));
    dialog.add_response(action, label);
    dialog.set_close_response("cancel");
    dialog.set_default_response(Some("cancel"));
    dialog.set_response_appearance(action, adw::ResponseAppearance::Destructive);
    dialog
}

fn message(code: &str) -> &'static str {
    moke_desktop::message::text(code, chinese())
        .unwrap_or_else(|| tr("Operation failed.", "操作失败。"))
}

/// Names the hop that a question or a failure is about when it is the one before the host itself.
fn concerning(jump: &Value, text: &str) -> String {
    let Some(address) = jump["address"].as_str() else {
        return text.to_owned();
    };
    let hop = tr("Jump host", "跳板机");
    let user = jump["user"].as_str().unwrap_or_default();
    let port = &jump["port"];
    format!("{hop} {user}@{address} · {port}{}{text}", tr(": ", "："))
}

/// Why it failed. Something that was given up has no code of its own.
fn error_code(event: &Value) -> &str {
    let code = event["code"].as_str().or(event["status"].as_str());
    code.unwrap_or("unknown")
}

impl Window {
    pub fn open(app: &adw::Application, home: Option<PathBuf>) -> io::Result<Rc<Self>> {
        let profile = home.is_none().then(Profile::default);
        let storage = profile.clone();
        Self::with_store(app, home, profile, move || match &storage {
            Some(storage) => storage.open(),
            None => Some(moke_desktop::unix::storage::ProfileData::Temporary(
                moke_desktop::unix::storage::temporary(),
            )),
        })
    }

    fn with_store(
        app: &adw::Application,
        home: Option<PathBuf>,
        profile: Option<Profile>,
        open: impl Fn() -> Option<moke_desktop::unix::storage::ProfileData> + Send + Sync + 'static,
    ) -> io::Result<Rc<Self>> {
        let (source, writer) = UnixStream::pair()?;
        let source = gio::Socket::from_fd(source.into()).map_err(io::Error::other)?;
        source.set_blocking(false);
        writer.set_nonblocking(true)?;
        let locale = glib::language_names()
            .first()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let desktop = crate::storage::desktop_profile(home.as_deref());
        let host = Host::with_downloads(Bell(writer), locale, home, Some(desktop), open, || {
            glib::user_special_dir(glib::UserDirectory::Downloads)
        })?;
        let screen = Terminal::new();
        let grid = screen.grid();
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Moke Terminal")
            .default_width(248 + grid.width * 120 + 2 * PAD)
            .default_height(48 + grid.height * 30 + 2 * PAD)
            .width_request(440)
            .height_request(360)
            .build();
        let split = adw::OverlaySplitView::builder()
            .min_sidebar_width(248.)
            .max_sidebar_width(248.)
            .sidebar_width_unit(adw::LengthUnit::Px)
            .build();
        let host = Rc::new(host);
        let owner = Rc::new_cyclic(|owner| Self {
            toast: adw::ToastOverlay::new(),
            messages: RefCell::default(),
            uploads: RefCell::default(),
            views: RefCell::new(vec![PaneView::new(
                owner.clone(),
                host.clone(),
                window.clone(),
                screen,
            )]),
            deck: (std::env::var("MOKE_SPLITS").as_deref() == Ok("1")).then(deck::Deck::new),
            host,
            window,
            split,
            headers: header::Headers::new(),
            placement: Default::default(),
            files: moke_desktop::file_panel::enabled().then(|| files::Files::new(owner.clone())),
            clipboard: Default::default(),
            settings: settings::Settings::new(),
            backups: Default::default(),
            shortcuts: Default::default(),
            title: adw::WindowTitle::new("Moke Terminal", ""),
            list: gtk::ListBox::new(),
            sidebar: Default::default(),
            sight: Default::default(),
            controls: controls::Controls::new(),
            panes: RefCell::default(),
            closed: RefCell::default(),
            sequence: Cell::default(),
            starting: Cell::default(),
            restore_request: Cell::default(),
            directories: RefCell::default(),
            retired: RefCell::default(),
            saving: Cell::default(),
            listing: Cell::default(),
            launcher: RefCell::default(),
            networks: Default::default(),
            profile,
            checking: Cell::default(),
            closing: Cell::default(),
            ending_session: Cell::default(),
            confirming: Cell::default(),
            import: RefCell::default(),
            picking_import: Cell::default(),
            transport: RefCell::default(),
        });
        owner.watch_transport();
        app.connect_query_end(glib::clone!(
            #[weak]
            owner,
            move |_| {
                owner.ending_session.set(true);
                owner.host.session_ending(true);
            }
        ));
        // The session manager can quit the application without closing a window.
        // Dispatch the host's final wake before the main loop goes away. The
        // worker owns the same five-second deadline as a normal window close.
        app.connect_shutdown(glib::clone!(
            #[weak]
            owner,
            move |_| {
                owner.shutdown();
                let context = glib::MainContext::default();
                while !owner.host.drained() {
                    context.iteration(true);
                }
            }
        ));
        // GTK has no matching cancellation signal. Resume on actual use, not on
        // focus changes caused by the session manager or another window closing.
        let input = gtk::EventControllerLegacy::new();
        input.set_propagation_phase(gtk::PropagationPhase::Capture);
        input.connect_event(glib::clone!(
            #[weak]
            owner,
            #[upgrade_or]
            Propagation::Proceed,
            move |_, event| {
                owner.resume_session(event.event_type());
                Propagation::Proceed
            }
        ));
        owner.window.add_controller(input);
        owner.install_placement();
        owner.window.connect_realize(glib::clone!(
            #[weak]
            owner,
            move |window| {
                if let Some(clock) = window.frame_clock() {
                    clock.connect_after_paint(glib::clone!(
                        #[weak]
                        owner,
                        move |_| {
                            owner.update_split();
                            owner.follow();
                        }
                    ));
                }
            }
        ));
        owner.install_colors();
        owner.install_imports();
        owner.setup();
        owner.install_sight();
        owner.watch_clipboard();
        owner.window.connect_is_active_notify(glib::clone!(
            #[weak]
            owner,
            move |window| {
                owner.clipboard_visibility();
                if !window.is_active() {
                    owner.cancel_pane_drag();
                    owner.cancel_drag();
                    if let Some(files) = &owner.files {
                        files.release_key(None)
                    }
                }
                for pane in owner.views() {
                    pane.set_focus(window.is_active());
                }
                if window.is_active() {
                    owner.reload_sources();
                }
            }
        ));
        owner.window.connect_close_request(glib::clone!(
            #[weak]
            owner,
            #[upgrade_or]
            Propagation::Proceed,
            move |_| {
                owner.request_close(0);
                Propagation::Stop
            }
        ));
        owner.pane().screen.connect_map(glib::clone!(
            #[weak]
            owner,
            move |_| {
                if owner.panes.borrow().is_empty() {
                    owner.launch_window();
                }
            }
        ));
        let ui = owner.clone();
        SocketExtManual::create_source(
            &source,
            glib::IOCondition::IN,
            gio::Cancellable::NONE,
            None,
            glib::Priority::DEFAULT,
            move |socket, _| {
                let _ = socket.receive([0; 4096], gio::Cancellable::NONE);
                ui.drain()
            },
        )
        .attach(None);
        marks::install_style();
        // GTK applies a saved default size before the first map. Storage failure
        // or a blocked profile must not keep the window from appearing.
        glib::timeout_add_local_once(
            std::time::Duration::from_secs(2),
            glib::clone!(
                #[weak]
                owner,
                move || owner.restore_bounds(&Value::Null)
            ),
        );
        Ok(owner)
    }

    fn next(&self) -> u64 {
        let n = self.sequence.get() + 1;
        self.sequence.set(n);
        n
    }
    fn error(&self, message: &str) {
        let mut messages = self.messages.borrow_mut();
        messages.retain(|weak| weak.upgrade().is_some());
        if messages
            .iter()
            .filter_map(|w| w.upgrade())
            .any(|t| t.title().as_deref() == Some(message))
        {
            return;
        }
        let toast = adw::Toast::builder()
            .title(message)
            .use_markup(false)
            .timeout(5)
            .build();
        messages.push(toast.downgrade());
        drop(messages);
        self.toast.add_toast(toast);
    }

    fn pane(&self) -> Rc<PaneView> {
        self.views.borrow()[0].clone()
    }

    fn views(&self) -> Vec<Rc<PaneView>> {
        self.views.borrow().clone()
    }

    fn pane_for(&self, view: u64) -> Option<Rc<PaneView>> {
        self.views
            .borrow()
            .iter()
            .find(|v| v.focus.get().view == view)
            .cloned()
    }

    fn submitted(&self, status: i32) -> bool {
        if status == protocol::OK {
            return true;
        }
        if !self.closing.get() && status != protocol::BUSY {
            self.error(tr("Unable to send. Try again.", "无法发送，请重试。"));
        }
        false
    }
    fn request(&self, mut command: Value) -> Option<u64> {
        if command["op"] == "close" {
            command["folded"] = self.folded_hosts();
        }
        let place = match command["op"].as_str() {
            Some("open" | "restart") => Some("launch"),
            Some("clearFingerprint") => Some("login"),
            _ => None,
        };
        self.issue(command.to_string().as_bytes(), place)
    }
    fn issue(&self, command: &[u8], place: Option<&str>) -> Option<u64> {
        let id = self.next();
        let status = self.host.command(id, command);
        if let Some(place) = place
            && status == protocol::BUSY
            && !self.closing.get()
        {
            self.report(place, "busy", false);
        }
        self.submitted(status).then_some(id)
    }

    fn open_pane(self: &Rc<Self>, card: Option<Value>) {
        self.open_target(card, None);
    }

    fn open_target(self: &Rc<Self>, card: Option<Value>, shell: Option<&str>) {
        self.open_from(card, shell, None, false, None);
    }

    fn open_from(
        self: &Rc<Self>,
        card: Option<Value>,
        shell: Option<&str>,
        duplicate: Option<(u64, u64)>,
        clean: bool,
        directory: Option<String>,
    ) {
        self.open_in(card, shell, duplicate, clean, directory, None);
    }

    fn open_in(
        self: &Rc<Self>,
        card: Option<Value>,
        shell: Option<&str>,
        duplicate: Option<(u64, u64)>,
        clean: bool,
        directory: Option<String>,
        split: Option<Value>,
    ) {
        if self.closing.get()
            || self.checking.get().is_some()
            || self.restore_request.get().is_some()
        {
            return;
        }
        if self.controls.hosts.editing_page() {
            let target = card.clone();
            let shell = shell.map(str::to_owned);
            let path = directory.clone();
            if self.guard_editor(false, move |ui| {
                ui.open_from(
                    target.clone(),
                    shell.as_deref(),
                    duplicate,
                    clean,
                    path.clone(),
                )
            }) {
                return;
            }
        }
        self.pane().screen.resize();
        let view = self.next();
        self.add_row(view, card.as_ref());
        let from = self.pane().focus.get();
        let mut command = json!({"op":"open","view":view});
        if let Some(path) = directory {
            command["directory"] = path.into();
        }
        if let Some(card) = card.as_ref() {
            command["host"] = if card["source"] == "config" {
                json!({"id":card["id"],"source":"config","revision":card["revision"]})
            } else {
                card.clone()
            };
        }
        if shell == Some("") {
            command["local"] = true.into();
        } else if let Some(id) = shell {
            command["shell"] = id.into();
            command["clean"] = clean.into();
        }
        if let Some((id, attempt)) = duplicate {
            command["duplicate"] = id.into();
            command["sourceAttempt"] = attempt.into();
        } else if from.view != 0 {
            command["after"] = from.view.into();
            command["sourceAttempt"] = from.attempt.into();
        }
        let selecting = split.is_none();
        if let Some(position) = split {
            command["split"] = position;
        }
        if (!selecting || self.select(view))
            && let Some(id) = self.request(command)
        {
            if !selecting && let Some(deck) = &self.deck {
                deck.opening(view, id);
            }
            let mut panes = self.panes.borrow_mut();
            panes.iter_mut().find(|p| p.view == view).unwrap().opening = id;
        } else {
            self.remove(view);
        }
    }

    fn add_row(self: &Rc<Self>, view: u64, card: Option<&Value>) {
        let field = |v: &&Value, key: &str| v[key].as_str().unwrap_or_default().to_owned();
        let group = card.as_ref().map(|v| field(v, "id"));
        let config = card.is_some_and(|v| v["source"] == "config");
        let address = card.as_ref().map(|v| field(v, "address"));
        let label = card.as_ref().map_or_else(
            || tr("Local", "本机").into(),
            |v| format!("{} · {}", v["user"].as_str().unwrap_or_default(), v["port"]),
        );
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title(&label)
            .subtitle(tr("Connecting…", "连接中…"))
            .title_lines(1)
            .subtitle_lines(1)
            .activatable(true)
            .css_classes(["session"])
            .build();
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(tr("Close session", "关闭会话"))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        close.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.request_close(view)
        ));
        let editor = self.title_editor(view, &row, &close);
        let mark = marks::Mark::new();
        row.add_suffix(&mark.place);
        row.add_suffix(&close);
        let tab_button = self.deck.as_ref().map(|_| {
            let button = gtk::Button::builder()
                .css_classes(["flat", "tab-fold"])
                .visible(false)
                .valign(gtk::Align::Center)
                .focus_on_click(false)
                .build();
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.fold_tab(ui.first_view(view));
                }
            });
            row.add_prefix(&button);
            button
        });
        let host_icon = self.deck.as_ref().map(|_| {
            let icon = gtk::Image::builder().visible(false).pixel_size(16).build();
            row.add_prefix(&icon);
            icon
        });
        let current = self.pane().focus.get().view;
        let mut panes = self.panes.borrow_mut();
        let after = panes.iter().position(|p| p.view == current);
        let place = after.map_or(panes.len(), |i| i + 1);
        panes.insert(
            place,
            Pane {
                view,
                group,
                config,
                address: address.unwrap_or_default(),
                row,
                tab_button,
                host_icon,
                path_detail: Cell::new(false),
                editor,
                edit_attempt: Cell::default(),
                mark,
                session: Value::Null,
                told: Cell::new(std::time::Instant::now()),
                prompt: None,
                trust: None,
                control: None,
                opening: 0,
                edited: None,
                deferred: false,
                failure: None,
            },
        );
        drop(panes);
        self.arrange();
    }

    fn select(self: &Rc<Self>, view: u64) -> bool {
        let visible = self.visible_view(view);
        // An exit can precede the snapshot that clears its zoom.
        let view = if self.deck.is_none()
            && visible != view
            && self.panes.borrow().iter().any(|p| p.view == visible)
        {
            visible
        } else {
            view
        };
        if self.guard_editor(false, move |ui| {
            ui.select(view);
        }) {
            return false;
        }
        if !self.panes.borrow().iter().any(|p| p.view == view) {
            return false;
        }
        self.cancel_form();
        if let Some(deck) = &self.deck {
            deck.navigated();
            if self.visible_view(view) != view
                && self
                    .panes
                    .borrow()
                    .iter()
                    .any(|p| p.view == self.visible_view(view))
            {
                for v in self.views() {
                    v.pause();
                }
                if !self.reveal_pane(view, None) {
                    self.reconcile();
                    self.restore_page_focus();
                    return false;
                }
                return true;
            }
        }
        if !self.turn_to(view) {
            return false;
        }
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
        if self.deck.is_none() {
            self.pane().refresh();
        }
        if self
            .panes
            .borrow()
            .iter()
            .any(|p| p.view == view && p.deferred)
        {
            self.resume_tab(view);
            self.pane().refresh();
        }
        self.restore_page_focus();
        true
    }

    /// Makes it the current session, also behind an open page of hosts.
    fn turn_to(self: &Rc<Self>, view: u64) -> bool {
        if self.closing.get() {
            return false;
        }
        let group = {
            let panes = self.panes.borrow();
            let Some(pane) = panes.iter().find(|p| p.view == view) else {
                return false;
            };
            let first = self.first_view(view);
            panes
                .iter()
                .find(|p| p.view == first)
                .unwrap_or(pane)
                .group
                .clone()
        };
        if view != self.pane().focus.get().view {
            if let Some(offer) = self
                .panes
                .borrow_mut()
                .iter_mut()
                .find(|p| p.view == view)
                .and_then(|p| p.control.as_mut())
            {
                offer.dismissed = false;
            }
            if self.deck.is_none() {
                self.pane().bind(view);
            }
        }
        if self.deck.is_some() {
            self.show_panes(view);
        }
        self.unfold(group.as_deref());
        self.select_current();
        true
    }
    pub fn cycle(self: &Rc<Self>, back: bool) {
        let target = {
            let panes = self.panes.borrow();
            let Some(i) = panes
                .iter()
                .position(|p| p.view == self.pane().focus.get().view)
            else {
                return;
            };
            let n = panes.len();
            panes[if back { (i + n - 1) % n } else { (i + 1) % n }].view
        };
        self.select(target);
    }
    fn remove(self: &Rc<Self>, view: u64) {
        self.detach(view, &Value::Null);
    }

    fn detach(self: &Rc<Self>, view: u64, change: &Value) -> Option<(usize, Pane)> {
        let next = self.neighbor(view, change);
        let (i, pane) = {
            let mut panes = self.panes.borrow_mut();
            let i = panes.iter().position(|p| p.view == view)?;
            (i, panes.remove(i))
        };
        if let Some(deck) = &self.deck {
            deck.removed(view);
        }
        self.remove_session_row(pane.row.upcast_ref());
        self.arrange();
        self.show_news();
        if let Some((id, target, _)) = self.checking.get()
            && target == view
        {
            self.retire(id);
            self.end_check();
        }
        if self.pane().focus.get().view == view {
            self.pane().end_paste();
            self.pane().screen.clear();
            if let Some(next) = next {
                if self.controls.form.is_visible() {
                    self.turn_to(next);
                } else {
                    self.select(next);
                }
            } else if self.controls.form.is_visible() {
                self.pane().focus.set(Focus::default());
                self.pane().login.password.set_text("");
                self.pane().login.question.set(None);
            } else {
                self.shutdown();
            }
        }
        Some((i, pane))
    }
    fn update_header(&self, pane: &Pane) {
        if !gtk::prelude::WidgetExt::is_visible(&pane.editor) {
            self.title.set_title(&pane.row.title());
        }
        let host = pane.group.as_deref().and_then(|host| self.host_name(host));
        self.title
            .set_subtitle(host.as_deref().unwrap_or(&pane.address));
    }

    fn drain(self: &Rc<Self>) -> ControlFlow {
        // The worker publishes session identity before its image. Take the image
        // first, then drain notifications before deciding whether to display it.
        let images = std::iter::from_fn(|| self.host.take_frame()).collect::<Vec<_>>();
        let mut bytes = vec![0u8; 4096];
        let mut n = 0;
        loop {
            match self.host.poll(&mut bytes, &mut n) {
                protocol::EMPTY => break,
                protocol::MORE => bytes.resize(n, 0),
                protocol::OK => {
                    let Ok(item) = serde_json::from_slice::<Value>(&bytes[..n]) else {
                        self.shutdown();
                        continue;
                    };
                    if item["event"] == "stopped" {
                        for v in self.views() {
                            v.finish();
                        }
                        self.window.destroy();
                        return ControlFlow::Break;
                    }
                    if !self.closing.get() {
                        self.receive(item);
                    }
                }
                _ => {
                    // Nothing more will come from there.
                    self.shutdown();
                    for v in self.views() {
                        v.finish();
                    }
                    self.window.destroy();
                    return ControlFlow::Break;
                }
            }
        }
        for image in images {
            if let Some(pane) = self.pane_for(image.view) {
                pane.display(image);
            }
        }
        self.ask_frames(1);
        ControlFlow::Continue
    }
    fn receive(self: &Rc<Self>, event: Value) {
        if let Some(id) = event["id"].as_u64() {
            self.completed(id, event);
            return;
        }
        let Some(view) = event["view"].as_u64() else {
            return;
        };
        if event["event"] == "files" {
            if let Some(files) = &self.files {
                let mut event = event;
                files.receive(view, event["value"].take());
            }
            return;
        }
        let data = &event["value"];
        let kind = event["event"].as_str().unwrap_or_default();
        if self.backup_event(kind, data) {
            return;
        }
        if kind == "tabs" {
            self.tabs(data);
            self.reconcile();
            return;
        }
        if kind == "sections" {
            self.sections(data);
            return;
        }
        if kind == "storage" {
            self.report("storage", "layoutWrite", true);
            return;
        }
        if kind == "configChanged" {
            self.reload_sources();
            return;
        }
        if kind == "upload" {
            self.upload_event(view, data);
            return;
        }
        if kind == "exit" {
            self.upload_event(view, &json!({"state":"closed"}));
        }
        if self.launch_notice(view, kind, data) || self.undo_event(kind, view, data) {
            self.update_host_cards();
            return;
        }
        if kind == "exit" {
            self.detach(view, data);
            self.update_host_cards();
            return;
        }
        let target = self.pane_for(view);
        if kind == "pasteConfirm"
            && (view != self.pane().focus.get().view
                || self.controls.form.is_visible()
                || self.checking.get().is_some())
        {
            if data["closed"] != true {
                self.request(
                    json!({"op":"pasteDecision","view":view,"token":data["token"],"accept":false}),
                );
            }
            return;
        }
        if target
            .as_ref()
            .is_some_and(|pane| pane.receive(view, kind, data))
        {
            return;
        }
        let mut panes = self.panes.borrow_mut();
        let Some(p) = panes.iter_mut().find(|p| p.view == view) else {
            return;
        };
        match kind {
            "session" => {
                if let Some(target) = &target {
                    target.session_changed(view, &p.session, data);
                }
                if p.session["attempt"] != data["attempt"] {
                    p.edited = None;
                    p.control = None;
                    p.failure = None;
                    p.trust = None;
                    p.prompt = None;
                }
                if data["reason"] != p.session["reason"] {
                    p.failure = None;
                }
                p.session = data.clone();
                p.told.set(std::time::Instant::now());
                p.display();
                if data["stage"] == "disconnected" {
                    p.control = None;
                    p.prompt = None;
                }
            }
            "controlRequired"
                if data["attempt"] == p.session["attempt"]
                    && p.session["stage"] != "disconnected" =>
            {
                let offer = p.control.get_or_insert_with(Default::default);
                offer.challenge = data["challenge"] == true;
                offer.dismissed = false;
            }
            "passwordNotSaved"
                if data["attempt"].is_u64()
                    && data["attempt"] == p.session["attempt"]
                    && !data["command"].is_u64() =>
            {
                let address = p.session["host"]["address"]
                    .as_str()
                    .unwrap_or(&p.address)
                    .to_owned();
                drop(panes);
                self.error(&format!("{} — {}", address, message("passwordNotSaved")));
                return;
            }
            "trustNotSaved" => {
                let Some(trust) = p.trust.as_ref().filter(|t| t.matches(data)) else {
                    return;
                };
                let current = if trust.command.is_some() {
                    self.management_prompt(view, data)
                        && trust.owner == Some(p.session["attempt"].as_u64().unwrap_or(0))
                } else {
                    trust.owner.is_none() && p.session["attempt"] == trust.attempt
                };
                if !current {
                    return;
                }
                let trust = p.trust.take().unwrap();
                drop(panes);
                self.error(&trust.notice());
                return;
            }
            "ask"
                if data["attempt"].is_u64()
                    && data["attempt"] == p.session["attempt"]
                    && data["command"].as_u64() == p.control.as_ref().and_then(|o| o.command) =>
            {
                p.prompt = Some(data.clone())
            }
            "manageAsk"
                if self.management_prompt(view, data)
                    && data["ownerAttempt"] == p.session["attempt"].as_u64().unwrap_or(0) =>
            {
                p.prompt = Some(data.clone())
            }
            "dismiss" | "manageDismiss"
                if p.prompt.as_ref().is_some_and(|q| {
                    q["attempt"] == data["attempt"]
                        && q["ask"] == data["ask"]
                        && (q["command"] == data["command"]
                            || (kind == "dismiss"
                                && q["command"].is_u64()
                                && q["command"].as_u64()
                                    == p.control.as_ref().and_then(|o| o.command)))
                        && q["ownerAttempt"] == data["ownerAttempt"]
                }) =>
            {
                p.prompt = None
            }
            "error" => {
                drop(panes);
                self.report_session(view, error_code(&event));
                return;
            }
            _ => return,
        }
        drop(panes);
        self.update_host_cards();
        if kind == "session" {
            self.show_news();
            // A heading tells what the sessions below it have to say.
            self.arrange();
            self.show_remotes();
        }
        if let Some(target) = target {
            target.refresh();
            self.update_titles();
        }
    }

    fn retire(&self, id: u64) {
        // A reply may already be queued when the foreground check is cancelled.
        self.retired.borrow_mut().insert(id);
        self.host.cancel(id);
    }
    fn completed(self: &Rc<Self>, id: u64, event: Value) {
        if self.retired.borrow_mut().remove(&id) {
            return;
        }
        if self
            .files
            .as_ref()
            .is_some_and(|panel| panel.completed(id, &event))
            || self.layout_result(id, &event)
            || self.views().iter().any(|v| v.completed(id, &event))
            || self.restored(id, &event)
            || self.close_result(id, &event)
            || self.import_result(id, &event)
            || self.network_result(id, &event)
            || self.launcher_result(id, &event)
            || self.hosts_shells_result(id, &event)
            || self.backup_result(id, &event)
            || self.setting_result(id, &event)
            || self.remote_result(id, &event)
        {
            return;
        }
        let ok = event["status"] == "ok";
        if ok && let Some(actual) = event["data"]["view"].as_u64() {
            let provisional = self
                .panes
                .borrow()
                .iter()
                .find(|p| p.opening == id && p.view != actual && p.session.is_null())
                .map(|p| p.view);
            if let Some(view) = provisional {
                if self.pane().focus.get().view == view && !self.controls.form.is_visible() {
                    self.select(actual);
                }
                self.remove(view);
                return;
            }
        }
        if let Some((pending, action)) = self.controls.keys.pending.get()
            && pending == id
        {
            self.key_result(action, &event);
        } else if self.listing.get() == Some(id) {
            self.listing.set(None);
            self.hosts(&event);
        } else if let Some((pending, connect)) = self.saving.get()
            && pending == id
        {
            self.saving.set(None);
            self.controls.form.set_sensitive(true);
            if ok && connect {
                self.controls.hosts.from_pane.take();
                self.show_browse_page();
                self.open_pane(Some(event["data"].clone()));
            } else if ok {
                let card = &event["data"];
                if let Some((view, attempt)) = self.controls.hosts.from_pane.get() {
                    if let Some(pane) = self.panes.borrow_mut().iter_mut().find(|p| {
                        p.view == view
                            && p.session["attempt"] == attempt
                            && p.session["stage"] == "disconnected"
                            && !p.config
                            && p.group.as_deref() == card["id"].as_str()
                            && card["source"] == "saved"
                    }) {
                        pane.edited = Some(
                            json!({"source":"saved","id":card["id"],"revision":card["revision"]}),
                        );
                    }
                    self.show_browse_page();
                } else {
                    if self.controls.hosts.editing_page()
                        && self.controls.editing.borrow().is_none()
                    {
                        self.controls
                            .hosts
                            .reveal_host
                            .replace(card["id"].as_str().map(str::to_owned));
                    }
                    self.request_hosts_data();
                    self.show_browse_page();
                }
            } else {
                let code = error_code(&event);
                if self.controls.hosts.editing_page()
                    && matches!(code, "conflict" | "missing" | "read" | "write")
                {
                    self.show_editor_conflict(self.storage_error(code));
                } else {
                    self.host_error(code);
                    if self.controls.hosts.editing_page() {
                        self.show_error(connect);
                    } else {
                        self.draw_host_cards();
                    }
                }
            }
        } else if let Some((check, view, _)) = self.checking.get()
            && check == id
        {
            let local = if ok { &event["data"] } else { &Value::Null };
            self.finish_check(id, view, local);
        } else {
            let mut panes = self.panes.borrow_mut();
            let pane = panes.iter_mut().find(|p| p.opening == id);
            let code = error_code(&event);
            if let Some(p) = pane {
                p.opening = 0;
                // One that was given up may have gone back to what was there before.
                if ok || matches!(event["status"].as_str(), Some("cancelled" | "closed")) {
                    return;
                }
                p.session["stage"] = "disconnected".into();
                p.session["reason"] = code.into();
                p.prompt = None;
                p.failure = Some(self.session_error(code, p.config));
                let view = p.view;
                p.display();
                drop(panes);
                if let Some(target) = self.pane_for(view) {
                    target.refresh();
                }
                self.update_titles();
            } else if !ok {
                self.report("terminal", code, true);
            }
        }
    }
    fn restart(self: &Rc<Self>, alternative: bool) {
        let focus = self.pane().focus.get();
        let mut command = json!({"op":"restart","view":focus.view});
        if alternative {
            let panes = self.panes.borrow();
            let Some(pane) = panes.iter().find(|p| p.view == focus.view) else {
                return;
            };
            let field = match pane.session["alternative"].as_str() {
                Some("shell") => "useShell",
                Some("ssh") => "useSsh",
                _ => return,
            };
            command[field] = true.into();
            command["attempt"] = focus.attempt.into();
        }
        if !alternative
            && let Some(host) = self
                .panes
                .borrow()
                .iter()
                .find(|p| p.view == focus.view && p.session["attempt"] == focus.attempt)
                .and_then(|p| p.edited.clone())
        {
            command["host"] = host;
            command["attempt"] = focus.attempt.into();
        }
        if let Some(id) = self.request(command) {
            if let Some(p) = self
                .panes
                .borrow_mut()
                .iter_mut()
                .find(|p| p.view == focus.view)
            {
                p.opening = id;
                p.edited = None;
                p.failure = None;
                // Looking up the host can take as long as the keyring does.
                p.session["phase"] = "starting".into();
                p.session["stage"] = "connecting".into();
                p.session["reason"] = "".into();
            }
            self.pane().refresh();
            // The button that was pressed is gone, and the server can ask at once.
            self.restore_page_focus();
        }
    }
    fn should_confirm(&self) -> bool {
        self.panes.borrow().len() <= 1 || self.settings.enabled("confirmClose")
    }
    fn request_close(self: &Rc<Self>, view: u64) {
        if view == 0 && self.ending_session.get() {
            self.shutdown();
            return;
        }
        if view == 0 && self.closing_backups() {
            return;
        }
        if view == 0 && self.guard_editor(false, |ui| ui.request_close(0)) {
            return;
        }
        self.inspect_close(view, false);
    }
    fn inspect_close(self: &Rc<Self>, view: u64, force: bool) {
        self.cancel_drag();
        if self.closing.get() || self.confirming.get() || self.checking.get().is_some() {
            return;
        }
        if view != 0 && self.check_remote_close(view, force) {
            return;
        }
        if !force && view > 0 && !self.should_confirm() {
            if self.close_with_files(view, "", json!({"op":"close","view":view}), true) {
                return;
            }
            self.unconfirmed_close(view, json!({"op":"close","view":view}));
            return;
        }
        let local = |p: &Pane| p.view != view || p.group.is_none();
        if !self.panes.borrow().iter().all(local) {
            // It has no shell of this computer to ask about.
            self.decide_close(view, force, &json!({}));
            return;
        }
        let mut command = json!({"op":"foreground"});
        if view > 0 {
            command["view"] = view.into();
        }
        let id = self.next();
        if self.host.command(id, command.to_string().as_bytes()) != protocol::OK {
            let note = self.close_note(view, &json!({"local":null}));
            if !self.close_with_files(view, &note, json!({"op":"close","view":view}), false) {
                self.confirm_close(view, &note);
            }
            return;
        }
        self.checking.set(Some((id, view, force)));
        self.window.set_sensitive(false);
        glib::timeout_add_local_once(
            std::time::Duration::from_millis(1500),
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || {
                    if ui.checking.get() == Some((id, view, force)) {
                        ui.retire(id);
                        ui.finish_check(id, view, &Value::Null);
                    }
                }
            ),
        );
    }

    /// What closing one session or the window, which is 0, ends. Empty if nothing is lost.
    fn close_note(&self, view: u64, question: &Value) -> String {
        let mut question = question.clone();
        let panes = self.panes.borrow();
        let closes = panes.iter().filter(|p| view == 0 || p.view == view);
        let hosts = closes.filter_map(|p| {
            let host = p.group.as_deref()?;
            let name = self.host_name(host).unwrap_or_else(|| p.address.clone());
            Some(json!({"name":name,"stage":p.session["stage"],
                "destination":p.session["destination"],"moshWait":p.session["moshWait"]}))
        });
        question["hosts"] = hosts.collect();
        moke_desktop::session::closing::note(&question, chinese())
    }

    fn end_check(&self) {
        self.checking.set(None);
        self.window.set_sensitive(true);
        // Disabling the window can clear focus even if the active
        // session did not change and has no reason to take focus again.
        if gtk::prelude::GtkWindowExt::focus(&self.window).is_none() {
            self.restore_page_focus();
        }
    }

    fn finish_check(self: &Rc<Self>, id: u64, view: u64, local: &Value) {
        let Some((expected, target, force)) = self.checking.get() else {
            return;
        };
        if (expected, target) != (id, view) || self.closing.get() {
            return;
        }
        self.end_check();
        if view != 0 && !self.panes.borrow().iter().any(|p| p.view == view) {
            return;
        }
        self.decide_close(view, force, &json!({ "local": local }));
    }

    fn decide_close(self: &Rc<Self>, view: u64, force: bool, question: &Value) {
        let note = self.close_note(view, question);
        if self.close_with_files(
            view,
            &note,
            json!({"op":"close","view":view}),
            !force && view > 0 && self.panes.borrow().len() > 1,
        ) {
            return;
        }
        if !note.is_empty() {
            self.confirm_close(view, &note);
        } else if !force && view > 0 && self.panes.borrow().len() > 1 {
            self.unconfirmed_close(view, json!({"op":"close","view":view}));
        } else {
            self.close(view);
        }
    }
    fn close(&self, view: u64) {
        if view == 0 {
            self.shutdown();
        } else {
            if self.pane().focus.get().view == view {
                self.pane().login.password.set_text("");
            }
            self.request(json!({"op":"close","view":view}));
        }
    }
    fn resume_session(&self, event: gdk::EventType) {
        use gdk::EventType::{ButtonPress, KeyPress, Scroll, TouchBegin};
        if matches!(event, ButtonPress | KeyPress | Scroll | TouchBegin)
            && !self.closing.get()
            && self.ending_session.replace(false)
        {
            self.host.session_ending(false);
        }
    }

    fn shutdown(&self) {
        if self.closing.replace(true) {
            return;
        }
        let panel = self.import.take();
        if let Some(panel) = panel {
            panel.retire();
        }
        self.transport.take();
        self.stop_backups();
        if let Some(panel) = &self.files {
            panel.stop()
        }
        self.stop_network_panel();
        self.checking.take();
        for v in self.views() {
            v.stop();
        }
        self.controls.change.set_text("");
        gtk::prelude::GtkWindowExt::set_focus(&self.window, gtk::Widget::NONE);
        self.window.set_sensitive(false);
        self.save_bounds();
        self.host.shutdown();
    }
}
