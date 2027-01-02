// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{fs, os::unix::fs::symlink};

impl Probe {
    fn backup_event(&self) -> Value {
        let mut buf = vec![0; 32768];
        let mut n = 0;
        loop {
            match self.host.poll(&mut buf, &mut n) {
                OK => return serde_json::from_slice(&buf[..n]).unwrap(),
                MORE => buf.resize(n, 0),
                EMPTY => self.rx.recv_timeout(Duration::from_secs(60)).unwrap(),
                _ => panic!("poll"),
            }
        }
    }
    fn backup(&mut self, action: &str, mut args: Value) -> Value {
        args["op"] = "backup".into();
        args["action"] = action.into();
        args["zh"] = true.into();
        let id = self.send(args);
        let mut phases = vec![];
        loop {
            let mut e = self.backup_event();
            if e["event"] == "backupRefresh" {
                assert_eq!(e["value"]["command"], id);
                phases.push(e["value"]["phase"].take());
            }
            if e["id"] == id {
                if action == "apply" {
                    assert_eq!(phases, vec![json!("before"), json!("after")]);
                }
                assert_eq!(e["status"], "ok", "{action}");
                return e["data"].take();
            }
        }
    }
}

#[test]
fn backup_replacement_preserves_unconfirmed_targets_and_requires_a_current_preview() {
    let mut p = Probe::with_settings("backup", || Some(temporary()), true);
    let path = p.home.join("file.mokesync");
    let set = |p: &mut Probe, theme: &str| {
        assert_eq!(
            p.call(json!({"op":"set","patch":{"theme":theme}}))["status"],
            "ok"
        )
    };
    let get = |p: &mut Probe| p.call(json!({"op":"settings"}))["data"]["theme"].take();
    assert_eq!(p.backup("status", json!({}))["connected"], false);
    assert_eq!(
        p.backup("export", json!({"passphrase":"中文短密码"}))["error"],
        "SHORT"
    );
    set(&mut p, "dark");
    let pass = "每一字都算一个字符";
    let out = p.backup("export", json!({"passphrase":pass}));
    assert!(
        out["name"]
            .as_str()
            .is_some_and(|s| s.ends_with(".mokesync")),
        "{out}"
    );
    let token = &out["token"];
    fs::write(&path, b"original").unwrap();
    assert_eq!(
        p.backup("save", json!({"path":path,"token":token,"replace":false}))["error"],
        "SAVE"
    );
    assert_eq!(fs::read(&path).unwrap(), b"original");
    let alias = p.home.join("link");
    symlink(&path, &alias).unwrap();
    assert_eq!(
        p.backup("save", json!({"path":alias,"token":token,"replace":true}))["error"],
        "SAVE"
    );
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(
        p.backup("save", json!({"path":path,"token":token,"replace":true})),
        json!({})
    );
    assert!(fs::read(&path).unwrap().starts_with(b"MOKESYNC"));
    p.backup("close", json!({"token":token}));
    let locked = p.backup("open", json!({"path":alias}));
    assert_eq!(locked["error"], "PASSWORD_REQUIRED", "{locked}");
    let token = &locked["token"];
    let wrong = p.backup("unlock", json!({"token":token,"passphrase":"wrong"}));
    assert_eq!(wrong["error"], "WRONG_PASSWORD");
    let opened = p.backup("unlock", json!({"token":token,"passphrase":pass}));
    assert!(opened["file"].is_u64(), "{opened}");
    let args = json!({"file":opened["file"],"categories":["settings"],"replace":false});
    set(&mut p, "light");
    let plan = p.backup("preview", args.clone());
    assert_eq!(plan["canApply"], true, "{plan}");
    set(&mut p, "system");
    let apply = |p: &mut Probe, plan: &Value| {
        p.backup("apply", json!({"preview":plan["preview"],"confirmed":true}))
    };
    let stale = apply(&mut p, &plan);
    assert_eq!(stale["outcome"], "failed", "{stale}");
    assert_eq!(stale["retry"], true);
    assert_eq!(get(&mut p), "system");
    let latest = p.backup("preview", args);
    assert_eq!(apply(&mut p, &plan)["error"], "STALE");
    assert_eq!(apply(&mut p, &latest)["outcome"], "full");
    assert_eq!(get(&mut p), "dark");
    assert_eq!(p.backup("close", json!({"token":token})), json!({}));
    p.quit();
}

