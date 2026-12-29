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
fn a_pipe_in_place_of_a_file_holds_up_nothing() {
    let p = Profile::new();
    let pipe = p.ssh.join("pipe");
    let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    let pipe = pipe.to_str().unwrap();
    let desktop = p.writable();
    let run = Default::default();
    desktop.handle().block_on(async {
        let catalog = &desktop.catalog;
        let ask = json!({"files":[pipe]});
        let picked = tokio::time::timeout(Duration::from_secs(2), catalog.preview_import(&ask));
        assert_eq!(picked.await.unwrap(), Err("file"));
        let mut ask = json!({"method":"file","name":"id","path":pipe});
        let input = crate::remote::KeyInput::take(&mut ask).unwrap();
        let saved = tokio::time::timeout(Duration::from_secs(2), catalog.save_key(input, &run));
        assert_eq!(saved.await.unwrap(), Err("keyFile"));
        catalog.finish().await;
    });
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
                approval
                    .hop(false)
                    .unwrap()
                    .identities
                    .files
                    .as_ref()
                    .unwrap(),
                std::slice::from_ref(&literal)
            );
            approval.open_file(false, &literal).unwrap();
            let other = p.ssh.join("key/file");
            assert!(approval.open_file(false, &other).is_err());
            desktop.catalog.finish().await;
        })
        .await
        .unwrap();
    });
}

fn oracle_port(profile: &Profile, pattern: &str, locale: &str) -> i32 {
    let root = profile.ssh.join("config");
    fs::write(
        &root,
        format!(
            "Host sample\n Include {}/{pattern}\n Port 2299\n",
            profile.ssh.display()
        ),
    )
    .unwrap();
    let out = Command::new("/usr/bin/ssh")
        .args(["-G", "-F"])
        .arg(&root)
        .arg("sample")
        .env("HOME", &profile.home)
        .env("LC_ALL", locale)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{pattern} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("port ")?.parse().ok())
        .unwrap()
}

fn compare(profile: &Profile, pattern: &str, locale: &str) {
    let expected = oracle_port(profile, pattern, locale);
    let dir = profile.directory();
    let row = &dir.groups[0].1[0];
    assert_eq!(row.usage, moke_domain::SshConfigUse::Evaluated, "{pattern}");
    assert_eq!(row.target.place.port, expected, "{pattern} ({locale})");
}

#[test]
fn include_skips_directories_and_follows_links_to_regular_files() {
    let p = Profile::new();
    let dir = p.ssh.join("parts");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(p.ssh.join("default"), "Port 2233\n").unwrap();
    symlink("sub", dir.join("alias")).unwrap();
    symlink("../default", dir.join("entry")).unwrap();
    for pattern in ["parts/*", "parts/sub", "parts/alias", "parts/"] {
        compare(&p, pattern, "C");
    }
}

#[test]
fn include_skips_regular_files_in_directory_positions() {
    let p = Profile::new();
    let dir = p.ssh.join("parts");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("file"), "Port 2211\n").unwrap();
    fs::write(dir.join("sub/default"), "Port 2233\n").unwrap();
    for pattern in ["parts/*/default", "parts/file/default"] {
        compare(&p, pattern, "C");
    }
}

#[test]
fn include_range_ignores_desktop_collation() {
    let p = Profile::new();
    fs::write(p.ssh.join("Alpha.conf"), "Port 2201\n").unwrap();
    fs::write(p.ssh.join("alpha2.conf"), "Port 2202\n").unwrap();
    fs::create_dir(p.ssh.join("more")).unwrap();
    fs::write(p.ssh.join("more/é.conf"), "Port 2298\n").unwrap();
    // A thread-local setting exercises the desktop locale without changing
    // any other test. A minimal system may have no language packs.
    // SAFETY: ownership and restoration are confined to this test thread.
    unsafe {
        let locale = libc::newlocale(
            libc::LC_ALL_MASK,
            c"en_US.UTF-8".as_ptr(),
            std::ptr::null_mut(),
        );
        if !locale.is_null() {
            let prior = libc::uselocale(locale);
            assert!(!prior.is_null());
            let result = std::panic::catch_unwind(|| {
                compare(&p, "[a-z]*.conf", "en_US.UTF-8");
                compare(&p, "more/[a-z]*.conf", "en_US.UTF-8");
            });
            assert_eq!(libc::uselocale(prior), locale);
            libc::freelocale(locale);
            if let Err(e) = result {
                std::panic::resume_unwind(e)
            }
        }
    }
    compare(&p, "[a-z]*.conf", "C");
}

