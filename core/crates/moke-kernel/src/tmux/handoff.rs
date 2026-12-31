// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Only the claimed opening may join a retiring picker to its replacement.
//! Registration, opening the screen, and the host's Opened reply may race.
use super::*;
use crate::session::{Incoming, Outgoing};
use moke_domain::{EffectiveTarget, TmuxSessionRef};
use std::sync::Weak;

pub(crate) struct Replacement {
    pub receiver: Incoming,
    pub session: crate::session::Session,
    pub target: TmuxSessionRef,
    pub changes: watch::Receiver<()>,
}

const LIFETIME: Duration = Duration::from_secs(5);

pub(super) struct Offer {
    pub job: u64,
    pub until: Duration,
    pub changes: watch::Receiver<()>,
    pub destination: Option<String>,
    source: Weak<Outgoing>,
    source_id: String,
    route: Arc<EffectiveTarget>,
    epoch: i64,
    ticket: u64,
    target: TmuxSessionRef,
    incoming: Option<Incoming>,
    send: Option<crate::session::SendRoute>,
}

impl Driver {
    pub(super) fn withdraw_offers(&mut self, scope: &TmuxScope) {
        self.offers.retain(|o| {
            o.source_id != scope.connection_id
                && o.destination.as_ref() != Some(&scope.connection_id)
        });
    }

    pub(super) fn offer(&mut self, id: OperationId) {
        if self.offers.len() >= REQUESTS {
            return;
        }
        let Some(p) = self.lookup(id) else { return };
        let E::OpenSession {
            step,
            ticket,
            target,
            take_over: false,
            ssh_fallback: false,
        } = &p.task.effect
        else {
            return;
        };
        let Some(n) = self.native(&step.scope) else {
            return;
        };
        if n.ended
            || n.target.host.use_mosh
            || !n.session.approved()
            || n.port.configured_ssh.is_some()
        {
            return;
        }
        let Some((send, incoming)) = n.session.outgoing.offer() else {
            return;
        };
        self.offers.push(Offer {
            job: step.op_id,
            until: self.time + LIFETIME,
            changes: n.port.handoff_changes.subscribe(),
            source: Arc::downgrade(&n.session.outgoing),
            source_id: n.scope.connection_id.clone(),
            destination: None,
            route: n.target.clone(),
            epoch: step.scope.network_epoch,
            ticket: *ticket,
            target: target.clone(),
            send: Some(send),
            incoming: Some(incoming),
        });
    }

    pub(super) fn opened(&mut self, job: u64, destination: Option<String>) {
        let Some(index) = self.offers.iter().position(|o| o.job == job) else {
            return;
        };
        let mut offer = self.offers.swap_remove(index);
        let Some(id) = destination else { return };
        if offer.destination.as_ref().is_some_and(|d| *d != id) {
            return;
        }
        let Some(source) = offer.source.upgrade() else {
            return;
        };
        // Only an accepted reply arms the source. A cancelled or rejected
        // candidate cannot keep an otherwise closing connection alive.
        let Some(sender) = offer.send.take() else {
            return;
        };
        if source.arm(sender) && offer.incoming.is_some() {
            offer.destination = Some(id);
            self.offers.push(offer);
        }
    }

    fn incoming(&mut self, op: OperationId) -> Option<Replacement> {
        let link = self
            .links
            .values()
            .find(|l| l.native.as_ref().is_some_and(|n| n.op == op))?;
        let n = link.native.as_ref()?;
        let hub = self.hub.lock().unwrap();
        let reg = hub.registration(&n.scope)?;
        let TmuxIntent::Open {
            target,
            take_over: false,
        } = &reg.intent
        else {
            return None;
        };
        let index = self.offers.iter().position(|o| match &o.destination {
            Some(id) => *id == n.scope.connection_id,
            None => o.ticket == reg.ticket && o.route.host.id == reg.host_id,
        })?;
        let offer = &mut self.offers[index];
        if n.ended
            || !n.session.approved()
            || !reg.persistent
            || reg.network_id.as_ref() != n.target.network.as_ref().map(|network| &network.id)
            || reg.uses_mosh
            || reg.ssh_fallback
            || offer.ticket != reg.ticket
            || !hub.is_current(&reg.host_id, reg.ticket)
            || reg.host_id != n.target.host.id
            || offer.route != n.target
            || offer.epoch != n.scope.network_epoch
            || offer.target != *target
        {
            self.offers.swap_remove(index);
            return None;
        }
        let incoming = Replacement {
            receiver: offer.incoming.take()?,
            session: n.session.clone(),
            target: target.clone(),
            changes: offer.changes.clone(),
        };
        if offer.send.is_some() {
            // The destination started before Opened. Bind the sender to this
            // exact ID now and require the same ID on confirmation.
            offer.destination = Some(n.scope.connection_id.clone());
        } else {
            self.offers.swap_remove(index);
        }
        Some(incoming)
    }
}