#[test]
fn backup_rejects_unknown_damaged_newer_and_oversize_inputs() {
    let mut p = Probe::with_settings("bad-backup", || Some(temporary()), true);
    let path = p.home.join("unrecognized");
    let fifo = p.home.join("pipe");
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: this new leaf is in the isolated profile.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let link = p.home.join("indirect");
    symlink("pipe", &link).unwrap();
    for special in [link, fifo, PathBuf::from("/dev/null"), p.home.clone()] {
        assert_eq!(p.backup("open", json!({"path":special}))["error"], "READ");
    }
    for (content, code) in [
        (b"text".as_slice(), "NOT_BACKUP"),
        (b"MOKESYNC", "CORRUPT"),
        (b"MOKESYNC\x02", "NEWER_FORMAT"),
    ] {
        fs::write(&path, content).unwrap();
        let reply = p.backup("open", json!({"path":path}));
        assert_eq!(reply["error"], code, "{reply}");
        p.backup("close", json!({"token":reply["token"]}));
    }
    fs::File::create(&path)
        .unwrap()
        .set_len(32 * 1024 * 1024 + 1)
        .unwrap();
    assert_eq!(p.backup("open", json!({"path":path}))["error"], "TOO_LARGE");
    p.quit();
}

#[test]
fn backup_dav_replies_are_single_use_and_cancellation_retires_the_transport() {
    let mut p = Probe::with_settings("dav", || Some(temporary()), true);
    let setup = json!({"op":"backup","action":"configure","url":"https://example.invalid/","directory":"test","username":"name","password":"secret","passphrase":"very secret"});
    for stop in [true, false] {
        let id = p.send(setup.clone());
        let mut interrupted = false;
        let mut number = None;
        loop {
            let e = p.backup_event();
            assert!(!e.to_string().contains("secret"));
            assert!(!e.to_string().contains("Authorization"));
            if e["event"] == "backupHttp" {
                let n = e["value"]["request"].as_u64().unwrap();
                number = Some(n);
                let meta = p.host.backup_bytes(n, 0).unwrap();
                let req: Value = serde_json::from_slice(&meta).unwrap();
                assert!(req["headers"]["Authorization"].is_string());
                if req["method"] == "MKCOL" {
                    assert!(p.host.backup_bytes(n, 1).unwrap().is_empty());
                    if stop {
                        assert_eq!(p.host.cancel(id), OK);
                    } else {
                        assert_eq!(p.host.backup_reply(n, br#"{"status":201}"#, &[]), OK);
                    }
                } else {
                    assert_eq!(req["method"], "PROPFIND");
                    assert!(!p.host.backup_bytes(n, 1).unwrap().is_empty());
                    assert_eq!(
                        p.host.backup_reply(
                            n,
                            br#"{"status":207}"#,
                            b"<multistatus xmlns='DAV:'/>"
                        ),
                        OK
                    );
                }
            }
            if e["event"] == "backupHttpCancel" {
                assert_eq!(e["value"]["request"].as_u64(), number);
                interrupted = true;
            }
            if e["id"] == id {
                assert_eq!(e["status"], if stop { "cancelled" } else { "ok" }, "{e}");
                if !stop {
                    assert_eq!(e["data"], json!({}));
                }
                break;
            }
        }
        let n = number.unwrap();
        while stop && !interrupted {
            let e = p.backup_event();
            interrupted = e["event"] == "backupHttpCancel" && e["value"]["request"] == n;
        }
        assert!(p.host.backup_bytes(n, 0).is_none());
        assert_eq!(p.host.backup_reply(n, br#"{"status":201}"#, &[]), INVALID);
        let status = p.backup("status", json!({}));
        assert_eq!(status["connected"], !stop, "{status}");
        assert!(!status.to_string().contains("secret"));
    }
    assert_eq!(p.backup("clear", json!({"confirmed":true})), json!({}));
    assert_eq!(p.backup("status", json!({}))["connected"], false);
    p.quit();
}

// The reference digests cover every field of the example records, including
// credentials. Last use and session bindings reset. The kernel trims PEM
// line endings and supplies the default control URL and empty optional
// fields for proxies. No private key text is needed in the reference.
#[test]
fn backup_from_android_restores_the_portable_records_in_both_modes() {
    let _binding = crate::network::TEST_BINDING.lock().unwrap();
    use moke_kernel::store::{Block, StoreReply};
    use sha2::{Digest, Sha256};
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let expected: Value =
        serde_json::from_slice(&fs::read(fixtures.join("android-v1.json")).unwrap()).unwrap();
    let digest = |v: &Value| format!("{:x}", Sha256::digest(serde_json::to_vec(v).unwrap()));
    for replace in [false, true] {
        let saved = Arc::new(Mutex::new(HashMap::new()));
        let copy = saved.clone();
        let mut p = Probe::with_settings(
            "android-backup",
            move || {
                let mut disk = temporary();
                let copy = copy.clone();
                Some(Box::new(move |call, claim| {
                    let result = disk(call.clone(), claim);
                    if let StoreCall::Write {
                        name,
                        bytes: Some(bytes),
                        ..
                    } = call
                        && matches!(result, StoreReply::Durable { .. })
                    {
                        let v: Value = serde_json::from_slice(bytes.as_ref()).unwrap();
                        copy.lock().unwrap().insert(name, v);
                    }
                    result
                }))
            },
            true,
        );
        let local=p.call(json!({"op":"saveHost","name":"local","user":"test","address":"example.invalid","port":22}));
        assert_eq!(local["status"], "ok");
        let pref = p.call(json!({"op":"set","patch":{"font":29,"copyOnSelect":true}}));
        assert_eq!(pref["status"], "ok");
        let locked = p.backup("open", json!({"path":fixtures.join("android-v1.mokesync")}));
        assert_eq!(locked["error"], "PASSWORD_REQUIRED");
        let token = &locked["token"];
        let open = p.backup(
            "unlock",
            json!({"token":token,"passphrase":"fixture-backup"}),
        );
        assert!(
            open["title"]
                .as_str()
                .is_some_and(|s| s.contains("Android") && s.contains("0.3.1")),
            "{open}"
        );
        for (key, n) in [
            ("hosts", 30),
            ("networks", 2),
            ("keys", 2),
            ("fingerprints", 2),
        ] {
            assert_eq!(open["counts"][key], n, "{key}");
        }
        let auto = p.backup(
            "preview",
            json!({"file":open["file"],"categories":["hosts"],"auto":true}),
        );
        assert_eq!(auto["categories"], json!(["hosts", "keys", "networks"]));
        let plan = p.backup(
            "preview",
            json!({"file":open["file"],"categories":crate::backup::KEYS,"replace":replace}),
        );
        assert_eq!(plan["canApply"], true, "{plan}");
        assert_eq!(plan["dangerous"], replace);
        let lines = plan["lines"].as_array().unwrap();
        for (label, n) in [("主机", 30), ("网络", 2), ("密钥", 2), ("主机指纹", 2)] {
            let removed = usize::from(replace && label == "主机");
            assert!(lines.contains(&json!(format!(
                "{label}：新增 {n} · 更新 0 · 移除 {removed}"
            ))));
        }
        assert_eq!(
            plan["confirmMessage"].as_str().unwrap().contains("local"),
            replace
        );
        let result = p.backup("apply", json!({"preview":plan["preview"],"confirmed":true}));
        assert_eq!(result["outcome"], "full", "{result}");
        assert_eq!(p.backup("close", json!({"token":token})), json!({}));
        let prefs = &p.call(json!({"op":"settings"}))["data"];
        for (k, v) in [
            ("theme", json!("dark")),
            ("schemeDark", json!("tokyo_night")),
            ("schemeLight", json!("solarized_light")),
            ("highContrast", json!(true)),
            ("tmuxScroll", json!(false)),
            ("confirmClose", json!(false)),
            ("previewUpdates", json!(false)),
            ("font", json!(29)),
            ("copyOnSelect", json!(true)),
        ] {
            assert_eq!(prefs[k], v, "{k}");
        }
        let stored = fs::read_to_string(p.home.join("settings/settings.json")).unwrap();
        for phone in [
            "extra_keys",
            "font_size_sp",
            "remote_close",
            "files_sort",
            "files_show_hidden",
            "scheme_follows_theme",
            "keyboard_mode",
            "dynamic_color",
            "user_fonts",
            "download_tree",
            "language",
            "user_1",
            "user_2",
        ] {
            assert!(!stored.contains(phone), "{phone}");
        }
        let blocks = saved.lock().unwrap();
        assert!(!blocks.contains_key(&Block::Sync));
        let layout = &blocks[&Block::Layout];
        assert_eq!(layout["groupOrder"], json!(["直连", "协议", "代理"]));
        assert_eq!(layout["collapsedGroups"] == json!(["代理"]), replace);
        let mut actual = json!({});
        for (block, n) in [
            (Block::Hosts, 30 + usize::from(!replace)),
            (Block::Networks, 2),
            (Block::Keys, 2),
        ] {
            let rows = blocks[&block].as_array().unwrap();
            assert_eq!(rows.len(), n);
            for row in rows {
                if row["label"] == "local" {
                    assert!(!replace);
                    continue;
                }
                let key = row["id"].as_str().unwrap();
                actual[key] = digest(row).into();
            }
        }
        actual["trust"] = digest(&blocks[&Block::Trust]).into();
        drop(blocks);
        assert_eq!(actual, expected);
        p.quit();
    }
}

#[test]
fn backup_unreadable_webdav_settings_can_be_removed_or_entered_again() {
    use crate::unix::storage::Storage;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    for remove in [true, false] {
        let home = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        let dir = home.join("profile");
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("sync.bin");
        let bad = b"damaged storage";
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        fs::write(&path, bad).unwrap();
        let store_dir = dir.clone();
        let mut p = Probe::with_settings(
            "damaged",
            move || {
                Some(
                    Storage::open_directory(&store_dir, zeroize::Zeroizing::new([9; 32]))
                        .unwrap()
                        .into_store(),
                )
            },
            true,
        );
        let status = p.backup("status", json!({}));
        assert_eq!(status["unreadable"], true);
        assert_eq!(fs::read(&path).unwrap(), bad);
        if remove {
            assert_eq!(p.backup("clear", json!({"confirmed":true})), json!({}));
        } else {
            let id=p.send(json!({"op":"backup","action":"configure","url":"https://example.invalid/","directory":"folder","username":"name","password":"example","passphrase":"test fixture"}));
            loop {
                let e = p.backup_event();
                if e["event"] == "backupHttp" {
                    let n = e["value"]["request"].as_u64().unwrap();
                    let bytes = p.host.backup_bytes(n, 1).unwrap();
                    if bytes.is_empty() {
                        assert_eq!(p.host.backup_reply(n, br#"{"status":405}"#, &[]), OK);
                    } else {
                        assert_eq!(
                            p.host.backup_reply(
                                n,
                                br#"{"status":207}"#,
                                b"<multistatus xmlns='DAV:'/>"
                            ),
                            OK
                        );
                    }
                }
                if e["id"] == id {
                    assert_eq!(e["data"], json!({}));
                    break;
                }
            }
        }
        assert_eq!(fs::read(dir.join("sync.bin.old")).unwrap(), bad);
        let status = p.backup("status", json!({}));
        assert_eq!(status["connected"], !remove);
        assert_eq!(status["unreadable"], false);
        p.quit();
        fs::remove_dir_all(&home).unwrap();
    }
}
