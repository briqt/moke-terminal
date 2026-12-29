// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Roots, Snapshot};
use crate::{control::Desktop, remote::Catalog};
use moke_domain::{SshConfigDirectory, ssh_config_snapshot};
use moke_kernel::store::{StoreCall, StoreReply};
use std::{fs, path::PathBuf, time::Duration};

struct Profile {
    base: PathBuf,
    home: PathBuf,
    ssh: PathBuf,
    system: PathBuf,
}
impl Profile {
    fn new() -> Self {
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
            for (name, mode, reason) in [
                ("other", "local", "ProxyCommand"),
                ("hop", "local", "ProxyJump"),
                ("disabled", "blocked", "RefuseConnection"),
                ("unresolved", "blocked", "Include"),
            ] {
                assert_eq!(card(name)["mode"], mode);
                assert_eq!(card(name)["reason"], reason);
                assert_eq!(
                    desktop.catalog.resolve(card(name)).await.err(),
                    Some("unsupported")
                );
            }
            assert!(!list.to_string().contains("arbitrary"));
            let host = desktop.catalog.resolve(card("box")).await.unwrap();
            let config = host.config.as_ref().unwrap();
            config.recheck().await.unwrap();
            assert!(config.identities.files.as_ref().unwrap().is_empty());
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
            let (changes, files) = config.watches();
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
                    .open_file(&p.ssh.join("known_hosts"))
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
