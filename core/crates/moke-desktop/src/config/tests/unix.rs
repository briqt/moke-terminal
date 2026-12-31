// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::config::Approved;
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

/// As where the algorithms for the whole system are kept in a place of their own.
#[test]
fn what_the_system_includes_can_be_outside_of_its_folder_and_is_checked_on_the_way() {
    let p = Profile::new();
    let entries = p.home.join("etc/policies/back-ends");
    let vendor = p.home.join("usr/share/policies/DEFAULT");
    fs::create_dir_all(&entries).unwrap();
    fs::create_dir_all(&vendor).unwrap();
    let (entry, file) = (entries.join("openssh.config"), vendor.join("openssh.txt"));
    fs::write(&file, "Port 2201\n").unwrap();
    symlink(&file, &entry).unwrap();
    fs::write(p.ssh.join("config"), "Host app\n").unwrap();
    let main = p.system.join("ssh_config");
    let include = |path: &Path| format!("Match final all\n Include {}\n", path.display());
    fs::write(&main, include(&entry)).unwrap();
    let port = || p.directory().groups[0].1[0].target.place.port;
    let first = p.snapshot().unwrap();
    assert_eq!(port(), 2201);

    // Another choice of the administrator is a link to another file.
    let other = p.home.join("usr/share/policies/FUTURE.txt");
    fs::write(&other, "Port 2202\n").unwrap();
    symlink(&other, entries.join("new")).unwrap();
    fs::rename(entries.join("new"), &entry).unwrap();
    assert!(!first.changes.valid());
    assert_eq!(port(), 2202);
    symlink(
        "../../../usr/share/policies/DEFAULT/openssh.txt",
        entries.join("new"),
    )
    .unwrap();
    fs::rename(entries.join("new"), &entry).unwrap();
    assert_eq!(port(), 2201);

    // Nobody else may write on the way there, before the link or behind it.
    let above = [entries.parent().unwrap(), vendor.parent().unwrap()];
    for place in [&*entries, &*vendor, &*file, above[0], above[1]] {
        let read = p.snapshot().unwrap();
        let before = fs::metadata(place).unwrap().permissions().mode();
        for write in [0o020, 0o002] {
            mode(place, before | write);
            assert!(!read.changes.valid(), "{place:?}");
            assert!(matches!(p.snapshot(), Err("permission")), "{place:?}");
        }
        mode(place, before);
        assert_eq!(port(), 2201);
    }
    // The same without any link, and with a pattern.
    for (path, there) in [(file.clone(), 2201), (vendor.join("*.txt"), 2201)] {
        fs::write(&main, include(&path)).unwrap();
        assert_eq!(port(), there);
        mode(&file, 0o664);
        assert!(matches!(p.snapshot(), Err("permission")));
        mode(&file, 0o644);
    }
    for path in ["..", "../x", "a/../../../../../../../../../../x"] {
        fs::write(&main, include(&vendor.join(path))).unwrap();
        assert!(matches!(p.snapshot(), Err("unsupported")), "{path}");
    }
    let outside = Profile::new();
    fs::write(&main, include(&outside.home.join("external"))).unwrap();
    assert!(matches!(p.snapshot(), Err("unsupported")));

    // Nothing of this holds for the files of the user.
    fs::write(&main, include(&entry)).unwrap();
    let user = format!("Host app\n{}", include(&outside.home.join("external")));
    fs::write(p.ssh.join("config"), user).unwrap();
    assert!(matches!(p.snapshot(), Err("unsupported")));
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
    // The mode bits of the folder say nothing of this.
    let (way, _) = traversed();
    let read = way.snapshot().unwrap();
    grant(&way.home, "add_file,delete_child");
    assert!(!read.changes.valid());
    grant(&rule, "append");
    assert!(!first.changes.valid());
    assert!(matches!(p.snapshot(), Err("permission")));
    fs::remove_file(&rule).unwrap();
    fs::write(&rule, "Port 2227\n").unwrap();
    grant(&vendor, "add_file,delete_child");
    assert!(matches!(p.snapshot(), Err("permission")));

    // Outside of the folder of the system also without a link.
    let elsewhere = p.home.join("elsewhere");
    fs::write(&elsewhere, "Port 2228\n").unwrap();
    let include = format!("Include {}\n", elsewhere.display());
    fs::write(p.system.join("ssh_config"), include).unwrap();
    p.snapshot().unwrap();
    grant(&elsewhere, "append");
    assert!(matches!(p.snapshot(), Err("permission")));
}