#[test]
fn include_unclosed_bracket_is_literal() {
    let p = Profile::new();
    fs::write(p.ssh.join("a[1.conf"), "Port 2201\n").unwrap();
    compare(&p, "a[1.conf", "C");
    compare(&p, r"a\[1.conf", "C");
}

#[cfg(target_os = "macos")]
#[test]
fn a_new_link_outside_the_watched_directories_retires_key_access() {
    let p = Profile::new();
    let other = Profile::new();
    let key = p.ssh.join("identity");
    fs::write(&key, "synthetic").unwrap();
    mode(&key, 0o600);
    let (roots, _) = Roots::new(Some(p.home.clone())).unwrap();
    let ids = moke_ssh::local::Identities {
        files: Some(vec![key.clone()]),
        ..Default::default()
    };
    let permit = roots.check_credentials(&ids, &Default::default()).unwrap();
    assert!(permit.valid());
    fs::hard_link(&key, other.home.join("link")).unwrap();
    assert!(!permit.valid());
}

#[test]
fn system_includes_follow_trusted_links_and_watch_both_ends() {
    let p = Profile::new();
    let fragments = p.system.join("ssh_config.d");
    let vendor = p.home.join("usr/lib/site");
    fs::create_dir(&fragments).unwrap();
    fs::create_dir_all(&vendor).unwrap();
    fs::write(p.ssh.join("config"), "Host app\n").unwrap();
    fs::write(p.system.join("ssh_config"), "Include ssh_config.d/*.conf\n").unwrap();
    let entry = fragments.join("20-route.conf");
    let file = vendor.join("rule");
    symlink(vendor.join("active"), &entry).unwrap();
    symlink("rule", vendor.join("active")).unwrap();
    fs::write(&file, "Host app\n ProxyCommand route\n").unwrap();
    let initial = p.snapshot().unwrap();
    assert!(matches!(
        p.directory().groups[0].1[0].usage,
        moke_domain::SshConfigUse::Local(_)
    ));
    fs::write(&file, "Host app\n Port 2202\n").unwrap();
    assert!(!initial.changes.valid());
    let current = p.snapshot().unwrap();
    assert_eq!(p.directory().groups[0].1[0].target.place.port, 2202);
    symlink("../../../usr/lib/site/rule", fragments.join("new")).unwrap();
    fs::rename(fragments.join("new"), &entry).unwrap();
    assert!(!current.changes.valid());
    let current = p.snapshot().unwrap();
    mode(&vendor, 0o777);
    assert!(!current.changes.valid());
    assert!(matches!(p.snapshot(), Err("permission")));
    mode(&vendor, 0o755);
    mode(&file, 0o666);
    assert!(matches!(p.snapshot(), Err("permission")));

    // Neither an isolated system tree nor the user file may leave the profile.
    let outside = Profile::new();
    let external = outside.home.join("external");
    fs::write(&external, "Port 2203\n").unwrap();
    symlink(&external, fragments.join("new")).unwrap();
    fs::rename(fragments.join("new"), &entry).unwrap();
    assert!(matches!(p.snapshot(), Err("permission")));
    fs::remove_file(entry).unwrap();
    symlink(external, p.ssh.join("external")).unwrap();
    fs::write(p.ssh.join("config"), "Include external\nHost app\n").unwrap();
    assert!(matches!(p.snapshot(), Err("permission")));
}

#[cfg(target_os = "macos")]
#[test]
fn system_links_reject_extended_write_grants_even_with_safe_mode_bits() {
    let p = Profile::new();
    mode(&p.home, 0o700);
    let vendor = p.home.join("vendor");
    fs::create_dir(&vendor).unwrap();
    let rule = vendor.join("route");
    fs::write(p.ssh.join("config"), "Host app\n").unwrap();
    fs::write(p.system.join("ssh_config"), "Include route\n").unwrap();
    fs::write(&rule, "Port 2227\n").unwrap();
    symlink(&rule, p.system.join("route")).unwrap();
    let grant = |path: &Path, rights: &str| {
        assert!(
            Command::new("/bin/chmod")
                .args(["+a", &format!("everyone allow {rights}")])
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o022, 0);
    };
    grant(&rule, "read");
    let first = p.snapshot().unwrap();
    grant(&rule, "append");
    assert!(!first.changes.valid());
    assert!(matches!(p.snapshot(), Err("permission")));
    fs::remove_file(&rule).unwrap();
    fs::write(&rule, "Port 2227\n").unwrap();
    grant(&vendor, "add_file,delete_child");
    assert!(matches!(p.snapshot(), Err("permission")));
}
