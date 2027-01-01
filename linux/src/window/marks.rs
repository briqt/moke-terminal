// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a session has to say without words, at the end of its row. Each mark has a shape of its
//! own, so none of them depends on its color.
use super::*;
use std::f64::consts::{FRAC_PI_2, TAU};

const SIZE: i32 = 16;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    None,
    Progress,
    Attention,
    Unread,
    Failed,
    Disconnected,
    Ended,
}

impl Kind {
    fn read(name: &str) -> Self {
        match name {
            "progress" => Self::Progress,
            "attention" => Self::Attention,
            "unread" => Self::Unread,
            "failed" => Self::Failed,
            "disconnected" => Self::Disconnected,
            "ended" => Self::Ended,
            _ => Self::None,
        }
    }
}

/// It keeps its place while there is none, so that a title never gets shorter by one.
#[derive(Clone)]
pub(super) struct Mark {
    pub place: gtk::Stack,
    drawn: gtk::DrawingArea,
    busy: gtk::Spinner,
    kind: Rc<Cell<Kind>>,
}

impl Mark {
    pub fn new() -> Self {
        let kind = Rc::new(Cell::new(Kind::None));
        let drawn = gtk::DrawingArea::builder()
            .content_width(SIZE)
            .content_height(SIZE)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let shown = kind.clone();
        drawn.set_draw_func(move |area, cr, width, height| {
            draw(shown.get(), area, cr, width, height)
        });
        let busy = gtk::Spinner::new();
        let place = gtk::Stack::builder()
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .build();
        place.add_child(&drawn);
        place.add_child(&busy);
        for change in ["dark", "high-contrast"] {
            adw::StyleManager::default().connect_notify_local(
                Some(change),
                glib::clone!(
                    #[weak]
                    drawn,
                    move |_, _| drawn.queue_draw()
                ),
            );
        }
        Self {
            place,
            drawn,
            busy,
            kind,
        }
    }

    pub fn show(&self, name: &str) {
        let kind = Kind::read(name);
        if self.kind.replace(kind) == kind {
            return;
        }
        let busy = kind == Kind::Progress;
        self.busy.set_spinning(busy);
        if busy {
            self.place.set_visible_child(&self.busy);
        } else {
            self.place.set_visible_child(&self.drawn);
            self.drawn.queue_draw();
        }
    }
}

fn draw(kind: Kind, area: &gtk::DrawingArea, cr: &gtk::cairo::Context, width: i32, height: i32) {
    let style = adw::StyleManager::default();
    let ink = area.color();
    let own = |dark: u32, light: u32| match style.is_high_contrast() {
        true => ink,
        false => {
            let rgb = if style.is_dark() { dark } else { light };
            let part = |shift: u32| (rgb >> shift & 255) as f32 / 255.;
            gdk::RGBA::new(part(16), part(8), part(0), 1.)
        }
    };
    let (x, y) = (f64::from(width) / 2., f64::from(height) / 2.);
    let circle = |radius: f64| cr.arc(x, y, radius, 0., TAU);
    let color = match kind {
        Kind::Attention => own(0xd9532c, 0xbc3d17),
        Kind::Failed | Kind::Disconnected => own(0xeb7697, 0xa6244a),
        Kind::Ended if !style.is_high_contrast() => ink.with_alpha(0.65),
        _ => ink,
    };
    cr.set_source_color(&color);
    match kind {
        Kind::None | Kind::Progress => return,
        Kind::Attention => {
            let (half, round) = (4., 2.);
            for (turn, (dx, dy)) in [(1., -1.), (1., 1.), (-1., 1.), (-1., -1.)]
                .into_iter()
                .enumerate()
            {
                let from = (turn as f64 - 1.) * FRAC_PI_2;
                let (cx, cy) = (x + dx * (half - round), y + dy * (half - round));
                cr.arc(cx, cy, round, from, from + FRAC_PI_2);
            }
            cr.close_path();
        }
        Kind::Unread => circle(3.),
        Kind::Failed => circle(3.5),
        Kind::Disconnected | Kind::Ended => {
            circle(3.25);
            cr.set_line_width(1.5);
            let _ = cr.stroke();
            return;
        }
    }
    let _ = cr.fill();
}

