// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop sources and commands for the shared catalog.
use crate::catalog;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use crate::catalog::now;
pub use crate::catalog::{
    ConfigLogin, Directory, Host, HostWrite, InputText, KeyInput, Login, Prompt, Result, Retry,
    mosh_wait, sessions,
};
use moke_domain::{EffectiveTarget, SshConfigContext, SshConfigDirectory, SshConfigFile, store::*};
use moke_kernel::Kernel;
use std::sync::{Arc, atomic::AtomicBool};
use tokio::sync::{Mutex, Semaphore};

mod answer;
mod commands;
mod config;
mod defaults;
pub mod editor;
mod import;
mod keys;
mod system_ssh;
pub mod upload;
pub use answer::{CommandSecrets, split_secrets};
pub(crate) use defaults::listed_default;
pub use defaults::remote_default;
pub use import::ImportList;

pub struct Catalog {
    shared: Arc<catalog::Catalog>,
    config: Option<Arc<config::Source>>,
}

impl Catalog {
    pub fn open(kernel: &Kernel) -> Arc<Self> {
        Self::start(kernel, None)
    }
    /// An isolated profile is a complete replacement for the user and system roots.
    pub fn open_with_profile(kernel: &Kernel, test_home: Option<std::path::PathBuf>) -> Arc<Self> {
        Self::start(kernel, Some(Arc::new(config::Source::new(test_home))))
    }
    fn start(kernel: &Kernel, config: Option<Arc<config::Source>>) -> Arc<Self> {
        let agent = if config.as_ref().is_some_and(|source| source.isolated()) {
            crate::config::isolated_agent
        } else {
            || moke_ssh::Agent::System
        };
        let shared = catalog::Catalog::start(kernel, config.clone().map(|s| s as _), agent);
        Arc::new(Self { shared, config })
    }
    #[cfg(test)]
    pub(crate) fn watches(
        &self,
    ) -> (
        std::sync::Weak<crate::config::Changes>,
        std::sync::Weak<crate::config::Approved>,
    ) {
        self.config
            .as_ref()
            .unwrap()
            .watches
            .lock()
            .unwrap()
            .take()
            .unwrap()
    }
    pub(crate) fn shared(&self) -> Arc<catalog::Catalog> {
        self.shared.clone()
    }
}
impl catalog::CatalogOwner for Catalog {
    fn catalog(self: Arc<Self>) -> Arc<catalog::Catalog> {
        self.shared()
    }
}
impl std::ops::Deref for Catalog {
    type Target = catalog::Catalog;
    fn deref(&self) -> &Self::Target {
        &self.shared
    }
}

#[cfg(test)]
mod wipe_tests;

#[cfg(test)]
fn test_store(initial: Value) -> crate::control::Desktop {
    use moke_kernel::store::{Block, StoreCall, StoreReply};
    use zeroize::Zeroize;
    crate::control::Desktop::new(Catalog::open, move || {
        let mut hosts = initial.to_string().into_bytes();
        let mut version = 1;
        Some(Box::new(move |call, _| match call {
            StoreCall::Read {
                name: Block::Hosts, ..
            } => StoreReply::Present {
                version,
                bytes: hosts.clone().into(),
            },
            StoreCall::Read { .. } => StoreReply::Missing { version: 0 },
            StoreCall::Write {
                name: Block::Hosts,
                bytes: Some(bytes),
                expected,
                ..
            } => {
                assert_eq!(version, expected);
                hosts.zeroize();
                hosts = bytes.as_ref().to_vec();
                version += 1;
                StoreReply::Durable { version }
            }
            StoreCall::Seal { .. } => StoreReply::Sealed,
            _ => StoreReply::Refused,
        }))
    })
}

#[test]
fn a_restored_host_never_supplies_a_startup_command_even_on_retry() {
    use crate::window::{Open, Pane, Window};
    use moke_kernel::{
        control::{OperationId, ReplyKind, RequestId},
        platform::{HostAnswer, HostRequest},
    };
    use std::time::Duration;
    let d = test_store(json!([]));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let cat = &d.catalog;
            let flag = AtomicBool::new(false);
            let card = cat
                .save(
                    &json!({"user":"u","address":"host","startupCommand":"do-not-replay"}),
                    &flag,
                )
                .await
                .unwrap();
            let initial = cat.resolve(&card).await.unwrap();
            d.port.tmux_start().await.unwrap();
            let link = d.sessions.first(initial.clone()).await.unwrap();
            let pane = Pane::snapshot(None, Some(&link), None, "", "").unwrap();
            let bytes = Window::ordered(3, [(3, pane)]).encode().unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("do-not-replay"));
            let mut window = Window::decode(&bytes).unwrap();
            window.tabs.push(window.tabs[0].clone());
            window
                .tabs
                .push(Pane::snapshot(None, None, Some("manual:tool"), "", "").unwrap());
            let rows = window.startup(cat).await;
            use crate::window::Action;
            assert_eq!(
                rows.iter().map(|r| r.action).collect::<Vec<_>>(),
                [Action::Start, Action::OnSelect, Action::Manual]
            );
            assert!(
                rows[0]
                    .card
                    .as_ref()
                    .unwrap()
                    .get("startupCommand")
                    .is_none()
            );
            let Open::Host(remote) = &rows[0].pane.open else {
                panic!()
            };
            let restored = remote.resolve(cat).await.unwrap();
            let retry = cat.reconnect(&restored).await.unwrap();
            for (host, expected) in [
                (initial, Some("do-not-replay")),
                (restored, None),
                (retry, None),
            ] {
                let login = Login::new(
                    d.port.clone(),
                    host,
                    1,
                    cat.clone(),
                    Default::default(),
                    |_, _| {},
                );
                let HostAnswer::Commands { startup, .. } = login
                    .reply(
                        RequestId {
                            owner: OperationId {
                                instance: d.port.instance(),
                                serial: 1,
                            },
                            generation: 1,
                            expected: ReplyKind::Handle,
                        },
                        HostRequest::Prepare,
                        u64::MAX,
                    )
                    .await
                else {
                    panic!()
                };
                assert_eq!(startup.as_deref(), expected);
            }
            let mut changed = json!({"user":"u","address":"other"});
            for k in ["id", "source", "revision"] {
                changed[k] = card[k].clone();
            }
            let updated = cat.save(&changed, &flag).await.unwrap();
            assert!(matches!(remote.resolve(cat).await, Err("conflict")));
            cat.delete(&updated, &flag).await.unwrap();
            assert!(matches!(remote.resolve(cat).await, Err("missing")));
            cat.finish().await;
        })
        .await
        .unwrap()
    });
}
