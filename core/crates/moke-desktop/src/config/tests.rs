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
        let base = std::env::temp_dir().join(crate::new_id().unwrap());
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
    assert_eq!(p.directory().missing_includes, 1);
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
            assert_eq!(
                desktop.catalog.reconnect(&host).await.err(),
                Some("conflict")
            );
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
    assert!(permit.open(&key).is_err());
    assert!(!permit.valid());
}

#[cfg(unix)]
mod unix;
