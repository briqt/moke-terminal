// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::{control::Desktop, remote::Catalog};
use moke_domain::network::codes::NetCode;
use moke_kernel::{
    network::{
        Boxed, Grant, Holder, HolderKind, Review,
        bridge::{RelayAuth, Secret},
    },
    store::{StoreCall, StoreReply},
};
use zeroize::Zeroizing;

struct Fixed(Grant);
impl Review for Fixed {
    fn review(&mut self) -> Boxed<'_, std::result::Result<Grant, NetCode>> {
        Box::pin(std::future::ready(Ok(self.0.clone())))
    }
}

#[derive(Default)]
struct Memory(Option<Zeroizing<Vec<u8>>>);
impl Vault for Memory {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(self.0.clone())
    }
    fn save(&mut self, data: &[u8]) -> io::Result<()> {
        self.0 = Some(Zeroizing::new(data.to_vec()));
        Ok(())
    }
}

fn sample(input: &Value) -> Request {
    use NetCall::*;
    let a = &input["args"];
    let field = |key: &str| a[key].as_str().unwrap().to_owned();
    let instance = || field("instance");
    let relay = || field("relay");
    let port = || a["port"].as_u64().unwrap() as u16;
    let call = match input["call"].as_str().unwrap() {
        "FileDialsDrained" => return Request::drained(1, 7),
        "StartNode" => StartNode {
            instance: instance(),
            network: field("network"),
            control: field("control"),
            hostname: field("hostname"),
            auth_key: Secret::new(field("auth_key")),
        },
        "StartProxy" => StartProxy {
            instance: instance(),
            kind: field("kind"),
            host: field("host"),
            port: port(),
            username: Secret::new(field("username")),
            password: Secret::new(field("password")),
            ca: field("ca"),
        },
        "Stop" => Stop {
            instance: instance(),
        },
        "Logout" => Logout {
            instance: instance(),
        },
        "Status" => Status {
            instance: instance(),
        },
        "Peers" => Peers {
            instance: instance(),
        },
        "LoginUrl" => LoginUrl {
            instance: instance(),
        },
        "Resolve" => Resolve {
            instance: instance(),
            target: field("target"),
        },
        "Leases" => Leases {
            instance: instance(),
        },
        "SweepTickets" => SweepTickets,
        "DialError" => DialError {
            username: field("username"),
        },
        "CancelDial" => CancelDial {
            username: field("username"),
        },
        "OpenDial" => OpenDial {
            instance: instance(),
            file_root: None,
        },
        "OpenRelay" => OpenRelay {
            relay: relay(),
            instance: instance(),
            target: field("target"),
        },
        "StartLocalRelay" => StartLocalRelay {
            relay: relay(),
            port: port(),
            auth: RelayAuth::new(vec![0; 32]),
        },
        "RefreshLocalRelay" => RefreshLocalRelay {
            relay: relay(),
            backend: 1,
            request: 1,
            needed: a["needed"].as_bool().unwrap(),
        },
        "CloseRelay" => CloseRelay { relay: relay() },
        _ => panic!("unexpected call"),
    };
    Request::new(&call, 1).unwrap()
}

