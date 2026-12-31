// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::platform::NetworkDial;
use tokio::{sync::oneshot, time::timeout};

const RETIRE_START: Duration = Duration::from_millis(150);
const CHECK_LIMIT: Duration = Duration::from_secs(3);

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
pub(crate) struct Incoming {
    retiring: watch::Receiver<bool>,
    delivery: oneshot::Receiver<Owned>,
}

impl Incoming {
    pub(crate) async fn take(mut self) -> Option<Owned> {
        // Reopening an ended row may keep the picker until the new terminal
        // is ready. Only wait for teardown once it has actually started.
        tokio::select! {
            result = &mut self.delivery => return result.ok(),
            started = timeout(RETIRE_START, self.retiring.wait_for(|v| *v)) => {
                if !matches!(started, Ok(Ok(_))) {return None;}
            }
        }
        timeout(CHECK_LIMIT, self.delivery).await.ok()?.ok()
    }
}

impl Session {
    fn revoked(&self) -> bool {
        self.stopped() || self.resume.borrow().1 == Some(false)
    }

    pub(crate) fn offer_ssh(&self) -> Option<(SendRoute, Incoming)> {
        if self.revoked() {
            return None;
        }
        let state = self.outgoing.0.lock().unwrap();
        match &*state {
            State::Ineligible => return None,
            State::Armed(tx) if !tx.is_closed() => return None,
            _ => (),
        }
        let (tx, delivery) = oneshot::channel();
        Some((
            tx,
            Incoming {
                retiring: self.stop.subscribe(),
                delivery,
            },
        ))
    }
}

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
    let Some(incoming) = port.incoming_ssh(platform.root).await else {
        return Ok(None);
    };
    if tmux_plan::open(&incoming.target, false, None, false).as_ref() != Some(command) {
        return Ok(None);
    }
    let Some(owner) = incoming.receiver.take().await else {
        return Ok(None);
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
    let session = &incoming.session;
    let mut changes = port.handoff_changes.subscribe();
    changes.mark_changed();
    let verified = validate(platform, session, &owner.route, expected, &mut changes).await;
    if !verified || !owner.dial.adopt(port, platform.root) {
        return Ok(None);
    }
    let pty = pty(*size.borrow());
    let check = || async {
        let mut latest = changes.clone();
        validate(platform, session, &owner.route, expected, &mut latest).await
    };
    #[cfg(test)]
    let check = || async {
        if let Some(before) = &port.before_handoff_check {
            before().await;
        }
        check().await
    };
    let Some(channel) = owner.route.open_scripted_shell(pty, &script, check).await? else {
        return Ok(None);
    };
    // The command is committed. Unrelated writes cannot fail an open terminal.
    platform.ask(platform.authenticated()).await?;
    if session.revoked() || !owner.route.alive() {
        return Err(SshError::Cancelled);
    }
    Ok(Some((owner, channel)))
}

async fn validate(
    platform: &Platform,
    session: &Session,
    route: &SshSession,
    expected: &HostKeys,
    changes: &mut watch::Receiver<()>,
) -> bool {
    // A store notification covers every host. Validate this route against
    // current data and repeat if either block changed during the read.
    let check = async {
        loop {
            if !session.approved() {
                session.await_review().await;
                if !session.approved() {
                    return false;
                }
                changes.mark_changed();
            }
            match changes.has_changed() {
                Ok(false) => return route.alive(),
                Err(_) => return false,
                Ok(true) => (),
            }
            changes.borrow_and_update();
            let port = &platform.port;
            if !platform.confirm_route().await
                || !port
                    .storage
                    .still_trusted(port, &platform.target, expected)
                    .await
            {
                return false;
            }
        }
    };
    tokio::select! {
        _ = route.wait_disconnected() => false,
        result = timeout(CHECK_LIMIT, check) => matches!(result, Ok(true)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn reopening_an_ended_row_does_not_wait_for_the_picker_to_close() {
        // The host cannot close the source until the destination is ready.
        let (_source, retiring) = watch::channel(false);
        let (sender, delivery) = oneshot::channel();
        let incoming = Incoming { retiring, delivery };
        assert!(
            timeout(Duration::from_millis(250), incoming.take())
                .await
                .unwrap()
                .is_none()
        );
        assert!(sender.is_closed());
    }
}

#[cfg(test)]
mod late_pin;