impl Port {
    pub(crate) async fn incoming_ssh(&self, op: OperationId) -> Option<Replacement> {
        self.dispatch(move |l, _| l.tmux.run(|t| t.incoming(op))?)
            .await
            .ok()
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::fake::{connector, open, port, seed};
    use moke_domain::TmuxWireServer;

    fn op(serial: u64) -> OperationId {
        OperationId {
            instance: 1,
            serial,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_ticketed_destination_can_collect_once_in_either_order() {
        for step in [
            "early", "late", "cancel", "expiry", "auth", "epoch", "ticket", "trust",
        ] {
            let port = port();
            let old = open(&port, op(1), connector(std::future::pending())).await;
            let new = open(&port, op(2), connector(std::future::pending())).await;
            let mut t = Driver::new(1);
            let mut seed = seed();
            let target = TmuxSessionRef {
                server: TmuxWireServer {
                    pid: 44,
                    started: 100,
                    socket_path: "/socket".into(),
                    boot_id: "01234567-1234-1234-1234-123456789abc".into(),
                    started_ticks: 4,
                    socket_device: 2,
                    socket_inode: 3,
                },
                id: "$1".into(),
                created: 44,
                name: "work".into(),
            };
            let host_id = seed.target.host.id.clone();
            let mut reg = TmuxRegistration {
                scope: seed.scope(),
                host_id: host_id.clone(),
                network_id: None,
                intent: TmuxIntent::None,
                ready: None,
                ticket: 0,
                persistent: true,
                uses_mosh: false,
                ssh_fallback: false,
                desktop: true,
            };
            let executor = moke_ssh::runtime::SshExecutor::new(port.handle.clone());
            assert!(t.register(reg.clone()).accepted);
            old.outgoing.enable();
            t.attach(
                op(1),
                &seed,
                old.clone(),
                port.clone(),
                executor.clone(),
                false,
            );
            let ticket = t
                .input(I::Issue {
                    host_id: host_id.clone(),
                })
                .ticket
                .unwrap();
            let key = TmuxStep {
                scope: seed.scope(),
                op_id: 3,
                step_id: 4,
            };
            let mut delivery = TmuxDelivery::default();
            t.queue(
                &mut delivery,
                key.clone(),
                E::OpenSession {
                    step: key,
                    target: target.clone(),
                    ticket,
                    take_over: false,
                    ssh_fallback: false,
                },
            );
            t.offer(delivery.tasks[0].id);
            assert_eq!(t.offers.len(), 1);
            seed.id = "new".into();
            match step {
                "epoch" => seed.epoch += 1,
                "auth" => seed.target.host.auth = moke_domain::RouteAuth::TailscaleSsh,
                "trust" => {
                    port.handoff_changes.send_replace(());
                    t.advance(Duration::ZERO);
                }
                _ => (),
            }
            reg.scope = seed.scope();
            reg.intent = TmuxIntent::Open {
                target,
                take_over: false,
            };
            reg.ticket = if step == "ticket" {
                t.input(I::Issue { host_id }).ticket.unwrap()
            } else {
                ticket
            };
            assert!(t.register(reg).accepted);
            t.attach(op(2), &seed, new.clone(), port.clone(), executor, false);
            let mut early =
                (step == "early" || step == "cancel").then(|| t.incoming(op(2)).unwrap());
            let destination = if step == "cancel" { "other" } else { "new" };
            t.opened(3, Some(destination.into()));
            if step == "expiry" {
                t.advance(LIFETIME);
            }
            if step == "cancel" {
                assert!(matches!(
                    early.as_mut().unwrap().receiver.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Closed)
                ));
            }
            let receiver = early.or_else(|| t.incoming(op(2)));
            assert_eq!(
                receiver.is_some(),
                matches!(step, "early" | "late" | "cancel"),
                "{step}"
            );
            assert!(t.incoming(op(2)).is_none());
            assert_eq!(
                old.outgoing.offer().is_none(),
                matches!(step, "early" | "late"),
                "{step}"
            );
            old.stop();
            new.stop();
        }
    }
}
