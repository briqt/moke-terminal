// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! What distributions set for all hosts, written for this test: the same settings in the same
//! places, not their files. With any of it, a host of the user's file is opened directly.

use super::{jump, unix::mode, *};
use std::{os::unix::fs::symlink, path::Path, process::Command};

/// The name of a file, and its text or where it leads. `{}` stands for the root of the system.
type Files = &'static [(
    &'static str,
    std::result::Result<&'static str, &'static str>,
)];

const VIRTUAL: &str = "Host .host machine/.host
    ProxyCommand /usr/lib/vm/proxy local %p
    ProxyUseFdpass yes
    CheckHostIP no
Host unix/* vsock/* machine/*
    ProxyCommand /usr/lib/vm/proxy %h %p
    ProxyUseFdpass yes
    CheckHostIP no
    StrictHostKeyChecking no
    UserKnownHostsFile /dev/null
";

const SYSTEMS: &[(&str, Files)] = &[
    (
        "Debian 13",
        &[
            (
                "etc/ssh/ssh_config",
                Ok("Include {}/etc/ssh/ssh_config.d/*.conf
Host *
    SendEnv LANG LC_* COLORTERM
    HashKnownHosts yes
    GSSAPIAuthentication yes
"),
            ),
            (
                "etc/ssh/ssh_config.d/20-vm.conf",
                Err("{}/usr/lib/vm/ssh_config.d/20-vm.conf"),
            ),
            ("usr/lib/vm/ssh_config.d/20-vm.conf", Ok(VIRTUAL)),
        ],
    ),
    (
        "Ubuntu 24.04",
        &[(
            "etc/ssh/ssh_config",
            Ok("Include {}/etc/ssh/ssh_config.d/*.conf
Host *
    SendEnv LANG LC_*
    HashKnownHosts yes
    GSSAPIAuthentication yes
"),
        )],
    ),
    (
        "Fedora 44",
        &[
            (
                "etc/ssh/ssh_config",
                Ok("Include {}/etc/ssh/ssh_config.d/*.conf\n"),
            ),
            (
                "etc/ssh/ssh_config.d/20-vm.conf",
                Err("../../../usr/lib/vm/ssh_config.d/20-vm.conf"),
            ),
            ("usr/lib/vm/ssh_config.d/20-vm.conf", Ok(VIRTUAL)),
            (
                "etc/ssh/ssh_config.d/30-emulator.conf",
                Ok("Host emu/* emu:system/*
    ProxyCommand /usr/libexec/emu-proxy %h %p
    ProxyUseFdpass yes
    CheckHostIP no
"),
            ),
            (
                "etc/ssh/ssh_config.d/50-site.conf",
                Ok("Match final all
    Include {}/etc/policies/back-ends/openssh.config
    GSSAPIAuthentication yes
    ForwardX11Trusted yes
    SendEnv COLORTERM
"),
            ),
            (
                "etc/policies/back-ends/openssh.config",
                Err("{}/usr/share/policies/DEFAULT/openssh.txt"),
            ),
            (
                "usr/share/policies/DEFAULT/openssh.txt",
                Ok("Ciphers aes256-gcm@openssh.com,aes128-ctr
MACs hmac-sha2-256-etm@openssh.com,hmac-sha2-512
GSSAPIKexAlgorithms gss-group14-sha256-,gss-group16-sha512-
KexAlgorithms curve25519-sha256,ecdh-sha2-nistp256
PubkeyAcceptedAlgorithms ssh-ed25519,rsa-sha2-512
HostbasedAcceptedAlgorithms ssh-ed25519,rsa-sha2-512
CASignatureAlgorithms ssh-ed25519,rsa-sha2-512
RequiredRSASize 2048
"),
            ),
        ],
    ),
];

fn install(root: &Path, files: Files) {
    let whole = |text: &str| text.replace("{}", root.to_str().unwrap());
    for (name, content) in files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        match content {
            Ok(text) => {
                fs::write(&path, whole(text)).unwrap();
                mode(&path, 0o644);
            }
            Err(target) => symlink(whole(target), &path).unwrap(),
        }
    }
}

/// What ssh makes of the same files, for the settings that say where a host leads.
fn asked(p: &Profile, name: &str) -> HashMap<String, String> {
    // It reads no system file of its own beside one that is given to it. Only some builds know
    // the first of these, and only newer ones the second.
    let all = p.home.join("all");
    let text = format!(
        "IgnoreUnknown GSSAPIKexAlgorithms,RequiredRSASize\nInclude {}\nMatch all\nInclude {}\n",
        p.ssh.join("config").display(),
        p.system.join("ssh_config").display()
    );
    fs::write(&all, text).unwrap();
    let ssh = Command::new("/usr/bin/ssh")
        .args(["-G", "-F"])
        .args([&all, Path::new(name)])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&ssh.stderr);
    assert!(ssh.status.success(), "{error}");
    let text = String::from_utf8(ssh.stdout).unwrap();
    let pairs = text.lines().filter_map(|line| line.split_once(' '));
    pairs.map(|(k, v)| (k.into(), v.into())).collect()
}

#[test]
fn hosts_open_directly_with_what_distributions_set_for_all_of_them() {
    for (system, files) in SYSTEMS {
        println!("{system}");
        let p = jump::profile();
        install(&p.home, files);
        for (name, via) in [("app", Some("gw")), ("gw", None)] {
            let ssh = asked(&p, name);
            let host = p.directory();
            let host = host.groups.iter().flat_map(|g| &g.1);
            let host = host.into_iter().find(|h| h.names[0] == name).unwrap();
            let place = &host.target.place;
            assert_eq!(ssh["hostname"], place.address);
            assert_eq!(ssh["port"], place.port.to_string());
            assert_eq!(ssh["user"], place.username);
            assert_eq!(ssh.get("proxyjump").map(String::as_str), via);
            assert_eq!(ssh["gssapiauthentication"], "yes");
        }
        jump::run(p.writable(), async |d| {
            let list = d.catalog.list().await.unwrap();
            assert!(list.get("configError").is_none(), "{list}");
            assert_eq!(list["missingIncludes"], 0);
            let cards = list["config"].as_array().unwrap();
            let names: Vec<_> = cards.iter().map(|c| c["name"].as_str().unwrap()).collect();
            assert_eq!(names, ["app", "gw"]);
            for card in cards {
                assert_eq!(card["mode"], "native", "{card}");
                assert_eq!(card["unused"], json!([]), "{card}");
            }
            let both = [true, false];
            let host = jump::resolve(d, "app").await;
            let (login, seen) = jump::connect(d, host, 1, [1, 2], jump::UNKNOWN, || {}).await;
            assert_eq!((&seen.asked[..], &seen.reached[..]), (&both[..], &both[..]));
            assert!(!login.invalidated());
        });
        // What the user sets is another matter.
        let own = "GSSAPIAuthentication yes\n Ciphers aes256-ctr";
        fs::write(p.ssh.join("config"), jump::text("", own)).unwrap();
        jump::run(p.writable(), async |d| {
            let card = jump::card(d, "gw").await;
            assert_eq!(card["mode"], "local");
            assert_eq!(card["reason"], "GSSAPIAuthentication");
            assert_eq!(card["unused"], json!(["Ciphers"]));
        });
    }
}
