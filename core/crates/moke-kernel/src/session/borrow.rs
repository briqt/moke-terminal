// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::{
    TmuxScope, TmuxSystem,
    tmux_machine::{TmuxReadPlan, TmuxReady, TmuxWritePlan},
};
use tokio::sync::Semaphore;

/// Observations of one terminal that may wait for their channel to open. An
/// open that nobody answers keeps its place until the connection ends, and a
/// few of those must not end the observation.
pub(super) const OPENINGS: usize = 4;

pub(super) struct Access {
    /// Revokes forwarding when the access ends.
    pub(super) _grant: crate::forward::Grant,
    pub(super) lender: Lender,
    pub(super) openings: Arc<Semaphore>,
    pub(super) scope: TmuxScope,
    /// What the probe of this very connection found.
    pub(super) system: Option<TmuxSystem>,
}
/// What may run beside the terminal, on its own connection.
pub(crate) enum Errand {
    Read(TmuxReadPlan),
    /// How the wheel behaves for a desktop. Its host keeps no password that
    /// could authorize another connection, and nobody is to be asked for one
    /// because of the wheel.
    Scroll(TmuxWritePlan),
}
impl Errand {
    fn ready(&self) -> &TmuxReady {
        match self {
            Self::Read(plan) => &plan.ready,
            Self::Scroll(plan) => &plan.ready,
        }
    }
    fn command(&self, system: Option<TmuxSystem>) -> Option<String> {
        match self {
            Self::Read(plan) => plan.command(system),
            Self::Scroll(plan) => plan.command(),
        }
    }
}
/// The connection a session is on, for something beside its terminal. It is
/// the session's: whoever borrows it ends only channels of its own.
pub(crate) struct Borrowed {
    pub(crate) route: Arc<SshSession>,
    /// Keeps it from being retired for want of use.
    pub(crate) hold: Option<Hold>,
}
impl Session {
    /// Never asks the user to sign in. With `server`, a session on any other
    /// one lends nothing: a pooled connection may first have to be made, which
    /// signs in there.
    pub(crate) async fn borrow(&self, server: Option<&HostKeys>) -> Result<Borrowed, Unreached> {
        let lender = self
            .turn(|d| {
                let access = d.access.as_ref()?;
                (d.stage == Stage::Ready).then(|| access.lender.clone())
            })
            .await
            .ok()
            .flatten()
            .ok_or(Unreached::Failed)?;
        if let Some(server) = server
            && !self.server().is_some_and(|here| server.same_servers(&here))
        {
            return Err(Unreached::OtherServer);
        }
        match lender {
            Lender::Route(route) => Ok(Borrowed { route, hold: None }),
            Lender::Pool(pool) => {
                let (route, hold) = pool.hold().await?;
                Ok(Borrowed {
                    route,
                    hold: Some(hold),
                })
            }
        }
    }
    pub(crate) async fn errand(
        &self,
        scope: TmuxScope,
        errand: Errand,
    ) -> Result<String, Unreached> {
        let failed = Unreached::Failed;
        let ready = errand.ready().clone();
        let (lender, openings, system) = self
            .turn(move |d| {
                let access = d.access.as_ref()?;
                (d.stage == Stage::Ready
                    && access.scope == scope
                    && d.ready.as_ref() == Some(&ready))
                .then(|| {
                    (
                        access.lender.clone(),
                        access.openings.clone(),
                        access.system,
                    )
                })
            })
            .await
            .ok()
            .flatten()
            .ok_or(failed)?;
        let script = errand.command(system).ok_or(failed)?;
        // Output arriving during the read must count towards the next one.
        if matches!(errand, Errand::Read(_)) {
            self.output.store(false, Ordering::Release);
        }
        let route = match lender {
            Lender::Route(route) => route,
            Lender::Pool(pool) => {
                let result = pool.command(script).await?;
                return if *self.stop.borrow() {
                    Err(failed)
                } else {
                    Ok(result)
                };
            }
        };
        // The place stays with the open, also after nobody waits for it.
        let opening = openings.try_acquire_owned().map_err(|_| failed)?;
        let exec = route.clone();
        // Keep ownership of a pending channel OPEN even when the caller leaves.
        let result = route
            .executor()
            .handle()
            .spawn(async move {
                let opened = exec.open_exec_holding(opening).await;
                let (channel, opening) = opened.map_err(|_| failed)?;
                drop(opening);
                ssh::output(&channel, &script).await
            })
            .await
            .unwrap_or(Err(failed));
        if !route.alive() || *self.stop.borrow() {
            return Err(failed);
        }
        result
    }
}
