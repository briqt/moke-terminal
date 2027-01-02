// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

pub(super) struct Watch {
    network: gio::NetworkMonitor,
    changed: Option<glib::SignalHandlerId>,
    wake: Option<gio::SignalSubscription>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(id) = self.changed.take() {
            self.network.disconnect(id);
        }
    }
}

impl Window {
    pub(super) fn watch_transport(self: &Rc<Self>) {
        let network = gio::NetworkMonitor::default();
        let owner = Rc::downgrade(self);
        let changed = network.connect_network_changed(move |_, _| {
            if let Some(ui) = owner.upgrade() {
                ui.transport_event("path");
            }
        });
        self.transport.replace(Some(Watch {
            network,
            changed: Some(changed),
            wake: None,
        }));

        // logind is optional. Never block the window waiting for the system bus.
        let owner = Rc::downgrade(self);
        gio::bus_get(gio::BusType::System, gio::Cancellable::NONE, move |bus| {
            let (Ok(bus), Some(ui)) = (bus, owner.upgrade()) else {
                return;
            };
            let mut slot = ui.transport.borrow_mut();
            let Some(watch) = slot.as_mut() else { return };
            watch.wake = Some(bus.subscribe_to_signal(
                Some("org.freedesktop.login1"),
                Some("org.freedesktop.login1.Manager"),
                Some("PrepareForSleep"),
                Some("/org/freedesktop/login1"),
                None,
                gio::DBusSignalFlags::NONE,
                move |signal| {
                    if signal.parameters.get::<(bool,)>() == Some((false,))
                        && let Some(ui) = owner.upgrade()
                    {
                        ui.transport_event("resume");
                    }
                },
            ));
        });
    }

    fn transport_event(&self, kind: &str) {
        if !self.closing.get() {
            self.request(json!({"op":"transportEvent","kind":kind}));
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Offer {
    pub(super) challenge: bool,
    pub(super) command: Option<u64>,
    pub(super) dismissed: bool,
    issue: Option<&'static str>,
}

impl PaneView {
    pub(super) fn install_control(self: &Rc<Self>) {
        let hint = &self.hint;
        hint.login.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.control_action(false)
        ));
        hint.dismiss.connect_clicked(glib::clone!(
            #[weak(rename_to=ui)]
            self,
            move |_| ui.control_action(true)
        ));
    }

    pub(super) fn show_control(&self, offer: &Offer) {
        let hint = &self.hint;
        hint.prefer_bottom.set(false);
        hint.alternative.set_visible(false);
        hint.edit.set_visible(false);
        hint.cancel.set_visible(false);
        hint.action.set_visible(false);
        let text = if offer.command.is_some() {
            tr("Connecting…", "连接中…")
        } else if offer.challenge {
            tr(
                "The host asks for more verification. Reconnect to restore the session list and port forwarding.",
                "主机要求额外验证，重新连接后才能恢复会话列表和端口转发。",
            )
        } else {
            tr(
                "Sign in to SSH again to restore the session list and port forwarding.",
                "重新登录 SSH 可恢复会话列表和端口转发。",
            )
        };
        let text = offer
            .issue
            .map_or_else(|| text.to_owned(), |issue| format!("{issue}\n{text}"));
        hint.text
            .set_single_line_mode(offer.issue.is_none() && !hint.text.wraps());
        hint.text.set_text(&text);
        hint.text.set_tooltip_text(Some(&text));
        hint.login.set_label(if offer.command.is_some() {
            tr("Cancel", "取消")
        } else {
            tr("Sign in", "登录")
        });
        hint.login
            .set_visible(!offer.challenge || offer.command.is_some());
        hint.dismiss.set_visible(offer.command.is_none());
        hint.bar.set_visible(true);
        self.place_hint();
    }

    fn control_action(self: &Rc<Self>, dismiss: bool) {
        let focus = self.focus.get();
        let Some(ui) = self.owner.upgrade() else {
            return;
        };
        let mut panes = ui.panes.borrow_mut();
        let Some(p) = panes.iter_mut().find(|p| {
            p.view == focus.view
                && p.session["attempt"] == focus.attempt
                && p.session["phase"] == "ready"
                && p.prompt.is_none()
        }) else {
            return;
        };
        let Some(offer) = &mut p.control else { return };
        if let Some(id) = offer.command {
            self.host.cancel(id);
        } else if dismiss {
            offer.dismissed = true;
        } else if !offer.challenge {
            offer.issue = None;
            offer.command =
                self.request(json!({"op":"controlLogin","view":p.view,"attempt":focus.attempt}));
        }
        drop(panes);
        self.refresh();
        if dismiss && self.screen.focus() == Some(focus) {
            self.focus_terminal();
        }
    }

    pub(super) fn control_result(self: &Rc<Self>, id: u64, result: &Value) -> bool {
        let Some(ui) = self.owner.upgrade() else {
            return false;
        };
        let mut panes = ui.panes.borrow_mut();
        let Some(p) = panes
            .iter_mut()
            .find(|p| p.control.as_ref().is_some_and(|o| o.command == Some(id)))
        else {
            return false;
        };
        if result["status"] == "ok" {
            p.control = None;
        } else if let Some(offer) = &mut p.control {
            offer.command = None;
            if result["status"] == "error" && !offer.challenge {
                offer.issue = moke_desktop::message::text(
                    &format!("control.{}", error_code(result)),
                    chinese(),
                );
            }
        }
        let target = ui.pane_for(p.view);
        let finished = p.control.is_none() && p.prompt.is_none();
        drop(panes);
        if let Some(target) = target {
            // Only from a button that goes. The user can be anywhere else by now.
            let held = target.hint.bar.focus_child().is_some();
            target.refresh();
            if finished && held {
                target.focus_terminal();
            }
        }
        true
    }
}
