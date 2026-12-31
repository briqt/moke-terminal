// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::network::{Lease, Retired};
use std::sync::mpsc;
use tokio::sync::oneshot;

type Record = Arc<Mutex<Option<Zeroizing<Vec<u8>>>>>;
struct Store {
    record: Record,
    hold: Option<(oneshot::Sender<()>, mpsc::Receiver<()>)>,
}

impl Vault for Store {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(self.record.lock().unwrap().clone())
    }

    fn save(&mut self, data: &[u8]) -> io::Result<()> {
        let rows: Value = serde_json::from_slice(data)?;
        if rows
            .as_object()
            .unwrap()
            .values()
            .any(|row| row["retire"] == "1")
            && let Some((entered, release)) = self.hold.take()
        {
            let _ = entered.send(());
            release.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        *self.record.lock().unwrap() = Some(Zeroizing::new(data.to_vec()));
        Ok(())
    }
}

// Exit after reading the selected call without sending any answer.
fn helper(exit: &str) -> close_tests::Fixture {
    close_tests::Fixture::new(&r#"id=0
while read -r line; do
    id=$((id + 1))
    case "$line" in
        *EXIT_AT*) echo lost >> calls; exit 0 ;;
        *OpenDial*) printf '{"id":%s,"reply":"Dial","value":{"host":"127.0.0.1","port":1,"username":"u","password":"p"}}\n' "$id" ;;
        *Status*) printf '{"id":%s,"reply":"Json","value":{"state":"Running","haveNodeKey":true,"leases":0}}\n' "$id" ;;
        *Leases*) printf '{"id":%s,"reply":"Count","value":0}\n' "$id" ;;
        *Peers*) printf '{"id":%s,"reply":"Json","value":{"peers":[]}}\n' "$id" ;;
        *) printf '{"id":%s,"reply":"Done"}\n' "$id" ;;
    esac
done"#.replace("EXIT_AT",exit))
}

fn setup(
    f: &close_tests::Fixture,
    record: &Record,
    hold: Option<(oneshot::Sender<()>, mpsc::Receiver<()>)>,
) -> impl FnOnce() -> io::Result<Options> + 'static {
    let executable = f.0.join("helper");
    let temp = f.0.clone();
    let vault = Box::new(Store {
        record: record.clone(),
        hold,
    });
    move || {
        Ok(Options {
            executable,
            temp,
            vault,
        })
    }
}

async fn dial(d: &Desktop, id: &str, serial: u64) -> std::result::Result<Lease, NetCode> {
    let catalog = d.store.network_catalog(&d.port).unwrap();
    let (config, lineage) = catalog.read(id).await.unwrap().unwrap();
    let grant = config.grant(lineage);
    let holder = Holder {
        root: OperationId {
            instance: d.port.instance(),
            serial,
        },
        kind: HolderKind::Session,
        revoke: Arc::new(|| {}),
    };
    d.network
        .open_dial(holder, grant.clone(), None, &mut Fixed(grant))
        .await
}

