// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether anybody can see the terminal. While nobody can, the host draws nothing and asks for
//! nothing, and whatever happens in the session is news.
use super::*;
use std::time::{Duration, Instant};

/// A window that waits so long for its next frame is not on show.
const LATE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Sight {
    /// The window is minimized or on another workspace, as the desktop says. Not every desktop
    /// does, and GTK passes it on with the next frame, which may never come.
    told: Cell<bool>,
    /// No desktop wants frames of a window that cannot be seen. This one still waits for its own.
    still: Cell<bool>,
    /// Since when a frame is asked for, and how many more to ask for. The first one is always
    /// drawn. The next waits until the desktop has shown it.
    asked: Cell<Option<(Instant, u8)>>,
    waiting: Cell<bool>,
}

impl Sight {
    pub fn covered(&self) -> bool {
        self.told.get() || self.still.get()
    }
}

impl Window {
    pub(super) fn install_sight(self: &Rc<Self>) {
        self.split.connect_show_sidebar_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.keep_time()
        ));
        self.window.connect_is_active_notify(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| {
                // It may only be on its way out of sight.
                glib::timeout_add_local_once(
                    Duration::from_secs(1),
                    glib::clone!(
                        #[weak]
                        ui,
                        move || ui.ask_frames(2)
                    ),
                );
            }
        ));
        self.window.connect_realize(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |window| {
                let surface = window.surface().and_downcast::<gdk::Toplevel>();
                let Some((toplevel, clock)) = surface.zip(window.frame_clock()) else {
                    return;
                };
                toplevel.connect_state_notify(glib::clone!(
                    #[weak]
                    ui,
                    move |toplevel| {
                        use gdk::ToplevelState as State;
                        let away = State::MINIMIZED | State::SUSPENDED;
                        let away = toplevel.state().intersects(away);
                        ui.cover(away);
                    }
                ));
                clock.connect_after_paint(glib::clone!(
                    #[weak]
                    ui,
                    move |_| {
                        let asked = ui.sight.asked.take();
                        if ui.sight.still.replace(false) {
                            ui.look_again();
                        } else if let Some((_, more @ 1..)) = asked {
                            ui.ask_frames(more);
                        }
                    }
                ));
            }
        ));
    }

    pub(super) fn cover(self: &Rc<Self>, away: bool) {
        if self.sight.told.replace(away) != away {
            self.look_again();
        }
    }

    fn look_again(self: &Rc<Self>) {
        self.clipboard_visibility();
        self.pane.refresh();
        self.keep_time();
    }

    /// Finds out whether a window that nobody works in is still on show.
    pub(super) fn ask_frames(self: &Rc<Self>, frames: u8) {
        let sight = &self.sight;
        if self.window.is_active() || self.closing.get() || sight.covered() {
            return;
        }
        if sight.asked.get().is_none() {
            sight.asked.set(Some((Instant::now(), frames - 1)));
            self.window.queue_draw();
        }
        if !sight.waiting.replace(true) {
            self.await_frame(LATE);
        }
    }

    fn await_frame(self: &Rc<Self>, time: Duration) {
        glib::timeout_add_local_once(
            time,
            glib::clone!(
                #[weak(rename_to=ui)]
                self,
                move || {
                    let asked = ui.sight.asked.get().map(|(since, _)| since.elapsed());
                    match asked {
                        Some(time) if time < LATE => ui.await_frame(LATE - time),
                        late => {
                            ui.sight.waiting.set(false);
                            if late.is_some() && !ui.sight.still.replace(true) {
                                ui.look_again();
                            }
                        }
                    }
                }
            ),
        );
    }
}

impl PaneView {
    pub fn bound(&self) -> bool {
        !self.released.get()
    }

    pub(super) fn withdraw(self: &Rc<Self>, focus: Focus) {
        let status = self.host.withdraw(focus);
        if status == protocol::BUSY {
            let ui = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(16), move || {
                if let Some(ui) = ui.upgrade() {
                    ui.withdraw(focus);
                }
            });
        } else {
            self.submitted(status);
        }
    }

    pub(super) fn bind(self: &Rc<Self>, view: u64) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        self.dismiss_fingerprint();
        self.end_paste();
        self.close_find(false);
        self.reset_pointer();
        self.login.password.set_text("");
        self.login.question.set(None);
        self.screen.clear();
        if !self.released.replace(true) {
            self.withdraw(self.focus.get());
        }
        self.focus.set(Focus {
            view,
            binding: owner.next(),
            ..Focus::default()
        });
    }

    pub(super) fn last_size(&self) -> Size {
        let grid = self.screen.grid();
        self.size.get().unwrap_or_else(|| {
            grid.size(
                120 * grid.width + 2 * PAD,
                30 * grid.height + 2 * PAD,
                self.screen.scale_factor(),
            )
        })
    }

    /// Whether the terminal of the session is out of sight, whatever took its place. Before a
    /// session has one, what it asks for on the way is looked at instead.
    fn unseen(&self) -> bool {
        let step = self.login.ask.is_visible() || self.remote.panel.is_visible();
        let Some(ui) = self.owner.upgrade() else {
            return true;
        };
        let running = |p: &Pane| p.session["stage"] == "ready";
        let view = self.focus.get().view;
        let running = ui
            .panes
            .borrow()
            .iter()
            .any(|p| p.view == view && running(p));
        !self.screen.is_visible() && (running || !step)
    }

    /// Lets go of the picture once nobody can see it. Says whether it was taken again since, which
    /// is under another binding: nothing that was meant for the one before arrives any more.
    pub(super) fn watch(self: &Rc<Self>) -> bool {
        let hidden = self.unseen();
        let mut focus = self.focus.get();
        if self.closing.get() || focus.view == 0 || self.released.get() == hidden {
            return false;
        }
        if hidden {
            self.close_find(false);
            self.withdraw(focus);
            self.released.set(true);
            return false;
        }
        let Some(owner) = self.owner.upgrade() else {
            return false;
        };
        focus.binding = owner.next();
        let mut status = self.host.surface(focus, self.last_size());
        if status == protocol::OK {
            status = self.host.current(focus);
            if status != protocol::OK {
                self.withdraw(focus);
            }
        }
        if status == protocol::BUSY {
            glib::timeout_add_local_once(
                Duration::from_millis(16),
                glib::clone!(
                    #[weak(rename_to=ui)]
                    self,
                    move || ui.refresh()
                ),
            );
        } else if self.submitted(status) {
            self.released.set(false);
            self.focus.set(focus);
            return true;
        }
        false
    }

    #[cfg(test)]
    pub(super) fn has_picture(&self) -> bool {
        self.bound() && self.owner.upgrade().is_some_and(|w| !w.sight.covered())
    }
}