/// A configuration that leads over a linked folder and a pattern, and a key beside it.
fn traversed() -> (Profile, crate::remote::Result<Arc<Approved>>) {
    let p = Profile::new();
    let dotfiles = p.home.join("dotfiles");
    fs::rename(&p.ssh, &dotfiles).unwrap();
    symlink("dotfiles", &p.ssh).unwrap();
    fs::create_dir(p.ssh.join("parts")).unwrap();
    let write = |name: &str, text: &str| {
        fs::write(p.ssh.join(name), text).unwrap();
        mode(&p.ssh.join(name), 0o600);
    };
    write("config", "Include parts/*.conf\nInclude later\nHost app\n");
    write("parts/base.conf", "Port 2208\n");
    write("identity", "synthetic");
    fs::write(p.home.join(".history"), "one\n").unwrap();
    fs::write(p.system.join("ssh_config"), "Port 22\n").unwrap();
    let approved = approve(&p);
    (p, approved)
}

fn approve(p: &Profile) -> crate::remote::Result<Arc<Approved>> {
    let (roots, _) = Roots::new(Some(p.home.clone())).unwrap();
    let ids = moke_ssh::local::Identities {
        files: Some(vec![p.ssh.join("identity")]),
        ..Default::default()
    };
    roots.check_credentials(&ids, &Default::default())
}

fn append(path: &Path) {
    use std::io::Write;
    let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(b"more\n").unwrap();
}

#[test]
fn other_files_in_the_folders_on_the_way_change_nothing() {
    let (p, files) = traversed();
    let files = files.unwrap();
    let read = p.snapshot().unwrap();
    let history = p.home.join(".history");
    let valid = |what: &str| {
        assert!(read.changes.valid(), "{what}");
        assert!(files.valid(), "{what}: files");
        assert!(files.open(&p.ssh.join("identity")).is_ok(), "{what}: open");
    };
    valid("nothing");
    append(&history);
    valid("a file of the home folder is written");
    fs::write(p.home.join("new"), "x").unwrap();
    valid("one is made");
    fs::rename(p.home.join("new"), &history).unwrap();
    valid("one replaces another");
    mode(&history, 0o600);
    valid("one gets other permissions");
    fs::remove_file(&history).unwrap();
    valid("one is removed");
    fs::create_dir(p.home.join("folder")).unwrap();
    fs::write(p.home.join("folder/file"), "x").unwrap();
    fs::remove_dir_all(p.home.join("folder")).unwrap();
    valid("a folder comes and goes");
    fs::write(p.ssh.join("authorized_keys"), "x").unwrap();
    fs::write(p.system.join("moduli"), "x").unwrap();
    fs::write(p.system.parent().unwrap().join("hosts"), "x").unwrap();
    valid("files beside the configuration");
}

#[test]
fn a_folder_that_is_written_all_the_time_holds_nothing_up() {
    let (p, files) = traversed();
    let files = files.unwrap();
    let read = p.snapshot().unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let mut writers = vec![];
        for n in 0..4 {
            let (home, stop) = (&p.home, &stop);
            writers.push(s.spawn(move || {
                let (a, b) = (home.join(format!("a{n}")), home.join(format!("b{n}")));
                let mut count = 0;
                while !stop.load(Ordering::Acquire) {
                    fs::write(&a, "x").unwrap();
                    fs::rename(&a, &b).unwrap();
                    count += 1;
                }
                count
            }));
        }
        let start = std::time::Instant::now();
        let mut slowest = Duration::ZERO;
        while start.elapsed() < Duration::from_millis(1500) {
            let begun = std::time::Instant::now();
            let valid = read.changes.valid() && files.valid();
            slowest = slowest.max(begun.elapsed());
            if !valid {
                stop.store(true, Ordering::Release);
            }
            assert!(valid);
            std::thread::sleep(Duration::from_millis(5));
        }
        stop.store(true, Ordering::Release);
        let written: usize = writers.into_iter().map(|w| w.join().unwrap()).sum();
        println!("{written} files written, a look took {slowest:?} at most");
        // Generous for a machine that is busy with other tests.
        assert!(slowest < Duration::from_millis(500), "{slowest:?}");
    });
    // What was written before does not hide what matters.
    fs::write(p.ssh.join("later"), "Port 1\n").unwrap();
    assert!(!read.changes.valid());
}

/// Nobody looks while a question waits for its answer.
#[test]
fn any_number_of_files_can_be_written_between_two_looks() {
    let (p, files) = traversed();
    let files = files.unwrap();
    let read = p.snapshot().unwrap();
    for n in 0..2000 {
        let path = p.home.join(format!("n{}", n % 7));
        fs::write(&path, "x").unwrap();
        fs::remove_file(path).unwrap();
    }
    // Linux keeps a limited number of reports, 16384 by default, and drops what comes then.
    #[cfg(target_os = "linux")]
    assert!(read.changes.waiting() < 1024, "{}", read.changes.waiting());
    assert!(read.changes.valid() && files.valid());
    mode(&p.ssh.join("identity"), 0o644);
    assert!(read.changes.valid() && !files.valid());
    append(&p.ssh.join("config"));
    assert!(!read.changes.valid());
}