#[test]
fn paired_frames() {
    let pairs: Vec<Value> = serde_json::from_slice(include_bytes!(
        "../../../../../netbridge/testdata/pipe.json"
    ))
    .unwrap();
    assert!(!pairs.is_empty());
    let store = Identities(Mutex::new(Some(Box::<Memory>::default())));
    for pair in pairs {
        let input = &pair["in"];
        let output = &pair["out"];
        if output.get("state_id").is_some() {
            if input["ok"] == false {
                *store.0.lock().unwrap() = Some(Box::new(Memory(Some(Zeroizing::new(vec![])))));
            }
            assert_eq!(store.callback(output.clone()).unwrap(), *input);
            continue;
        }
        assert_eq!(input["id"], output["id"]);
        if input["call"] == "Unknown" {
            assert!(matches!(
                wire::reply(output.clone(), "Done"),
                Some(NetReply::Error { .. })
            ));
            continue;
        }
        let request = sample(input);
        let line = request.line(input["id"].as_u64().unwrap()).unwrap();
        assert_eq!(wire::read(&mut line.as_slice()).unwrap(), *input);
        let reply = wire::reply(output.clone(), request.expected).unwrap();
        match reply {
            NetReply::Error { raw } | NetReply::Json(raw) => assert_eq!(
                serde_json::from_str::<Value>(&raw).unwrap(),
                output["value"]
            ),
            NetReply::Dial { port, password, .. } => {
                assert_eq!(port, 49152);
                assert!(password.expose() == "unused");
            }
            NetReply::Port(n) => assert_eq!(n, 49153),
            NetReply::Backend(n) => assert_eq!(n, output["value"]),
            NetReply::Done => assert_eq!(output["reply"], "Done"),
            NetReply::Exists(b) => assert!(b),
            NetReply::Text(s) => assert!(s.is_empty()),
            NetReply::Count(n) => assert_eq!(n, 0),
            _ => panic!("wrong reply"),
        }
    }
}

#[test]
fn reject_incomplete_or_misdirected_frames() {
    for bad in [&b"{}"[..], &b"[]trailing\n"[..], &[0xff, b'\n']] {
        assert!(wire::read(&mut &bad[..]).is_err());
    }
    assert!(wire::read(&mut &b"{\"id\":1,\"id\":2}\n"[..]).is_err());
    let mut large = vec![b' '; wire::LIMIT];
    large.push(b'\n');
    assert!(wire::read(&mut large.as_slice()).is_err());
    for frame in [
        json!({"id":2,"reply":"Port","value":0}),
        json!({"id":2,"reply":"Count","value":1}),
        json!({"id":2,"reply":"Port","value":65536}),
        json!({"id":2,"reply":"Error","value":{"code":"INTERNAL","detail":"sensitive"}}),
    ] {
        assert!(wire::reply(frame, "Port").is_none());
    }
    let dial = json!({"id":1,"reply":"Dial","value":{"host":"remote.invalid","port":1,"username":"u","password":"p"}});
    assert!(wire::reply(dial, "Dial").is_none());
}

#[test]
fn retirement_and_login_are_distinct_from_node_data() {
    use NetCall::*;
    let store = Identities(Mutex::new(Some(Box::<Memory>::default())));
    let id = || "node".to_owned();
    let call = |call| store.local(&call).unwrap();
    assert_eq!(call(MarkerRead { network: id() }), NetReply::Exists(false));
    call(MarkerWrite { network: id() });
    call(RetireWrite { network: id() });
    assert_eq!(call(IdentityList), NetReply::Ids(vec![id()]));
    assert_eq!(call(RetireList), NetReply::Ids(vec![id()]));
    let frame =
        json!({"call":"Write","state_id":1,"key":"../private","network":"node","value":"AQI="});
    assert_eq!(store.callback(frame).unwrap()["ok"], true);
    assert_eq!(call(StateExists { network: id() }), NetReply::Exists(true));
    call(MarkerClear { network: id() });
    assert_eq!(call(IdentityList), NetReply::Ids(vec![id()]));
    call(StateDelete { network: id() });
    assert_eq!(call(IdentityList), NetReply::Ids(vec![]));
    assert_eq!(call(RetireList), NetReply::Ids(vec![id()]));
    call(RetireClear { network: id() });
    assert_eq!(call(RetireList), NetReply::Ids(vec![]));
}

