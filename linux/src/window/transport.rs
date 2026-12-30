// Copyright (C) 2026 briqt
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
