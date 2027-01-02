// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Roots, Snapshot};
use crate::{control::Desktop, remote::Catalog};
use moke_domain::{SshConfigDirectory, ssh_config_snapshot};
use moke_kernel::store::{Block, StoreCall, StoreReply};
use serde_json::json;
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

type Kept = HashMap<Block, (u64, Vec<u8>)>;

pub(crate) struct Profile {
    base: PathBuf,
    home: PathBuf,
    pub ssh: PathBuf,
    system: PathBuf,
    kept: Arc<std::sync::Mutex<Kept>>,
}
impl Profile {
    pub fn new() -> Self {
        let id = crate::new_id().unwrap();
        #[cfg(windows)]
        let id = format!("profile[1]-{id}");
        let base = std::env::temp_dir().join(id);
        fs::create_dir(&base).unwrap();
        #[cfg(windows)]
        let home = {
            let _store = crate::windows::storage::Storage::open_profile(&base).unwrap();
            base.join(".moke")
        };
        #[cfg(unix)]
        let home = base.clone();
        let ssh = home.join(".ssh");
        let (roots, _) = Roots::new(Some(home.clone())).unwrap();
        let system = roots.system;
        fs::create_dir_all(&system).unwrap();
        fs::create_dir(&ssh).unwrap();
        Self {
            base,
            home,
            ssh,
            system,
            kept: Default::default(),
        }
    }
    fn snapshot(&self) -> crate::remote::Result<Snapshot> {
        Snapshot::read(Some(self.home.clone()), |_| {})
    }
    fn directory(&self) -> SshConfigDirectory {
        let s = self.snapshot().unwrap();
        ssh_config_snapshot(
            &s.files,
            &s.context,
            s.roots.system.to_str().unwrap(),
            &[],
            Some(&s.matches),
        )
        .unwrap()
    }
    fn desktop(&self) -> Desktop {
        Desktop::new(
            |kernel| Catalog::open_with_profile(kernel, Some(self.home.clone())),
            || {
                Some(Box::new(|call, _| match call {
                    StoreCall::Read { .. } => StoreReply::Missing { version: 0 },
                    StoreCall::Seal { .. } => StoreReply::Sealed,
                    _ => panic!("a read-only listing cannot write to storage"),
                }))
            },
        )
    }
    /// The same with a store that keeps what is written, in memory.
    pub fn writable(&self) -> Desktop {
        self.failing(Default::default())
    }
    /// Hosts cannot be read any more once they were written, as long as `fails` is set.
    fn failing(&self, fails: Arc<AtomicBool>) -> Desktop {
        let kept = self.kept.clone();
        Desktop::new(
            |kernel| Catalog::open_with_profile(kernel, Some(self.home.clone())),
            move || {
                let kept = kept.clone();
                let fails = fails.clone();
                Some(Box::new(move |call, _| {
                    let mut kept = kept.lock().unwrap();
                    match call {
                    StoreCall::Read {
                        name: Block::Hosts, ..
                    } if kept.contains_key(&Block::Hosts) && fails.load(Ordering::Acquire) => {
                        StoreReply::Io
                    }
                    StoreCall::Read { name, .. } => match kept.get(&name) {
                        Some((version, bytes)) => StoreReply::Present {
                            version: *version,
                            bytes: bytes.clone().into(),
                        },
                        None => StoreReply::Missing { version: 0 },
                    },
                    StoreCall::Write { name, bytes, .. } => {
                        let version = kept.get(&name).map_or(0, |b| b.0) + 1;
                        let bytes = bytes.map_or_else(Vec::new, |b| b.as_ref().to_vec());
                        kept.insert(name, (version, bytes));
                        StoreReply::Durable { version }
                    }
                    StoreCall::Seal { .. } => StoreReply::Sealed,
                    _ => panic!("unexpected call"),
                    }
                }))
            },
        )
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// On Windows the signal arrives on another thread, a moment after the change.
fn reported(valid: impl Fn() -> bool) {
    let start = std::time::Instant::now();
    while valid() {
        assert!(start.elapsed().as_secs() < 5, "change not reported");
        std::thread::yield_now();
    }
}

#[test]
fn user_and_system_roots_share_ordered_includes_and_deny_non_direct_connections() {
    let p = Profile::new();
    let parts = p.ssh.join("parts");
    fs::create_dir(&parts).unwrap();
    fs::write(
        p.ssh.join("config"),
        concat!(
            "Include missing/*.conf parts/*.conf\n",
            "Host box\n Port 3001\n",
            "Host other\n ProxyCommand arbitrary\n",
            "Host hop\n ProxyJump box\n",
            "Host far\n ProxyJump hop\n",
            "Host left\n ProxyJump right\nHost right\n ProxyJump left\n",
            "Host behind\n ProxyJump other\n",
            "Host closed\n ProxyJump disabled\n",
            "Host agent\n ProxyJump agent-gw\nHost agent-gw\n IdentityAgent /run/agent\n",
            "Host disabled\n RefuseConnection denied\n",
            "Host unresolved\n Include %n.conf\n",
        ),
    )
    .unwrap();
    fs::write(parts.join("20.conf"), "Host box\n User later\n Port 2201\n").unwrap();
    fs::write(
        parts.join("10.conf"),
        "Host box\n User first\n IdentityFile none\n",
    )
    .unwrap();
    fs::write(
        p.system.join("ssh_config"),
        "Include system.d/*\nHost box\n User system\n",
    )
    .unwrap();
    fs::create_dir(p.system.join("system.d")).unwrap();
    fs::write(
        p.system.join("system.d/base"),
        "Host site\n User site\nHost *\n Port 2223\n",
    )
    .unwrap();
    let desktop = p.desktop();
    desktop.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            let list = desktop.catalog.list().await.unwrap();
            assert!(list.get("configError").is_none(), "{list}");
            let cards = list["config"].as_array().unwrap();
            let card = |name: &str| cards.iter().find(|c| c["name"] == name).unwrap();
            assert_eq!(list["missingIncludes"], 1);
            assert_eq!(card("box")["user"], "first");
            assert_eq!(card("box")["port"], 2201);
            assert_eq!(card("site")["system"], true);
            assert_eq!(card("site")["port"], 2223);
            assert_eq!(card("hop")["mode"], "native");
            assert_eq!(card("hop")["jump"]["user"], "first");
            for (name, mode, reason, at) in [
                ("other", "local", "ProxyCommand", None),
                ("far", "local", "JumpChain", None),
                ("left", "blocked", "JumpLoop", None),
                ("behind", "local", "ProxyCommand", Some("other")),
                ("closed", "blocked", "RefuseConnection", Some("disabled")),
                ("agent", "local", "IdentityAgent", Some("agent-gw")),
                ("disabled", "blocked", "RefuseConnection", None),
                ("unresolved", "blocked", "Include", None),
            ] {
                assert_eq!(card(name)["mode"], mode, "{name}");
                assert_eq!(card(name)["reason"], reason, "{name}");
                assert_eq!(card(name)["reasonJump"].as_str(), at, "{name}");
                assert!(card(name)["jump"].is_null());
                assert_eq!(
                    desktop.catalog.resolve(card(name)).await.err(),
                    Some("unsupported")
                );
            }
            assert!(!list.to_string().contains("arbitrary"));
            let host = desktop.catalog.resolve(card("box")).await.unwrap();
            let config = host.config.as_ref().unwrap();
            config.recheck().await.unwrap();
            let own = config.hop(false).unwrap();
            assert!(own.identities.files.as_ref().unwrap().is_empty());
            assert!(config.hop(true).is_none());
            let mut updates = desktop.catalog.config_changes();
            fs::write(parts.join("00.conf"), "Host box\n Port 2224\n").unwrap();
            updates.changed().await.unwrap();
            assert!(!config.valid());
            // Windows reports one write several times. Reading in between is told to try again.
            let refused = loop {
                match desktop.catalog.reconnect(&host).await.err() {
                    Some("busy") => tokio::task::yield_now().await,
                    code => break code,
                }
            };
            assert_eq!(refused, Some("conflict"));
            desktop.catalog.finish().await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn a_selected_identity_and_its_adjacent_files_are_bound_to_the_snapshot() {
    let p = Profile::new();
    let key = p.ssh.join("identity");
    fs::write(&key, b"first").unwrap();
    #[cfg(unix)]
    unix::mode(&key, 0o600);
    let (roots, _) = Roots::new(Some(p.home.clone())).unwrap();
    let ids = moke_ssh::local::Identities {
        files: Some(vec![key.clone()]),
        ..Default::default()
    };
    let known = moke_ssh::known_hosts::KnownHosts::default();
    let permit = roots.check_credentials(&ids, &known).unwrap();
    assert_eq!(permit.open(&key).unwrap().metadata().unwrap().len(), 5);
    assert_eq!(
        permit.open(&p.ssh.join("unknown")).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        permit.open(&p.ssh.join("identity.pub")).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    fs::rename(&key, p.ssh.join("old")).unwrap();
    fs::write(&key, b"second").unwrap();
    reported(|| permit.valid());
    assert!(permit.open(&key).is_err());
}

#[cfg(unix)]
mod distributions;
pub(crate) mod jump;
#[cfg(unix)]
mod unix;

#[test]
fn deep_include_blocks_only_the_affected_card() {
    let p = Profile::new();
    fs::write(
        p.ssh.join("config"),
        "Host shallow\n Port 2211\nHost deep\n Include level1\n",
    )
    .unwrap();
    for i in 1..=17 {
        fs::write(
            p.ssh.join(format!("level{i}")),
            format!("Include level{}\n", i + 1),
        )
        .unwrap();
    }
    let s = p.snapshot().unwrap();
    assert_eq!(s.files.len(), 16);
    let d = p.directory();
    assert_eq!(d.missing_includes, 1);
    let rows = &d.groups[0].1;
    assert_eq!(rows[0].usage, moke_domain::SshConfigUse::Evaluated);
    assert!(matches!(
        rows[1].usage,
        moke_domain::SshConfigUse::Blocked(_)
    ));
}

#[test]
fn authenticated_connection_releases_both_watches_and_refuses_late_files() {
    use moke_kernel::{
        control::{OperationId, ReplyKind, RequestId},
        platform::{HostAnswer, HostRequest},
    };
    use std::sync::Arc;
    let p = Profile::new();
    fs::write(p.ssh.join("config"), "Host sample\n  IdentityFile none\n").unwrap();
    let desktop = p.desktop();
    desktop.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(8), async {
            let list = desktop.catalog.list().await.unwrap();
            let card = &list["config"][0];
            let host = desktop.catalog.resolve(card).await.unwrap();
            let config = host.config.as_ref().unwrap();
            let (changes, files) = desktop.catalog.watches();
            let login = crate::remote::Login::new(
                desktop.port.clone(),
                host.clone(),
                12,
                desktop.catalog.clone(),
                Arc::default(),
                |_, _| {},
            );
            let _port = login.port().unwrap();
            let id = RequestId {
                owner: OperationId {
                    instance: desktop.port.instance(),
                    serial: 101,
                },
                generation: 2,
                expected: ReplyKind::Handle,
            };
            let answer = login
                .reply(id, HostRequest::Authenticated { approval: None }, u64::MAX)
                .await;
            assert!(matches!(answer, HostAnswer::Done));
            assert!(changes.upgrade().is_none() && files.upgrade().is_none());
            assert_eq!(
                config
                    .open_file(false, &p.ssh.join("known_hosts"))
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::PermissionDenied
            );
            assert!(!login.invalidated());
            let next = desktop.catalog.reconnect(&host).await.unwrap();
            assert!(next.config.unwrap().valid());
            desktop.catalog.finish().await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn an_import_that_was_written_says_so_when_the_hosts_cannot_be_read_again() {
    let p = Profile::new();
    fs::write(p.ssh.join("config"), "Host web\n HostName 10.0.0.1\n").unwrap();
    let fails = Arc::new(AtomicBool::new(false));
    let desktop = p.failing(fails.clone());
    let run = Default::default();
    desktop.handle().block_on(async {
        let catalog = &desktop.catalog;
        let preview = catalog.preview_import(&json!({})).await.unwrap();
        let ask = json!({"revision":preview["revision"],"choices":[{"row":0,"action":"add"}]});
        fails.store(true, Ordering::Release);
        assert_eq!(catalog.import(&ask, &run).await.unwrap()["added"], 1);
        fails.store(false, Ordering::Release);
        let list = catalog.list().await.unwrap();
        assert_eq!(list["hosts"][0]["name"], "web");
        catalog.finish().await;
    });
}

#[test]
fn picked_files_have_to_be_text_and_say_where_their_keys_are() {
    let p = Profile::new();
    let picked = p.base.join("other");
    let desktop = p.writable();
    desktop.handle().block_on(async {
        let catalog = &desktop.catalog;
        let ask = json!({"files":[picked.to_str().unwrap()]});
        fs::write(
            &picked,
            b"Host web\n HostName 10.0.0.1\n RemoteCommand echo \xff\n",
        )
        .unwrap();
        assert_eq!(catalog.preview_import(&ask).await, Err("file"));
        let folder = json!({"files":[p.ssh.to_str().unwrap()]});
        assert_eq!(catalog.preview_import(&folder).await, Err("file"));
        fs::write(
            &picked,
            "Host web\n HostName 10.0.0.1\n IdentityFile ~/.ssh/k\n",
        )
        .unwrap();
        let preview = catalog.preview_import(&ask).await.unwrap();
        let key = p.home.join(".ssh").join("k");
        assert_eq!(preview["keys"][0]["path"], key.to_str().unwrap());
        assert_eq!(
            preview["groups"][0]["rows"][0]["digest"]
                .as_str()
                .unwrap()
                .len(),
            64
        );
        catalog.finish().await;
    });
}

#[test]
fn a_key_that_is_saved_already_can_be_selected_instead() {
    let p = Profile::new();
    let desktop = p.writable();
    let run = Default::default();
    let key = |name: &str| {
        use moke_ssh::keys::{KeyAlgorithm::Ed25519, generate};
        let path = p.ssh.join(name);
        fs::write(
            &path,
            &*generate(Ed25519, "", name).unwrap().private_key_pem,
        )
        .unwrap();
        path
    };
    let (one, two) = (key("one"), key("two"));
    desktop.handle().block_on(async {
        let catalog = &desktop.catalog;
        let save = |name: &str, path: &std::path::Path, reuse: bool| {
            let mut ask = json!({"method":"file","name":name,"path":path,"reuse":reuse});
            let input = crate::remote::KeyInput::take(&mut ask).unwrap();
            catalog.save_key(input, &run)
        };
        let saved = save("id", &one, true).await.unwrap();
        // The same file under another name is that key, whatever it is called here.
        assert_eq!(save("other", &one, true).await.unwrap(), saved);
        assert_eq!(save("id", &two, true).await, Err("keyExists"));
        save("second", &two, true).await.unwrap();
        // The page for keys adds what it is told to add.
        save("again", &one, false).await.unwrap();
        let keys = catalog.list_keys().await.unwrap();
        assert_eq!(keys["keys"].as_array().unwrap().len(), 3);
        catalog.finish().await;
    });
}

#[test]
fn a_missing_user_config_still_lists_system_hosts() {
    let p = Profile::new();
    fs::write(p.system.join("ssh_config"), "Host site\n User ops\n").unwrap();
    fs::remove_dir(&p.ssh).unwrap();
    let listed = || {
        let dir = p.directory();
        assert_eq!(dir.groups.len(), 1);
        assert_eq!(dir.groups[0].0, moke_domain::SshConfigSource::System);
        assert_eq!(dir.groups[0].1[0].names, ["site"]);
    };
    let absent = p.snapshot().unwrap();
    listed();
    fs::create_dir(&p.ssh).unwrap();
    reported(|| absent.changes.valid());
    let empty = p.snapshot().unwrap();
    listed();
    fs::write(p.ssh.join("config"), "").unwrap();
    reported(|| empty.changes.valid());
    listed();
}

fn check_incomplete_system(p: &Profile, failure: &str) {
    fs::write(
        p.ssh.join("config"),
        "Host app\n User guest\n IdentityFile none\n",
    )
    .unwrap();
    let desktop = p.desktop();
    desktop.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(8), async {
            let catalog = &desktop.catalog;
            let list = catalog.list().await.unwrap();
            assert!(list.get("configError").is_none(), "{list}");
            let cards = list["config"].as_array().unwrap();
            assert_eq!(cards.len(), 1, "{list}");
            let card = &cards[0];
            assert_eq!(card["name"], "app");
            assert_eq!(card["port"], 22);
            assert_eq!(card["file"], "~/.ssh/config");
            assert_eq!(card["mode"], "local");
            assert_eq!(card["reason"], "systemConfigUnreadable");
            assert!(card["reasonFile"].as_str().unwrap().ends_with(failure));
            assert!(catalog.resolve(card).await.is_err());
            // Saved without the system settings, a host could lead elsewhere.
            assert!(catalog.preview_import(&json!({})).await.is_err());
            // Removing the broken system source cannot promote a stale card.
            fs::remove_file(p.system.join("ssh_config")).unwrap();
            assert!(matches!(catalog.resolve(card).await, Err("conflict")));
            let restored = catalog.list().await.unwrap();
            assert_eq!(restored["config"][0]["mode"], "native");
            assert!(catalog.resolve(&restored["config"][0]).await.is_ok());
            catalog.finish().await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn an_unreadable_system_include_preserves_only_user_cards_for_display() {
    let p = Profile::new();
    fs::write(
        p.system.join("ssh_config"),
        "Host partial\nHost *\n Port 2222\n Include broken.conf\n",
    )
    .unwrap();
    fs::write(p.system.join("broken.conf"), b"bad\0data").unwrap();
    check_incomplete_system(&p, "/ssh/broken.conf");
}

#[cfg(unix)]
#[test]
fn system_permission_failures_and_link_loops_keep_user_cards_local() {
    use std::os::unix::fs::symlink;
    let p = Profile::new();
    let root = p.system.join("ssh_config");
    let check = || {
        fs::write(&root, "Include route.conf\n").unwrap();
        check_incomplete_system(&p, "/ssh/route.conf");
    };
    let route = p.system.join("route.conf");
    fs::write(&route, "Port 2222\n").unwrap();
    unix::mode(&route, 0o664);
    check();
    // SAFETY: getuid takes no arguments. Root can read mode 000.
    if unsafe { libc::getuid() } != 0 {
        unix::mode(&route, 0o000);
        check();
    }
    fs::remove_file(&route).unwrap();
    symlink("route.conf", &route).unwrap();
    check();
}

#[test]
fn an_imported_host_leads_where_its_card_did_and_takes_its_place() {
    let p = Profile::new();
    let config = concat!(
        "Host web www\n HostName 10.0.0.1\n IdentityFile ~/.ssh/k\n",
        "Host hop\n HostName 10.0.0.2\n ProxyJump web\n",
        "Host odd\n ProxyCommand arbitrary\n",
    );
    fs::write(p.ssh.join("config"), config).unwrap();
    fs::write(
        p.system.join("ssh_config"),
        "Host gate\n HostName gate.lan\nHost *\n User ops\n Port 2222\n",
    )
    .unwrap();
    let desktop = p.writable();
    let run = Default::default();
    desktop.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            let catalog = &desktop.catalog;
            let list = catalog.list().await.unwrap();
            let card = list["config"][0].clone();
            let direct = catalog.resolve(&card).await.unwrap();
            let login = crate::remote::Login::new(desktop.port.clone(), direct.clone(), 1, catalog.clone(), Default::default(), |_, _| {});
            let check = async |refused: bool, original: bool| {
                catalog.list().await.unwrap();
                let mut ended = json!({"reason":"disconnected"});
                login.publish_connection(std::mem::take(&mut ended), None, true, |s| ended = s);
                let withdrawn = matches!(ended["reason"].as_str(), Some("conflict" | "missing"));
                let rejected = catalog.reconnect(&direct).await.is_err();
                assert_eq!(rejected, refused, "{ended}");
                assert_eq!(withdrawn, rejected, "{ended}");
                assert_eq!(ended["endpoint"].is_string(), original, "{ended}");
            };
            check(false, false).await;
            fs::write(p.ssh.join("config"), format!("{config}\n# note\n")).unwrap();
            check(true, false).await;
            fs::write(p.ssh.join("config"), config).unwrap();
            check(false, false).await;
            let run: &AtomicBool = &run;
            let preview = catalog.preview_import(&json!({})).await.unwrap();
            assert_eq!(preview["groups"][0]["rows"][0]["user"], "ops");
            assert_eq!(preview["groups"][0]["rows"][2]["status"], "unsupported");
            assert_eq!(preview["groups"][1]["system"], true);
            let ask = |revision: &serde_json::Value| {
                json!({"revision":revision,"choices":[{"row":1,"action":"add"}]})
            };
            // Something else was saved after the list was made.
            let other = json!({"name":"other","address":"10.0.0.9","port":22,"user":"me"});
            catalog.save(&other, run).await.unwrap();
            let stale = catalog.import(&ask(&preview["revision"]), run).await;
            assert_eq!(stale, Err("conflict"));
            let preview = catalog.preview_import(&json!({})).await.unwrap();
            // The jump host comes along.
            let done = catalog.import(&ask(&preview["revision"]), run).await.unwrap();
            assert_eq!((&done["added"], &done["updated"]), (&json!(2), &json!(0)));
            assert_eq!(done["keys"][0]["names"], json!(["web"]));
            let key = p.home.join(".ssh").join("k");
            assert_eq!(done["keys"][0]["path"], key.to_str().unwrap());

            let list = catalog.list().await.unwrap();
            let hosts = list["hosts"].as_array().unwrap();
            let saved = |name: &str| hosts.iter().find(|h| h["name"] == name).unwrap();
            for field in ["address", "port", "user"] {
                assert_eq!(saved("web")[field], card[field], "{field}");
            }
            let place = &direct.target.host.endpoint;
            assert_eq!(saved("web")["address"], place.address);
            assert_eq!(saved("hop")["jump"]["address"], place.address);
            assert_eq!(saved("hop")["port"], 2222);
            assert_eq!(done["firstHost"], saved("hop")["id"]);
            // One entry for each host: the saved one, which also answers to the names in the file.
            assert_eq!(list["represented"], 2);
            assert_eq!(saved("web")["aliases"], json!(["web", "www"]));
            let left = list["config"].as_array().unwrap().iter();
            assert_eq!(left.map(|c| &c["name"]).collect::<Vec<_>>(), ["odd", "gate"]);

            // A session opened from the card keeps its name and can connect again.
            let known = catalog.directory().borrow().clone();
            assert_eq!(known.group(&direct.target.host), (Some("web"), false));
            check(false, false).await;
            let mut row = json!({});
            login.publish_connection(json!({}), None, false, |s| row = s);
            assert!(row["endpoint"].is_null(), "import preserved the endpoint");
            let again = catalog.reconnect(&direct).await.unwrap();
            assert_eq!(again.target, direct.target);

            // Changing the saved host does not bring back the entry it came from.
            let mut edit = saved("web").clone();
            let keep = ["source", "id", "revision", "name", "group", "user", "port"];
            edit.as_object_mut()
                .unwrap()
                .retain(|k, _| keep.contains(&k.as_str()));
            edit["address"] = "100.64.0.1".into();
            edit["auth"] = "password".into();
            catalog.save(&edit, run).await.unwrap();
            assert_eq!(catalog.list().await.unwrap()["represented"], 2);

            login.publish_connection(json!({}), None, false, |s| row = s);
            assert_eq!(row["endpoint"], format!("{}@{}:{}", place.username, place.address, place.port));

            check(false, true).await;
            fs::write(p.ssh.join("config"), "").unwrap();
            check(true, true).await;

            // Once the file says something else, both are listed and the import offers the change.
            fs::write(p.ssh.join("config"), config.replace("10.0.0.1", "10.0.0.7")).unwrap();
            check(true, true).await;
            let list = catalog.list().await.unwrap();
            assert!(list["config"].as_array().unwrap().iter().any(|c| c["name"] == "web"));
            let preview = catalog.preview_import(&json!({})).await.unwrap();
            let row = &preview["groups"][0]["rows"][0];
            assert_eq!((&row["status"], &row["checked"]), (&json!("changedBoth"), &json!(false)));
            assert_eq!(row["changes"][0]["to"], "10.0.0.7");
            catalog.finish().await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn an_entry_is_headed_by_the_path_of_its_file_however_many_it_holds() {
    let p = Profile::new();
    let text = "Include conf.d/*.conf\nHost web\n HostName 10.0.0.1\n";
    fs::write(p.ssh.join("config"), text).unwrap();
    fs::create_dir(p.ssh.join("conf.d")).unwrap();
    let two = "Host one\n HostName 10.0.0.2\nHost two\n HostName 10.0.0.3\n";
    fs::write(p.ssh.join("conf.d/10-a.conf"), two).unwrap();
    fs::write(p.ssh.join("conf.d/b.conf"), "Host three\n HostName 10.0.0.4\n").unwrap();
    fs::write(p.system.join("ssh_config"), "Host site\n HostName 10.0.0.5\n").unwrap();
    let desktop = p.writable();
    desktop.handle().block_on(async {
        let list = desktop.catalog.list();
        let list = tokio::time::timeout(Duration::from_secs(10), list);
        let list = list.await.unwrap().unwrap();
        let mut found: Vec<_> = list["config"].as_array().unwrap().iter().collect();
        found.sort_by_key(|card| card["address"].as_str());
        let heads = found.iter().map(|c| (c["group"].as_str().unwrap(), c["system"] == true));
        let want = [
            ("~/.ssh/config", false),
            ("~/.ssh/conf.d/10-a.conf", false),
            ("~/.ssh/conf.d/10-a.conf", false),
            ("~/.ssh/conf.d/b.conf", false),
            ("", true),
        ];
        assert_eq!(heads.collect::<Vec<_>>(), want);
        desktop.catalog.finish().await;
    });
}

#[test]
fn local_ssh_defaults_and_restoration_are_bound_to_the_original_host() {
    use crate::window::{Action, Open, Pane, Remote, Window};
    let profile = Profile::new();
    let bin = profile.home.join("bin");
    fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/bin/sh", bin.join("ssh")).unwrap();
    #[cfg(windows)]
    fs::write(bin.join("ssh.exe"), []).unwrap();
    let path = profile.ssh.join("config");
    fs::write(
        &path,
        "Host alias\n PKCS11Provider test\nHost refused\n RefuseConnection no\n",
    )
    .unwrap();
    let desktop = profile.desktop();
    desktop.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let list = desktop.catalog.list().await.unwrap();
            let card = &list["config"][0];
            assert_eq!(card["localSsh"], true, "{card}");
            assert!(!card.to_string().contains("bin/ssh"));
            let mut refused = list["config"][1].clone();
            refused["mode"] = "local".into();
            refused["localSsh"] = true.into();
            assert_eq!(
                desktop.catalog.resolve(&refused).await.err(),
                Some("unsupported")
            );
            let host = desktop
                .catalog
                .resolve_default(&json!({"sshConfig":"alias"}))
                .await
                .unwrap();
            assert!(host.local_ssh());
            assert!(host.config.as_ref().unwrap().hop(false).is_none());
            let link = desktop.sessions.first(host).await.unwrap();
            let saved = Remote::capture(&link);
            let pane = Pane {
                open: Open::Host(saved.clone()),
                title: String::new(),
                dir: String::new(),
            };
            let window = Window::ordered(2, [(1, pane.clone()), (2, pane)]);
            let rows = window.startup(&desktop.catalog).await;
            assert_eq!(rows[0].action, Action::OnSelect);
            assert_eq!(rows[1].action, Action::Start);
            let restored = saved.resolve(&desktop.catalog).await.unwrap();
            assert!(restored.local_ssh());
            assert_eq!(restored.card["id"], card["id"]);
            let mut changed = desktop.catalog.config_changes();
            fs::write(
                path,
                "Host alias\n HostName changed.example\n PKCS11Provider other\n",
            )
            .unwrap();
            changed.changed().await.unwrap();
            assert_eq!(desktop.catalog.resolve(card).await.err(), Some("conflict"));
            assert_eq!(
                saved.resolve(&desktop.catalog).await.err(),
                Some("conflict")
            );
            desktop.sessions.close(&link).await;
            desktop.catalog.finish().await;
        })
        .await
        .unwrap()
    })
}

#[test]
fn missing_key_lines_only_name_explicit_private_files_of_the_requested_hop() {
    let p = Profile::new();
    let text = concat!(
        "Host app\n ProxyJump gw\n IdentityFile ~/.ssh/absent\n IdentityFile ~/.ssh/absent\n",
        " IdentityFile ~/.ssh/present\n IdentityFile ~/.ssh/public.pub\n",
        "Host gw\n IdentityFile ~/.ssh/gateway\n",
        "Host implicit\n User user\nHost disabled\n IdentityFile none\n",
    );
    fs::write(p.ssh.join("config"), text).unwrap();
    let path = p.ssh.join("present");
    fs::write(&path, "not a key").unwrap();
    #[cfg(unix)]
    unix::mode(&path, 0o600);
    jump::run(p.desktop(), async |d| {
        let host = jump::resolve(d, "app").await;
        let config = host.config.unwrap();
        assert_eq!(
            config.missing_key_notice(true, true),
            "未找到私钥 ~/.ssh/gateway"
        );
        assert_eq!(
            config.missing_key_notice(false, false),
            "Private key not found: ~/.ssh/absent"
        );
        assert!(!host.card.to_string().contains("absent"));
        for name in ["implicit", "disabled"] {
            let entry = jump::resolve(d, name).await;
            assert_eq!(entry.config.unwrap().missing_key_notice(false, false), "");
        }
    });
}