fn desktop() -> Desktop {
    Desktop::new(Catalog::open, || {
        let mut documents = std::collections::HashMap::new();
        Some(Box::new(move |call, _| match call {
            StoreCall::Read { name, .. } => documents
                .get(&name)
                .cloned()
                .unwrap_or(StoreReply::Missing { version: 0 }),
            StoreCall::Write {
                name,
                expected,
                bytes: Some(bytes),
                ..
            } => {
                let version = expected + 1;
                documents.insert(name, StoreReply::Present { version, bytes });
                StoreReply::Durable { version }
            }
            StoreCall::Seal { .. } => StoreReply::Sealed,
            _ => StoreReply::Refused,
        }))
    })
}

fn options(executable: PathBuf, temp: PathBuf) -> Options {
    Options {
        executable,
        temp,
        vault: Box::<Memory>::default(),
    }
}

#[test]
fn opening_and_expired_calls_do_not_start_a_process() {
    let _binding = crate::network::TEST_BINDING.lock().unwrap();
    let d = desktop();
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(8), async {
            let n = &d.networks;
            let open = || Ok(options(PathBuf::new(), PathBuf::new()));
            n.open(open).await.unwrap();
            assert!(d.network.listed().await);
            let root = n.current().unwrap().root.serial;
            let refresh = || NetCall::RefreshLocalRelay {
                relay: "r".into(),
                backend: 1,
                request: 1,
                needed: true,
            };
            assert!(matches!(
                n.answer(root, refresh(), 0).await,
                HostAnswer::Net {
                    reply: NetReply::NotExecuted
                }
            ));
            assert_eq!(n.status().await.unwrap()["state"], "idle");
            let _ = n.answer(root, NetCall::SweepTickets, u64::MAX).await;
            assert_eq!(n.status().await.unwrap()["state"], "failed");
            n.close(tokio::time::Instant::now() + Duration::from_secs(6))
                .await
                .unwrap();
            n.open(open).await.unwrap();
            assert!(matches!(
                n.answer(root, NetCall::SweepTickets, u64::MAX).await,
                HostAnswer::Net {
                    reply: NetReply::NotExecuted
                }
            ));
            assert_eq!(n.status().await.unwrap()["state"], "idle");
            n.close(tokio::time::Instant::now() + Duration::from_secs(6))
                .await
                .unwrap();
            assert_eq!(n.status().await.unwrap()["state"], "closed");
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}

#[test]
#[ignore = "requires a bridge connected to the local control fixture"]
fn desktop_tailnet() {
    let _binding = crate::network::TEST_BINDING.lock().unwrap();
    use std::io::{Read, Write};
    let helper = PathBuf::from(std::env::var_os("MOKE_TEST_NETBRIDGE").unwrap());
    let dir = std::env::temp_dir().join(crate::new_id().unwrap());
    std::fs::create_dir(&dir).unwrap();
    let d = desktop();
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(45), async {
            let temp = dir.clone();
            d.networks
                .open(move || Ok(options(helper, temp)))
                .await
                .unwrap();
            assert!(d.network.listed().await);
            assert_eq!(d.networks.status().await.unwrap()["state"], "idle");
            let record = json!({
                "name":"example","kind":"TAILSCALE","login":true,"useKey":true,
                "deviceName":"client","controlUrl":"https://control.invalid"
            });
            let saved = d
                .catalog
                .save_network(
                    &d.network,
                    &record,
                    Zeroizing::new("test-only".into()),
                    &AtomicBool::new(false),
                )
                .await
                .unwrap();
            let id = saved["id"].as_str().unwrap();
            let card = d
                .catalog
                .save(
                    &json!({"address":"peer","user":"guest","networkId":id}),
                    &AtomicBool::new(false),
                )
                .await
                .unwrap();
            let mut version = 0;
            loop {
                let view = d.network.changes(version).await;
                version = view.version;
                if let Some(row) = view.networks.first() {
                    assert!(
                        row.login.and_then(|login| login.failure).is_none(),
                        "login failed"
                    );
                    if row.logged_in == Some(true) && row.running {
                        break;
                    }
                }
            }
            let destination = d.catalog.resolve(&card).await.unwrap();
            d.networks.check_host(&destination.target).await.unwrap();
            let view = d.networks.status().await.unwrap();
            assert_eq!(view["state"], "running");
            assert!(
                view["networks"][0]["node"]["ips"]
                    .as_array()
                    .is_some_and(|ips| !ips.is_empty())
            );
            assert!(!view.to_string().contains("test-only"));
            let peers = d.network.devices(id).await.unwrap();
            assert_eq!(peers.len(), 1);
            assert_eq!(peers[0].hostname, "peer");
            let catalog = d.store.network_catalog(&d.port).unwrap();
            let (config, lineage) = catalog.read(id).await.unwrap().unwrap();
            let grant = config.grant(lineage);
            let holder = Holder {
                root: OperationId {
                    instance: d.port.instance(),
                    serial: 90,
                },
                kind: HolderKind::Files,
                revoke: Arc::new(|| {}),
            };
            let lease = d
                .network
                .open_dial(holder, grant.clone(), Some(90), &mut Fixed(grant))
                .await
                .unwrap();
            assert_eq!(d.networks.file_dials_drained(90).await, Some(false));
            spawn_blocking(move || {
                let mut connection = std::net::TcpStream::connect_timeout(
                    &std::net::SocketAddr::new(lease.host.parse().unwrap(), lease.port),
                    Duration::from_secs(3),
                )
                .unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                connection
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                connection.write_all(&[5, 1, 2]).unwrap();
                let mut response = [0; 2];
                connection.read_exact(&mut response).unwrap();
                assert_eq!(response, [5, 2]);
                let mut credentials = Zeroizing::new(vec![1]);
                for value in [&lease.username[..], lease.password.expose()] {
                    credentials.push(value.len().try_into().unwrap());
                    credentials.extend_from_slice(value.as_bytes());
                }
                connection.write_all(&credentials).unwrap();
                connection.read_exact(&mut response).unwrap();
                assert_eq!(response, [1, 0]);
                connection
                    .write_all(b"\x05\x01\x00\x03\x04peer\x00\x16")
                    .unwrap();
                let mut reply = [0; 10];
                connection.read_exact(&mut reply).unwrap();
                assert_eq!(&reply[..2], &[5, 0]);
                let _lease = lease.complete(true).unwrap();
                let mut banner = [0; 8];
                connection.read_exact(&mut banner).unwrap();
                assert_eq!(&banner, b"SSH-2.0-");
            })
            .await
            .unwrap();
            let mut poll = tokio::time::interval(Duration::from_millis(20));
            while !d.networks.file_dials_drained(90).await.unwrap() {
                poll.tick().await;
            }
            let entry = d.catalog.network_list().await.unwrap()["items"][0].clone();
            d.catalog
                .retire_network(&entry, true, &AtomicBool::new(false))
                .await
                .unwrap();
            assert!(matches!(
                d.catalog.reconnect(&destination).await,
                Err("conflict")
            ));
            let updated = d.catalog.network_list().await.unwrap()["items"][0].clone();
            d.catalog
                .retire_network(&updated, false, &AtomicBool::new(false))
                .await
                .unwrap();
            assert!(matches!(
                d.catalog.resolve(&card).await,
                Err("networkMissing")
            ));
            d.networks
                .close(tokio::time::Instant::now() + Duration::from_secs(6))
                .await
                .unwrap();
            assert_eq!(d.networks.status().await.unwrap()["state"], "closed");
            d.catalog.finish().await;
        })
        .await
        .unwrap()
    });
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir(dir).unwrap();
}

