// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::windows::storage::Storage;

impl Hub {
    pub(super) fn network(&self, kernel: &Kernel, job: Job) {
        let shared = self.shared.clone();
        let networks = kernel.networks.clone();
        let catalog = kernel.catalog.clone();
        tokio::spawn(async move {
            let result = if job.cancel.load(Ordering::Acquire) {
                Err("cancelled")
            } else {
                match job.op {
                    Op::NetworkOpen => networks
                        .open(|| {
                            let storage = match preferences::test_home() {
                                Some(home) => Storage::open_profile(&home),
                                None => Storage::open(),
                            }?;
                            storage.network_options()
                        })
                        .await
                        .map(|()| json!({})),
                    Op::NetworkClose => networks.close(shared.deadline()).await.map(|()| json!({})),
                    Op::NetworkStatus => networks.status().await,
                    Op::NetworkList => catalog.network_list().await,
                    Op::NetworkDelete | Op::NetworkLogout => match networks.active() {
                        Ok(_) => {
                            catalog
                                .retire_network(&job.args, job.op == Op::NetworkLogout, &job.cancel)
                                .await
                        }
                        Err(code) => Err(code),
                    },
                    _ => operation(&networks, job.op, &job.args).await,
                }
            };
            shared.events.complete(job.id, result.map(Some));
        });
    }
}

impl Hub {
    pub(super) async fn evict_networks(
        &mut self,
        kernel: &Kernel,
        cuts: &std::collections::HashMap<String, u64>,
    ) {
        let cut = |view: &View| {
            let host = view.login.as_ref().map(|login| &login.host);
            let network = host.and_then(|h| Some((h.epoch, h.target.network.as_ref()?)));
            !view.removed
                && network.is_some_and(|(at, network)| {
                    cuts.get(&network.id).is_some_and(|epoch| at < *epoch)
                })
        };
        self.finish_uploads(cut).await;
        for view in &mut self.views {
            if cut(view) {
                view.removed = true;
                view.discard(kernel).await;
                self.shared.retired().push(view.id);
                self.shared.events.notify(view.id, "exit", Value::Null);
            }
        }
    }
}

async fn operation(
    networks: &moke_desktop::network::Networks,
    op: Op,
    args: &Value,
) -> Result<Value> {
    let network = networks.active()?;
    if op == Op::NetworkWatch {
        network.watch(args["on"] == true).await;
        return Ok(json!({}));
    }
    let id = args["id"].as_str().ok_or("invalid")?;
    match op {
        Op::NetworkDevices => {
            let devices = network.devices(id).await.map_err(|e| e.as_str())?;
            Ok(
                json!({"items":devices.iter().map(|d|json!({"id":d.id,"name":d.name(),"address":d.address(),"online":d.online,"os":d.os})).collect::<Vec<_>>()}),
            )
        }
        Op::NetworkLoginUrl => {
            let url = network
                .login_url(
                    id,
                    args["attempt"].as_u64().ok_or("invalid")?,
                    args["auto"] == true,
                )
                .await;
            Ok(json!({"url":url}))
        }
        Op::NetworkCancel => {
            network.cancel_attempt(id, args["attempt"].as_u64().ok_or("invalid")?);
            Ok(json!({}))
        }
        _ => Err("invalid"),
    }
}

#[cfg(all(test, debug_assertions))]
#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME"]
fn network_commands_without_a_view() {
    use crate::{Host, OK, tests::drain};
    let home = preferences::test_home().unwrap();
    assert!(home.is_absolute() && home.is_dir());
    let mut host = Host::start(Wake(0)).unwrap();
    let mut id = 0;
    let mut send = |op: &str| {
        id += 1;
        assert_eq!(
            host.command(id, json!({"op":op}).to_string().as_bytes()),
            OK
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        loop {
            for result in drain(&host.shared.events) {
                if result["id"] == id {
                    return result;
                }
            }
            assert!(std::time::Instant::now() < deadline, "no result for {op}");
            std::thread::yield_now();
        }
    };
    assert_eq!(send("networkStatus")["data"]["state"], "closed");
    assert_eq!(send("networkOpen")["status"], "ok");
    assert_eq!(send("networkStatus")["data"]["state"], "idle");
    assert_eq!(send("networkOpen")["code"], "busy");
    assert_eq!(send("networkClose")["status"], "ok");
    assert_eq!(send("networkStatus")["data"]["state"], "closed");
    assert_eq!(host.shutdown(), OK);
    let worker = host.worker.take().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(6);
    while !worker.is_finished() {
        drain(&host.shared.events);
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    worker.join().unwrap();
}
