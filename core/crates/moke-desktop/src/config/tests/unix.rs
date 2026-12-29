// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::{Command, Stdio},
};

pub(super) fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

#[test]
fn ordinary_config_modes_and_system_entry_point_are_distinct() {
    let p = Profile::new();
    let user = p.ssh.join("config");
    let site = p.system.join("ssh_config");
    let included = p.system.join("defaults");
    fs::write(&user, "Host app\n").unwrap();
    fs::write(&site, "Include defaults\n").unwrap();
    fs::write(&included, "Host *\n Port 2227\n").unwrap();
    mode(&user, 0o644);
    mode(&site, 0o666);
    mode(&included, 0o644);
    let snapshot = p.snapshot().unwrap();
    assert_eq!(p.directory().groups[0].1[0].target.place.port, 2227);
    mode(&included, 0o664);
    assert!(!snapshot.changes.valid());
    assert!(matches!(p.snapshot(), Err("permission")));
    mode(&included, 0o644);
    mode(&user, 0o646);
    assert!(matches!(p.snapshot(), Err("permission")));
}

#[test]
fn linked_directories_targets_and_key_permissions_revoke_approval() {
    let p = Profile::new();
    let target = p.home.join("profiles");
    fs::create_dir(&target).unwrap();
    symlink("../profiles", p.ssh.join("parts")).unwrap();
    fs::write(p.ssh.join("config"), "Include parts/*.conf\nHost app\n").unwrap();
    let item = target.join("base.conf");
    let absent = p.snapshot().unwrap();
    fs::write(&item, "Port 2208\n").unwrap();
    assert!(!absent.changes.valid());
    let old = p.snapshot().unwrap();
    fs::write(&item, "Port 2308\n").unwrap();
    assert!(!old.changes.valid());
    let old = p.snapshot().unwrap();
    fs::rename(&target, p.home.join("moved")).unwrap();
    assert!(!old.changes.valid());
    let old = p.snapshot().unwrap();
    symlink("../moved", p.ssh.join("new")).unwrap();
    fs::rename(p.ssh.join("new"), p.ssh.join("parts")).unwrap();
    assert!(!old.changes.valid());
    assert_eq!(p.directory().groups[0].1[0].target.place.port, 2308);
    let (roots, _) = Roots::new(Some(p.home.clone())).unwrap();
    let key = p.home.join("key");
    fs::write(&key, "synthetic").unwrap();
    mode(&key, 0o600);
    let alias = p.ssh.join("chosen");
    symlink("../key", &alias).unwrap();
    let ids = moke_ssh::local::Identities {
        files: Some(vec![alias.clone()]),
        ..Default::default()
    };
    let check = || roots.check_credentials(&ids, &Default::default());
    let permit = check().unwrap();
    permit.open(&alias).unwrap();
    mode(&key, 0o644);
    assert!(permit.open(&alias).is_err());
    assert!(matches!(check(), Err("permission")));
    let other = Profile::new();
    symlink(other.home.join("key"), p.ssh.join("replacement")).unwrap();
    fs::rename(p.ssh.join("replacement"), alias).unwrap();
    assert!(matches!(check(), Err("permission")));
}

// Only submit the synthetic file with absolute includes to the oracle.
// The production reader never executes a command or resolves a host.
#[test]
fn include_paths_and_effective_options_agree_with_ssh() {
    let p = Profile::new();
    let dir = p.ssh.join("parts");
    fs::create_dir(&dir).unwrap();
    for (name, port) in [
        ("Zulu.conf", 2201),
        ("alpha.conf", 2202),
        (".hidden.conf", 2222),
        (r"back\slash.conf", 2210),
        ("backslash.conf", 2211),
        ("x y.conf", 2212),
        ("*literal", 2213),
    ] {
        fs::write(
            dir.join(name),
            format!("Port {port}\n IdentityFile \"~/keys/{name}\"\n"),
        )
        .unwrap();
    }
    let root = p.ssh.join("config");
    for pattern in [
        "*.conf",
        "z*.conf",
        "zulu.conf",
        "[a-z]*.conf",
        r"back\slash.conf",
        r"back\\\\slash.conf",
        r"x\ y.conf",
        r"\*literal",
        "missing/*.cfg",
    ] {
        fs::write(&root,format!("Host sample\n Include {}/{pattern}\n HostName endpoint\n User guest\n Port 2299\n IdentityFile ~/.ssh/final\n",dir.display())).unwrap();
        let ssh = Command::new("/usr/bin/ssh")
            .args(["-G", "-F"])
            .arg(&root)
            .arg("sample")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &p.home)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            ssh.status.success(),
            "{pattern}: {}",
            String::from_utf8_lossy(&ssh.stderr)
        );
        let stdout = String::from_utf8(ssh.stdout).unwrap();
        let fields = |prefix: &str| {
            stdout
                .lines()
                .filter_map(|line| line.strip_prefix(prefix))
                .collect::<Vec<_>>()
        };
        let listing = p.directory();
        let row = &listing.groups[0].1[0];
        let t = &row.target;
        assert_eq!(fields("hostname "), [&t.place.address], "{pattern}");
        assert_eq!(fields("port "), [t.place.port.to_string()], "{pattern}");
        assert_eq!(fields("user "), [&t.place.username], "{pattern}");
        assert_eq!(
            fields("identityfile "),
            t.options["IdentityFile"],
            "{pattern}"
        );
        assert_eq!(row.usage, moke_domain::SshConfigUse::Evaluated, "{pattern}");
    }
}

#[test]
fn a_literal_key_path_does_not_gain_a_directory_separator() {
    let p = Profile::new();
    let literal = p.ssh.join(r"key\file");
    fs::write(&literal, b"synthetic").unwrap();
    mode(&literal, 0o600);
    fs::write(
        p.ssh.join("config"),
        r"Host entry
 IdentityFile ~/.ssh/key\file
",
    )
    .unwrap();
    let desktop = p.desktop();
    desktop.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(8), async {
            let list = desktop.catalog.list().await.unwrap();
            let host = desktop.catalog.resolve(&list["config"][0]).await.unwrap();
            let approval = host.config.unwrap();
            assert_eq!(
                approval.identities.files.as_ref().unwrap(),
                std::slice::from_ref(&literal)
            );
            approval.open_file(&literal).unwrap();
            assert!(approval.open_file(&p.ssh.join("key/file")).is_err());
            desktop.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}