#[cfg(windows)]
#[test]
#[ignore = "run under the parent lifetime fixture with an isolated profile"]
fn windows_bridge_host() {
    let _binding = crate::network::TEST_BINDING.lock().unwrap();
    use crate::windows::storage::Storage;
    use std::io::{BufRead, Write};
    let profile = PathBuf::from(std::env::var_os("MOKE_TEST_HOME").unwrap());
    let d = desktop();
    d.handle().block_on(async {
        let n = &d.networks;
        n.open(move || Storage::open_profile(&profile)?.network_options())
            .await
            .unwrap();
        assert!(d.network.listed().await);
        let source = n.current().unwrap().root.serial;
        let proxy = NetCall::StartProxy {
            instance: "p".into(),
            kind: "socks5".into(),
            host: "proxy.invalid".into(),
            port: 1080,
            username: Secret::default(),
            password: Secret::default(),
            ca: String::new(),
        };
        assert!(matches!(
            n.answer(source, proxy, u64::MAX).await,
            HostAnswer::Net {
                reply: NetReply::Done
            }
        ));
        let call = NetCall::OpenDial {
            instance: "p".into(),
            file_root: None,
        };
        let HostAnswer::Net {
            reply: NetReply::Dial { port, username, .. },
        } = n.answer(source, call, u64::MAX).await
        else {
            panic!("no listener")
        };
        println!("READY {port}");
        std::io::stdout().flush().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(std::io::stdin().lock().lines().next());
        });
        rx.recv_timeout(Duration::from_secs(20)).unwrap();
        n.answer(source, NetCall::CancelDial { username }, u64::MAX)
            .await;
        n.answer(
            source,
            NetCall::Stop {
                instance: "p".into(),
            },
            u64::MAX,
        )
        .await;
        n.close(tokio::time::Instant::now() + Duration::from_secs(6))
            .await
            .unwrap();
        d.catalog.finish().await;
    });
}

