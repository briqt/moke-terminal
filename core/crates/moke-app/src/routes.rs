// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Revocation and preflight on a previously resolved network route.
use crate::catalog::{Host, Result};
use moke_domain::network::view::TailnetPhase;
use moke_kernel::{
    network::{LoginError, Network},
    store::StoreStatus,
};
use std::{collections::HashMap, time::Duration};
use tokio::sync::watch;

pub struct Cuts(watch::Sender<HashMap<String, u64>>);
impl Default for Cuts {
    fn default() -> Self {
        Self(watch::channel(Default::default()).0)
    }
}
impl Cuts {
    pub fn subscribe(&self) -> watch::Receiver<HashMap<String, u64>> {
        self.0.subscribe()
    }
    pub fn revoke(&self, network: String, epoch: u64) {
        self.0.send_modify(|cuts| {
            let current = cuts.entry(network).or_default();
            *current = (*current).max(epoch);
        });
    }
    pub fn revoked(&self, host: &Host) -> bool {
        host.target.network.as_ref().is_some_and(|route| {
            self.0
                .borrow()
                .get(&route.id)
                .is_some_and(|epoch| host.epoch < *epoch)
        })
    }
}

pub async fn check_host(
    target: &moke_domain::EffectiveTarget,
    active: impl FnOnce() -> Result<Network>,
) -> Result<()> {
    use moke_domain::network::view::Preflight;
    let Some(route) = &target.network else {
        return Ok(());
    };
    let net = active()?;
    let (check, decision) = net.preflight(&target.host.id).await;
    if !matches!(decision,moke_domain::RouteDecision::Ready{target:current} if current==*target) {
        return Err("ROUTE_CHANGED");
    }
    let changes = tokio::time::timeout(Duration::from_secs(2), net.changes(0))
        .await
        .map_err(|_| "networkRead")?;
    let view = changes
        .networks
        .into_iter()
        .find(|item| item.network == route.id)
        .ok_or("networkMissing")?;
    if let Some(failure) = view.login.and_then(|l| l.failure) {
        return Err(login_error(failure));
    }
    if view.phase == Some(TailnetPhase::WaitingApproval) {
        return Err("NEEDS_MACHINE_AUTH");
    }
    match check {
        Preflight::Ok => Ok(()),
        Preflight::Checking | Preflight::ReadMarker => Err("checking"),
        Preflight::NeedsLogin { expired: true } => Err("LOGIN_EXPIRED"),
        Preflight::NeedsLogin { expired: false } => Err("NEEDS_LOGIN"),
        Preflight::Refused(_) => Err("ROUTE_CHANGED"),
    }
}

pub fn login_error(error: LoginError) -> &'static str {
    use moke_domain::network::codes::NetCode;
    match error {
        LoginError::InUse => "inUse",
        LoginError::Net(NetCode::Busy) => "loginPaused",
        LoginError::Net(code) => code.as_str(),
        LoginError::Store(status) => match status {
            StoreStatus::Unreadable => "loginStoreUnreadable",
            StoreStatus::Encryption => "loginStoreEncryption",
            StoreStatus::Missing => "loginStoreMissing",
            StoreStatus::Conflict => "loginStoreConflict",
            StoreStatus::DuplicateName => "loginStoreDuplicate",
            StoreStatus::TailnetLimit => "loginStoreLimit",
            StoreStatus::Invalid => "loginStoreInvalid",
            _ => "loginStoreIo",
        },
    }
}
