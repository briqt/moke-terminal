// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::network::{self, Networks};

/// Open, close and watch must be observed in order. No device lookup or
/// retirement should hold up cancellation, the host list or another network.
pub(super) struct Jobs {
    ordered: work::Line,
    independent: tokio::task::JoinSet<()>,
}

impl Jobs {
    pub(super) fn new(handle: &tokio::runtime::Handle) -> Self {
        Self {
            ordered: work::Line::new(handle),
            independent: Default::default(),
        }
    }

    fn push(&mut self, op: Op, job: impl Future<Output = ()> + Send + 'static) {
        if matches!(op, Op::NetworkOpen | Op::NetworkClose | Op::NetworkWatch) {
            self.ordered.push(job);
        } else {
            while self.independent.try_join_next().is_some() {}
            self.independent.spawn(job);
        }
    }

    pub(super) async fn finish(mut self) {
        self.ordered.finish().await;
        while self.independent.join_next().await.is_some() {}
    }
}

/// A restored session can be the first user of a network. Only the owner
/// that wins the open acquires the profile lock.
pub(super) async fn ensure(networks: &Networks, data: Access) -> Result<()> {
    match networks.active() {
        Ok(_) => Ok(()),
        Err("NOT_INITIALIZED") => match networks.open(move || data.options()).await {
            Err("busy") => networks.active().map(drop),
            Err("read") => Err("networkRead"),
            result => result,
        },
        Err(code) => Err(code),
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn network(&mut self, c: Command) {
        let shared = self.shared.clone();
        let data = self.data.clone();
        let catalog = self.desktop.catalog.clone();
        let networks = self.desktop.networks.clone();
        self.network_jobs.push(c.op, async move {
            let id = c.id;
            let deadline = shared.deadline();
            let result = work::guarded(async move {
                if c.cancel.load(Ordering::Acquire) {
                    return Err("cancelled");
                }
                if matches!(
                    c.op,
                    Op::NetworkSave | Op::NetworkDelete | Op::NetworkLogout | Op::NetworkDevices
                ) || c.op == Op::NetworkWatch && c.args["on"] == true
                {
                    ensure(&networks, data.clone()).await?;
                }
                let command = network::Command {
                    op: c.op,
                    args: &c.args,
                    secret: c.password,
                    cancelled: &c.cancel,
                };
                networks
                    .command(&catalog, command, deadline, move || data.options())
                    .await
                    .map(Some)
            })
            .await;
            shared.events.complete(id, result);
        });
    }

    pub(super) async fn evict_networks(&mut self) {
        let views = self
            .panes
            .values()
            .filter(|p| {
                p.remote
                    .as_ref()
                    .is_some_and(|(login, _)| self.desktop.networks.revoked(&login.host))
            })
            .map(|p| p.view)
            .collect::<Vec<_>>();
        for view in views {
            self.remove(view, "ROUTE_CHANGED", None).await;
        }
    }
}

#[test]
fn a_pending_device_query_does_not_delay_login_cancellation_or_listing_hosts() {
    use super::choices::tests::alone;
    let _binding = crate::network::TEST_BINDING.lock().unwrap();
    alone(async |w| {
        let limit = Duration::from_secs(5);
        let data = Access::new(|| Some(ProfileData::Temporary(crate::unix::storage::temporary())));
        tokio::time::timeout(limit, ensure(&w.desktop.networks, data))
            .await
            .unwrap()
            .unwrap();
        let (started, active) = oneshot::channel();
        let (release, gate) = oneshot::channel();
        // Hold the device work at the dispatch boundary without needing a node.
        w.network_jobs.push(Op::NetworkDevices, async move {
            let _ = started.send(());
            let _ = tokio::time::timeout(limit * 3, gate).await;
        });
        tokio::time::timeout(limit, active).await.unwrap().unwrap();
        for (id, op, args) in [
            (1, Op::NetworkCancel, json!({"id":"example","attempt":1})),
            (2, Op::Hosts, json!({})),
        ] {
            let command = Command {
                id,
                op,
                args,
                view: 0,
                prompt: None,
                password: None,
                key: None,
                cancel: w.shared.events.accept(id).unwrap(),
            };
            assert!(matches!(w.execute(command).await, Ok(Reply::Later)));
        }
        let mut received = [false; 2];
        let replies = async {
            let mut bytes = [0; 8192];
            while !received.iter().all(|v| *v) {
                let mut size = 0;
                match w.shared.events.poll(&mut bytes, &mut size) {
                    OK => {
                        let reply: Value = serde_json::from_slice(&bytes[..size]).unwrap();
                        let Some(id) = reply["id"].as_u64() else {
                            continue;
                        };
                        assert_eq!(reply["status"], "ok", "{reply}");
                        received[id as usize - 1] = true;
                    }
                    EMPTY => tokio::task::yield_now().await,
                    code => panic!("poll failed: {code}"),
                }
            }
        };
        let completed = tokio::time::timeout(limit, replies).await;
        release.send(()).unwrap();
        completed.expect("commands waited for the device list");
    });
}