#[cfg(unix)]
#[test]
fn replies_follow_ids_and_eof_does_not_replay_a_call() {
    use std::{fs, os::unix::fs::PermissionsExt};
    let dir = std::env::temp_dir().join(crate::new_id().unwrap());
    fs::create_dir(&dir).unwrap();
    let path = dir.join("helper");
    fs::write(
        &path,
        br#"#!/bin/sh
set -eu
printf x >> starts
read -r first
read -r second
printf '%s\n' '{"state_id":1,"call":"Read","network":"sample","key":"k"}'
read -r answer
printf '%s\n' '{"id":2,"reply":"Count","value":7}' '{"id":1,"reply":"Done"}'
read -r third
"#,
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let kernel = Kernel::new();
    let host = Host {
        root: OperationId {
            instance: kernel.port.instance(),
            serial: 11,
        },
        store: Arc::new(Identities(Mutex::new(Some(Box::<Memory>::default())))),
        executable: path,
        temp: dir.clone(),
        lifecycle: Mutex::default(),
        started: Condvar::new(),
        lost: Arc::new(AtomicBool::new(false)),
    };
    let sweep = || Request::new(&NetCall::SweepTickets, 1).unwrap();
    assert!(host.submit(sweep(), Some((&kernel.port, 0))).is_none());
    let first = host.submit(sweep(), None).unwrap();
    let second = host
        .submit(
            Request::new(
                &NetCall::Leases {
                    instance: "p".into(),
                },
                1,
            )
            .unwrap(),
            None,
        )
        .unwrap();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            assert!(matches!(
                second.await,
                Ok(HostAnswer::Net {
                    reply: NetReply::Count(7)
                })
            ));
            assert!(matches!(
                first.await,
                Ok(HostAnswer::Net {
                    reply: NetReply::Done
                })
            ));
            assert!(host.submit(sweep(), None).unwrap().await.is_err());
            assert!(host.lost.load(Ordering::Acquire));
            assert!(host.submit(sweep(), None).is_none());
        })
        .await
        .unwrap()
    });
    assert_eq!(fs::read(dir.join("starts")).unwrap(), b"x");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn proxy_selection_follows_the_first_hop_and_never_becomes_direct() {
    let d = desktop();
    let cancel = AtomicBool::new(false);
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut args = json!({
                "kind":"PROXY","name":"relay","proxyHost":"relay.invalid","proxyPort":1080,
                "username":"user","proxyType":"SOCKS5"
            });
            let saved = d
                .catalog
                .save_network(
                    &d.network,
                    &args,
                    Zeroizing::new("example-password".into()),
                    &cancel,
                )
                .await
                .unwrap();
            let list = d.catalog.network_list().await.unwrap();
            assert!(!list.to_string().contains("example-password"));
            let row = &list["items"][0];
            assert_eq!(row["id"], saved["id"]);
            assert_eq!(row["hasPassword"], true);
            let fields = json!({"user":"guest","address":"remote.invalid","networkId":"gone"});
            assert_eq!(
                d.catalog.save(&fields, &cancel).await,
                Err("networkMissing")
            );
            for protocol in ["mosh", "telnet"] {
                let mut draft = fields.clone();
                draft["protocol"] = protocol.into();
                assert_eq!(d.catalog.save(&draft, &cancel).await, Err("networkMissing"));
                draft["networkId"] = saved["id"].clone();
                let card = d.catalog.save(&draft, &cancel).await.unwrap();
                let host = d.catalog.resolve(&card).await.unwrap();
                assert_eq!(host.target.network.as_ref().unwrap().id, saved["id"]);
                assert_eq!(host.uses_mosh(), protocol == "mosh");
                assert_eq!(host.target.host.telnet, protocol == "telnet");
                assert_eq!(
                    d.networks.check_host(&host.target).await,
                    Err("NOT_INITIALIZED")
                );
                d.catalog.delete(&card, &cancel).await.unwrap();
            }
            let gateway = d
                .catalog
                .save(
                    &json!({
                        "user":"user","address":"jump.invalid","networkId":saved["id"]
                    }),
                    &cancel,
                )
                .await
                .unwrap();
            let mut target = fields;
            target["jumpHostId"] = gateway["id"].clone();
            let destination = d.catalog.save(&target, &cancel).await.unwrap();
            let host = d.catalog.resolve(&destination).await.unwrap();
            assert_eq!(host.target.network.as_ref().unwrap().id, saved["id"]);
            assert_eq!(
                d.networks.check_host(&host.target).await,
                Err("NOT_INITIALIZED")
            );
            assert_eq!(
                d.catalog.network_list().await.unwrap()["items"][0]["hosts"],
                2
            );
            args["id"] = row["id"].clone();
            args["stamp"] = row["stamp"].clone();
            args["keepPassword"] = true.into();
            args["proxyHost"] = "other.invalid".into();
            assert_eq!(
                d.catalog
                    .save_network(&d.network, &args, Default::default(), &cancel)
                    .await,
                Err("proxyCredentials")
            );
            args["keepPassword"] = false.into();
            d.catalog
                .save_network(&d.network, &args, Default::default(), &cancel)
                .await
                .unwrap();
            assert!(matches!(d.catalog.reconnect(&host).await, Err("conflict")));
            assert_eq!(
                d.catalog
                    .save_network(&d.network, &args, Default::default(), &cancel)
                    .await,
                Err("conflict")
            );
            d.catalog.finish().await;
        })
        .await
        .unwrap()
    });
}