#[test]
fn whatever_leads_to_other_content_is_noticed_among_other_files() {
    type Change = fn(&Profile);
    let changes: &[(&str, Change)] = &[
        ("the file is replaced by an equal one", |p| {
            let new = p.home.join("new");
            fs::copy(p.ssh.join("config"), &new).unwrap();
            fs::rename(new, p.ssh.join("config")).unwrap();
        }),
        ("it is written in place", |p| append(&p.ssh.join("config"))),
        ("it is gone", |p| {
            fs::remove_file(p.ssh.join("config")).unwrap()
        }),
        ("its folder is replaced", |p| {
            fs::rename(p.home.join("dotfiles"), p.home.join("old")).unwrap();
            fs::create_dir(p.home.join("dotfiles")).unwrap();
        }),
        ("the link leads elsewhere", |p| {
            fs::create_dir(p.home.join("other")).unwrap();
            // The new link can get the very number of the old one.
            fs::remove_file(&p.ssh).unwrap();
            symlink("other", &p.ssh).unwrap();
        }),
        ("a folder takes the place of the link", |p| {
            fs::remove_file(&p.ssh).unwrap();
            fs::create_dir(&p.ssh).unwrap();
        }),
        ("a link takes the place of a folder", |p| {
            fs::rename(p.ssh.join("parts"), p.home.join("parts")).unwrap();
            symlink("../parts", p.ssh.join("parts")).unwrap();
        }),
        ("a file joins those of the pattern", |p| {
            fs::write(p.ssh.join("parts/new.conf"), "Port 1\n").unwrap()
        }),
        ("one leaves them", |p| {
            fs::remove_file(p.ssh.join("parts/base.conf")).unwrap()
        }),
        ("a file that was missing appears", |p| {
            fs::write(p.ssh.join("later"), "Port 1\n").unwrap()
        }),
        ("a folder on the way opens up", |p| mode(&p.home, 0o777)),
        ("a folder on the way is closed", |p| mode(&p.home, 0o000)),
        ("the home folder is replaced", |p| {
            fs::rename(&p.home, p.home.with_extension("old")).unwrap();
            fs::create_dir(&p.home).unwrap();
        }),
        ("a link to it takes the place of the home folder", |p| {
            let old = p.home.with_extension("old");
            fs::rename(&p.home, &old).unwrap();
            symlink(old, &p.home).unwrap();
        }),
        ("the system file is replaced", |p| {
            fs::write(p.home.join("new"), "Port 1\n").unwrap();
            fs::rename(p.home.join("new"), p.system.join("ssh_config")).unwrap();
        }),
    ];
    for (what, change) in changes {
        let (p, _) = traversed();
        let read = p.snapshot().unwrap();
        append(&p.home.join(".history"));
        assert!(read.changes.valid(), "{what}");
        // One report from the same folder comes first, and one after it.
        fs::write(p.home.join("before"), "x").unwrap();
        change(&p);
        let _ = fs::write(p.home.join("after"), "x");
        assert!(!read.changes.valid(), "{what}");
        mode(&p.home, 0o700);
        assert!(!read.changes.valid(), "{what}: for good");
        let _ = fs::remove_dir_all(p.home.with_extension("old"));
    }
    let keys: &[(&str, Change)] = &[
        ("the key is replaced", |p| {
            fs::write(p.home.join("new"), "synthetic").unwrap();
            mode(&p.home.join("new"), 0o600);
            fs::rename(p.home.join("new"), p.ssh.join("identity")).unwrap();
        }),
        ("others may read it", |p| {
            mode(&p.ssh.join("identity"), 0o644)
        }),
        ("a certificate appears", |p| {
            fs::write(p.ssh.join("identity-cert.pub"), "x").unwrap()
        }),
    ];
    for (what, change) in keys {
        let (p, files) = traversed();
        let files = files.unwrap();
        append(&p.home.join(".history"));
        assert!(files.valid(), "{what}");
        change(&p);
        assert!(!files.valid(), "{what}");
        assert!(files.open(&p.ssh.join("identity")).is_err(), "{what}");
    }
}

#[test]
fn a_configuration_that_did_not_exist_is_noticed() {
    let p = Profile::new();
    fs::remove_dir(&p.ssh).unwrap();
    let read = p.snapshot().unwrap();
    fs::write(p.home.join("new"), "x").unwrap();
    assert!(read.changes.valid());
    fs::create_dir(&p.ssh).unwrap();
    assert!(!read.changes.valid());
    let read = p.snapshot().unwrap();
    fs::write(p.ssh.join("known_hosts"), "x").unwrap();
    assert!(read.changes.valid());
    fs::write(p.ssh.join("config"), "Host app\n").unwrap();
    assert!(!read.changes.valid());
}