/// What the rows of sessions, and the strips that float above the terminal, add to the style of
/// the system. Nothing of the text below may show through a strip.
pub(super) fn install_style() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(
        "row.host, row.others { min-height: 28px; }
         row.host:not(:first-child) { margin-top: 8px; }
         row.session.news label.title { font-weight: bold; }
         row.session.over label.title { opacity: 0.6; }
         .paste-shade { background-color: alpha(black, 0.15); }
         .above-terminal {
             color: @popover_fg_color;
             background-color: @popover_bg_color;
         }
         .toolbar.above-terminal:not(.card) {
             padding: 12px;
             border: 1px solid @borders;
             border-radius: 15px;
             box-shadow: 0 2px 8px 2px alpha(black, 0.13);
         }",
    );
    if let Some(display) = gdk::Display::default() {
        let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
        gtk::style_context_add_provider_for_display(&display, &provider, priority);
    }
}

impl Pane {
    /// Whether its second line changes with the time.
    fn ticks(&self) -> bool {
        self.session["stage"] == "ready"
            && matches!(self.session["detail"].as_str(), Some("running" | "done"))
    }
    pub(super) fn wants_user(&self) -> bool {
        self.session["mark"] == "attention"
    }
}

impl Window {
    /// Tells how many sessions need the user while the list of them is out of sight, and goes on
    /// with what depends on the time.
    pub(super) fn show_news(self: &Rc<Self>) {
        let panes = self.panes.borrow();
        let waiting = panes.iter().filter(|p| p.wants_user()).count();
        let ticks = panes.iter().any(Pane::ticks);
        drop(panes);
        let news = &self.controls.news;
        news.mark.show(if waiting > 0 { "attention" } else { "" });
        news.mark.place.set_visible(waiting > 0);
        news.button
            .set_tooltip_text(Some(&match (waiting, chinese()) {
                (0, _) => tr("Show sessions", "显示会话").to_owned(),
                (1, false) => "1 session needs attention".to_owned(),
                (n, false) => format!("{n} sessions need attention"),
                (n, true) => format!("{n} 个会话需要处理"),
            }));
        if ticks && !news.ticking.get() {
            self.keep_time();
        }
    }

    /// Keeps the times in the list right while somebody can read them.
    pub(super) fn keep_time(self: &Rc<Self>) {
        let ticking = &self.controls.news.ticking;
        if !self.tell_time() || ticking.replace(true) {
            return;
        }
        let ui = Rc::downgrade(self);
        glib::timeout_add_seconds_local(1, move || {
            let Some(ui) = ui.upgrade() else {
                return ControlFlow::Break;
            };
            let on = ui.tell_time();
            ui.controls.news.ticking.set(on);
            if on {
                ControlFlow::Continue
            } else {
                ControlFlow::Break
            }
        });
    }

    /// Says whether it has to be told again.
    fn tell_time(&self) -> bool {
        if self.sight.covered() || !self.split.shows_sidebar() {
            return false;
        }
        let panes = self.panes.borrow();
        let ticking = panes.iter().filter(|p| p.ticks());
        ticking.map(Pane::display).count() > 0
    }

    /// Goes to the next session that needs the user, in the order of the list.
    pub fn next_waiting(self: &Rc<Self>) {
        let target = {
            let panes = self.panes.borrow();
            let current = self.pane().focus.get().view;
            let start = panes.iter().position(|p| p.view == current).unwrap_or(0);
            let (before, after) = panes.split_at((start + 1).min(panes.len()));
            let mut all = after.iter().chain(before);
            all.find(|p| p.wants_user()).map(|p| p.view)
        };
        if let Some(view) = target {
            self.select(view);
        }
    }
}

/// The button that shows the list again, with a mark while a session needs the user.
pub(super) struct News {
    pub button: gtk::Button,
    mark: Mark,
    ticking: Cell<bool>,
}

impl News {
    pub fn new() -> Self {
        let mark = Mark::new();
        mark.place.set_halign(gtk::Align::End);
        mark.place.set_valign(gtk::Align::Start);
        mark.place.set_can_target(false);
        mark.place.set_visible(false);
        let picture = gtk::Overlay::new();
        picture.set_child(Some(&gtk::Image::from_icon_name("sidebar-show-symbolic")));
        picture.add_overlay(&mark.place);
        let button = gtk::Button::builder().child(&picture).build();
        button.add_css_class("image-button");
        Self {
            button,
            mark,
            ticking: Cell::default(),
        }
    }
}