#[cfg(unix)]
#[test]
fn retry_after_helper_exit_drains_the_old_proxy_before_rebinding() {
    use crate::protocol::Op;
    use std::fs;
    let _binding = crate::network::TEST_BINDING.lock().unwrap();
    // Exit with a live proxy, after handing out the first ticket.
    let fixture = close_tests::Fixture::new(
        r#"printf x >> starts
id=0
while read -r line; do
    id=$((id + 1))
    case "$line" in
        *OpenDial*)
            printf '{"id":%s,"reply":"Dial","value":{"host":"127.0.0.1","port":1,"username":"u","password":"p"}}\n' "$id"
            exit 0 ;;
        *Leases*) printf '{"id":%s,"reply":"Count","value":0}\n' "$id" ;;
        *) printf '{"id":%s,"reply":"Done"}\n' "$id" ;;
    esac
done"#,
    );
    let starts = || fs::read(fixture.0.join("starts")).unwrap();
    let setup = || {
        let options = options(fixture.0.join("helper"), fixture.0.clone());
        move || Ok(options)
    };
    let d = desktop();
    let cancel = AtomicBool::new(false);
    let n = &d.networks;
    let deadline = || tokio::time::Instant::now() + Duration::from_secs(5);
    let args = json!({"on":true});
    let retry = || {
        let watch = Command {
            op: Op::NetworkWatch,
            args: &args,
            secret: None,
            cancelled: &cancel,
        };
        n.command(&d.catalog, watch, deadline(), setup())
    };
    let scenario = async {
        n.open(setup()).await.unwrap();
        assert!(d.network.listed().await);
        let first = n.current().unwrap().root.serial;
        let proxy = json!({
            "kind":"PROXY","name":"relay","proxyHost":"relay.invalid",
            "proxyPort":1080,"proxyType":"HTTP","username":""
        });
        let saved = d
            .catalog
            .save_network(&d.network, &proxy, Default::default(), &cancel)
            .await
            .unwrap();
        let catalog = d.store.network_catalog(&d.port).unwrap();
        let (config, lineage) = catalog
            .read(saved["id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
        let grant = config.grant(lineage);
        let holder = Holder {
            root: OperationId {
                instance: d.port.instance(),
                serial: 90,
            },
            kind: HolderKind::Files,
            revoke: Arc::new(|| {}),
        };
        let dial = d
            .network
            .open_dial(holder, grant.clone(), Some(90), &mut Fixed(grant))
            .await
            .unwrap();
        while n.status().await.unwrap()["state"] != "failed" {
            tokio::task::yield_now().await;
        }
        // A caller still owns the ticket. A timed-out drain must be visible
        // to the user and must leave this exact root available for cleanup.
        assert_eq!(retry().await, Err("bridgeLost"));
        assert_eq!(n.current().unwrap().root.serial, first);
        drop(dial);
        assert_eq!(starts(), b"x");
        let (a, b) = tokio::join!(retry(), retry());
        a.unwrap();
        b.unwrap();
        let second = n.current().unwrap().root.serial;
        assert_eq!(second, first + 1);
        let sweep = |root| n.answer(root, NetCall::SweepTickets, u64::MAX);
        assert!(matches!(
            sweep(first).await,
            HostAnswer::Net {
                reply: NetReply::NotExecuted
            }
        ));
        assert_eq!(starts(), b"x");
        assert!(matches!(
            sweep(second).await,
            HostAnswer::Net {
                reply: NetReply::Done
            }
        ));
        assert_eq!(starts(), b"xx");
        n.close(deadline()).await.unwrap();
        d.catalog.finish().await;
    };
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(12), scenario)
            .await
            .unwrap();
    });
}

#[cfg(unix)]
mod loss;

#[test]
fn a_waiting_retry_can_bind_after_the_first_setup_failed() {
    let _binding = TEST_BINDING.lock().unwrap();
    let d = desktop();
    let n = &d.networks;
    let open = || Ok(options(PathBuf::new(), PathBuf::new()));
    d.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(8), async {
            n.open(open).await.unwrap();
            assert!(d.network.listed().await);
            n.current().unwrap().lost.store(true, Ordering::Release);
            let guard = n.lifecycle.lock().await;
            // Queue both callers behind the same failed binding.
            let (first, second, ()) = tokio::join!(
                biased;
                n.ensure(|| Err(io::ErrorKind::WouldBlock.into())),
                n.ensure(open),
                async { drop(guard) }
            );
            assert_eq!(first, Err("networkRead"));
            assert_eq!(second, Ok(()));
            assert!(n.active().is_ok());
            n.close(tokio::time::Instant::now() + Duration::from_secs(5))
                .await
                .unwrap();
            d.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}
