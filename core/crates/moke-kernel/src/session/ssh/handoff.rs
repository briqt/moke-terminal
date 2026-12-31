// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::platform::NetworkDial;
use tokio::sync::oneshot;

/// The sole right to close a transport. Borrowers of the Arc own only their channels.
pub(crate) struct Owned {
    pub(super) route: Arc<SshSession>,
    pub(super) dial: Arc<NetworkDial>,
    pub(super) system: Option<TmuxSystem>,
}

impl Drop for Owned {
    fn drop(&mut self) {
        self.route.close();
    }
}

pub(crate) type SendRoute = oneshot::Sender<Owned>;
pub(crate) type Incoming = oneshot::Receiver<Owned>;

#[derive(Default)]
pub(crate) struct Outgoing(Mutex<State>);

#[derive(Default)]
enum State {
    #[default]
    Ineligible,
    Picker,
    Armed(SendRoute),
}

impl Outgoing {
    pub(crate) fn enable(&self) {
        *self.0.lock().unwrap() = State::Picker;
    }
    pub(crate) fn disarm(&self) {
        *self.0.lock().unwrap() = State::Ineligible;
    }
    pub(crate) fn offer(&self) -> Option<(SendRoute, Incoming)> {
        let state = self.0.lock().unwrap();
        match &*state {
            State::Ineligible => None,
            State::Armed(tx) if !tx.is_closed() => None,
            _ => Some(oneshot::channel()),
        }
    }
    pub(crate) fn arm(&self, sender: SendRoute) -> bool {
        let mut state = self.0.lock().unwrap();
        if matches!(*state, State::Ineligible)
            || matches!(&*state, State::Armed(tx) if !tx.is_closed())
        {
            return false;
        }
        *state = State::Armed(sender);
        true
    }
    pub(super) fn retire(&self, owner: Owned, stopped: bool) {
        let previous = std::mem::take(&mut *self.0.lock().unwrap());
        if let State::Armed(tx) = previous
            && stopped
            && !tx.is_closed()
            && owner.route.alive()
            && owner.dial.park(Arc::downgrade(&owner.route))
        {
            let _ = tx.send(owner);
        }
    }
}

/// A valid ticket identifies the opening, never the server or its current pins.
pub(super) async fn receive(
    platform: &Platform,
    options: &SshOptions,
    size: &watch::Receiver<Size>,
) -> Result<Option<(Owned, ShellChannel)>, SshError> {
    let (Some(expected), Some(command), Some(nonce)) =
        (&options.server, &options.startup, &options.observer)
    else {
        return Ok(None);
    };
    let port = &platform.port;
    let Some(mut incoming) = port.incoming_ssh(platform.root).await else {
        return Ok(None);
    };
    if tmux_plan::open(&incoming.target, false, None, false).as_ref() != Some(command) {
        return Ok(None);
    }
    let owner = tokio::select! {
        biased;
        _ = incoming.changes.changed() => return Ok(None),
        result = tokio::time::timeout(Duration::from_secs(3), incoming.receiver) => match result {
            Ok(Ok(owner)) => owner,
            _ => return Ok(None),
        }
    };
    if !owner.route.alive() || &owner.route.host_keys() != expected {
        return Ok(None);
    }
    let (Some(_), Some(script)) = terminal_command(
        TmuxCapability::Supported,
        nonce,
        Some(command),
        owner.route.requires_short_exec(),
    ) else {
        return Ok(None);
    };
    let authorized = || {
        incoming.session.approved()
            && owner.route.alive()
            && !incoming.changes.has_changed().unwrap_or(true)
    };
    // Do not strand a parked socket on a stalled host read. No command
    // has been submitted, so a missed checkout can still use normal login.
    let check = async {
        platform.confirm_route().await
            && port
                .storage
                .still_trusted(port, &platform.target, expected)
                .await
    };
    let checked = tokio::select! {
        _ = owner.route.wait_disconnected() => false,
        result = tokio::time::timeout(Duration::from_secs(3), check) => matches!(result, Ok(true)),
    };
    if !checked || !authorized() || !owner.dial.adopt(port, platform.root) {
        return Ok(None);
    }
    let pty = pty(*size.borrow());
    let Some(channel) = owner
        .route
        .open_scripted_shell(pty, &script, authorized)
        .await?
    else {
        return Ok(None);
    };
    // No retry after a terminal request was sent.
    platform.ask(platform.authenticated()).await?;
    if !authorized() {
        return Err(SshError::Cancelled);
    }
    Ok(Some((owner, channel)))
}
