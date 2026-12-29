// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::windows::storage::Storage;

impl Hub {
    pub(super) fn network(&self, kernel: &Kernel, job: Job) {
        let shared = self.shared.clone();
        let networks = kernel.networks.clone();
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
                    _ => unreachable!(),
                }
            };
            shared.events.complete(job.id, result.map(Some));
        });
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