fn lost_during(exit: &str) {
    let _binding = TEST_BINDING.lock().unwrap();
    let f = helper(exit);
    let replacement = helper("Never");
    let d = desktop();
    let record = Record::default();
    let n = &d.networks;
    let scenario = async {
        let stop = AtomicBool::new(false);
        let save = async |draft| {
            d.catalog
                .save_network(&d.network, &draft, Default::default(), &stop)
                .await
                .unwrap()
        };
        let tail = save(json!({
            "name":"tail","kind":"TAILSCALE","controlUrl":"https://control.invalid",
            "deviceName":"client"
        }))
        .await;
        let id = tail["id"].as_str().unwrap();
        let proxy = save(json!({
            "name":"proxy","kind":"PROXY","proxyType":"HTTP",
            "proxyHost":"relay.invalid","proxyPort":8080,"username":""
        }))
        .await;
        let card = d
            .catalog
            .save(
                &json!({"user":"user","address":"target.invalid","networkId":proxy["id"]}),
                &stop,
            )
            .await
            .unwrap();
        let target = d.catalog.resolve(&card).await.unwrap().target;
        let (entered, gate) = oneshot::channel();
        let (release, held) = mpsc::channel();
        n.open(setup(
            &f,
            &record,
            (exit == "RetireWrite").then_some((entered, held)),
        ))
        .await
        .unwrap();
        assert!(d.network.listed().await);
        let host = n.current().unwrap();
        host.store
            .local(&NetCall::MarkerWrite { network: id.into() })
            .unwrap();
        assert_eq!(
            host.store
                .callback(
                    json!({"state_id":1,"network":id,"call":"Write","key":"k","value":"AQI="})
                )
                .unwrap()["ok"],
            true
        );
        let first = dial(&d, id, 91).await;
        if exit == "StartNode" {
            assert!(first.is_err());
        } else {
            drop(first.unwrap().complete(true));
            let catalog = d.store.network_catalog(&d.port).unwrap();
            let (config, _) = catalog.read(id).await.unwrap().unwrap();
            let retiring = d
                .network
                .retire(host.root, id, Some(config), 2, exit == "Stop");
            let interrupt = async {
                if exit == "RetireWrite" {
                    gate.await.unwrap();
                    host.abort();
                    release.send(()).unwrap();
                }
                while !host.lost.load(Ordering::Acquire) {
                    tokio::task::yield_now().await;
                }
                let open = setup(&replacement, &record, None);
                let stored = record.clone();
                let key = id.to_owned();
                n.prepare_host(&target, move || {
                    // The replacement has not begun its startup listing yet.
                    let bytes = stored.lock().unwrap();
                    let rows: Value = serde_json::from_slice(bytes.as_ref().unwrap()).unwrap();
                    assert_eq!(rows[&key]["retire"], "1");
                    assert_eq!(rows[&key]["state:k"], "AQI=");
                    open()
                })
                .await
                .unwrap();
            };
            let (outcome, ()) = tokio::join!(retiring, interrupt);
            assert!(
                matches!(outcome, Retired::Failed | Retired::Unfinished),
                "{outcome:?}"
            );
        }
        n.prepare_host(&target, setup(&replacement, &record, None))
            .await
            .unwrap();
        assert!(n.current().unwrap().root.serial > host.root.serial);
        assert!(d.network.listed().await);
        drop(
            dial(&d, proxy["id"].as_str().unwrap(), 92)
                .await
                .unwrap()
                .complete(true),
        );
        if exit != "RetireWrite" {
            assert_eq!(std::fs::read(f.0.join("calls")).unwrap(), b"lost\n");
        }
        if exit != "StartNode" {
            while record.lock().unwrap().as_ref().is_none_or(|bytes| {
                serde_json::from_slice::<Value>(bytes)
                    .unwrap()
                    .get(id)
                    .is_some()
            }) {
                tokio::task::yield_now().await;
            }
        }
        n.close(tokio::time::Instant::now() + Duration::from_secs(6))
            .await
            .unwrap();
        d.catalog.finish().await;
    };
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(18), scenario)
            .await
            .unwrap()
    });
}

#[test]
fn lost_during_start() {
    lost_during("StartNode");
}
#[test]
fn lost_during_stop() {
    lost_during("Stop");
}
#[test]
fn lost_during_logout() {
    lost_during("Logout");
}
#[test]
fn lost_during_retirement_write() {
    lost_during("RetireWrite");
}

#[test]
fn retrying_a_device_query_rebinds_the_failed_root() {
    use crate::protocol::Op;

    let _binding = TEST_BINDING.lock().unwrap();
    let first = helper("Peers");
    let replacement = helper("Never");
    let record = Record::default();
    let d = desktop();
    let n = &d.networks;
    let scenario = async {
        let cancel = AtomicBool::new(false);
        let saved = d
            .catalog
            .save_network(
                &d.network,
                &json!({
                    "name":"tail","kind":"TAILSCALE","controlUrl":"https://control.invalid",
                    "deviceName":"client"
                }),
                Default::default(),
                &cancel,
            )
            .await
            .unwrap();
        let id = saved["id"].as_str().unwrap();
        n.open(setup(&first, &record, None)).await.unwrap();
        assert!(d.network.listed().await);
        let original = n.current().unwrap();
        original
            .store
            .local(&NetCall::MarkerWrite { network: id.into() })
            .unwrap();
        let deadline = || tokio::time::Instant::now() + Duration::from_secs(5);
        let request = || {
            n.command(
                &d.catalog,
                Command {
                    op: Op::NetworkDevices,
                    args: &saved,
                    secret: None,
                    cancelled: &cancel,
                },
                deadline(),
                setup(&replacement, &record, None),
            )
        };
        assert!(request().await.is_err());
        assert!(original.lost.load(Ordering::Acquire));
        assert_eq!(request().await.unwrap(), json!({"items":[]}));
        assert!(n.current().unwrap().root.serial > original.root.serial);
        n.close(deadline()).await.unwrap();
        d.catalog.finish().await;
    };
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(12), scenario)
            .await
            .unwrap();
    });
}
