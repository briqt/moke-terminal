// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::local_shell::{ShellId, Target};
use moke_kernel::store::{Block, StoreCall, StoreReply::*};
use serde_json::json;
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

struct Root(PathBuf);
impl Root {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moke-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn open(&self) -> Storage {
        Storage::at(self.0.clone()).unwrap()
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn interrupted_write_never_replaces_settings() {
    let root = Root::new("interrupted");
    let store = root.open();
    let original = store
        .update(|s| s.shells.default = Target::Local(ShellId::Cmd))
        .unwrap()
        .settings;
    let temp = root.0.join(temporary().unwrap());
    let foreign = root.0.join(".moke-write-not-ours.tmp");
    fs::write(&foreign, []).unwrap();
    fs::write(&temp, b"{\"shells\":").unwrap();
    let reopened = root.open();
    assert_eq!(reopened.load().unwrap().settings, original);
    let after = reopened
        .update(|s| s.terminal.new_tab_at_home = true)
        .unwrap();
    assert_eq!(after.settings.shells, original.shells);
    assert!(!temp.exists() && foreign.exists());
}

#[test]
fn corrupt_settings_are_preserved_before_reset() {
    let root = Root::new("corrupt");
    let store = root.open();
    for bad in ["{", r#"{"shells": "#] {
        fs::write(root.0.join(SETTINGS), bad).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.settings, Settings::default());
        assert_eq!(fs::read_to_string(loaded.recovered.unwrap()).unwrap(), bad);
    }
    assert_eq!(
        fs::read_to_string(root.0.join("settings.json.bad-1")).unwrap(),
        "{"
    );
    assert!(store.load().unwrap().recovered.is_none());
}

#[test]
fn older_writer_keeps_unrecognized_fields_including_shell_entries() {
    let root = Root::new("future");
    let store = root.open();
    let doc = json!({"later":[1,2],"terminal":{"later":false},"appearance":{"custom":{"font":12}},
        "shells":{"later":1,"known":[{"id":"cmd","later":2}],"manual":[{"id":"x","name":"custom","program":"tool","icon":"T","later":3}]}});
    fs::write(root.0.join(SETTINGS), doc.to_string()).unwrap();
    let saved = store
        .update(|s| {
            s.shells.known[0].rename = Some("new".into());
            s.terminal.confirm_close = false;
        })
        .unwrap();
    assert!(saved.recovered.is_none());
    let new: Value = serde_json::from_slice(&fs::read(root.0.join(SETTINGS)).unwrap()).unwrap();
    for ptr in [
        "/later",
        "/terminal/later",
        "/appearance",
        "/shells/later",
        "/shells/known/0/later",
        "/shells/manual/0/later",
    ] {
        assert_eq!(new.pointer(ptr), doc.pointer(ptr));
    }
}

#[test]
fn independent_processes_edit_the_latest_document() {
    const CHILD: &str = "MOKE_TEST_SETTINGS_WRITER";
    if let Some(path) = std::env::var_os(CHILD) {
        let store = Storage::at(path.into()).unwrap();
        let lock = File::open(store.root.join("store.lock")).unwrap();
        assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
        println!("writer-ready");
        let saved = store.update(|s| s.terminal.confirm_close = false).unwrap();
        assert!(saved.settings.terminal.new_tab_at_home);
        return;
    }
    let root = Root::new("concurrent");
    let store = root.open();
    let mut child = None;
    let saved = store
        .update(|s| {
            let mut writer = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "windows::storage::tests::independent_processes_edit_the_latest_document",
                    "--nocapture",
                ])
                .env(CHILD, &root.0)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let stdout = writer.stdout.take().unwrap();
            let (send, recv) = mpsc::channel();
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if line.contains("writer-ready") {
                        let _ = send.send(());
                    }
                }
            });
            if recv.recv_timeout(Duration::from_secs(10)).is_err() {
                let _ = writer.kill();
                panic!("writer did not see parent's lock");
            }
            child = Some(writer);
            s.terminal.new_tab_at_home = true;
        })
        .unwrap();
    assert!(saved.settings.terminal.confirm_close);
    let mut child = child.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(exit) = child.try_wait().unwrap() {
            assert!(exit.success());
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("writer did not exit");
        }
        std::thread::yield_now();
    }
    let after = store.load().unwrap().settings.terminal;
    assert!(after.new_tab_at_home && !after.confirm_close);
}

#[test]
fn kernel_replies_are_conditional_sealed_and_bound_to_each_block() {
    let root = Root::new("protected");
    let store = root.open();
    let other = root.open();
    let read = |name| StoreCall::Read { name, round: 1 };
    let write = |name, commit, expected| StoreCall::Write {
        name,
        commit,
        round: 1,
        expected,
        bytes: Some(b"private document".to_vec().into()),
        waiter: None,
    };
    let resolve = |commit| StoreCall::Resolve {
        name: Block::Hosts,
        round: 1,
        commit,
    };
    let never = |_| panic!("unexpected fingerprint claim");
    for (i, (block, file)) in [
        (Block::Hosts, "hosts.bin"),
        (Block::Keys, "keys.bin"),
        (Block::Networks, "networks.bin"),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(matches!(
            store.answer(read(block), never).reply,
            Missing { version: 0 }
        ));
        let commit = i as u64 + 1;
        let Durable { version } = store.answer(write(block, commit, 0), never).reply else {
            panic!("write failed");
        };
        let cipher = fs::read(root.0.join(file)).unwrap();
        assert!(!cipher.windows(16).any(|w| w == b"private document"));
        assert!(
            matches!(other.answer(read(block),never).reply,Present{version:v,bytes} if v==version && bytes.as_ref()==b"private document")
        );
        assert!(matches!(
            other.answer(write(block, commit, 0), never).reply,
            Conflict
        ));
    }
    assert!(matches!(
        store.answer(resolve(1), never).reply,
        Durable { .. }
    ));
    assert!(matches!(store.answer(resolve(5), never).reply, NotApplied));
    assert!(matches!(
        store.answer(write(Block::Hosts, 5, 0), never).reply,
        Refused
    ));
    fs::copy(root.0.join("keys.bin"), root.0.join("hosts.bin")).unwrap();
    assert!(matches!(
        store.answer(read(Block::Hosts), never).reply,
        Unreadable
    ));
    assert!(matches!(
        store.answer(write(Block::Hosts, 6, 0), never).reply,
        Unreadable
    ));
    let mut trust = write(Block::Trust, 7, 0);
    if let StoreCall::Write { waiter, .. } = &mut trust {
        *waiter = Some(42);
    }
    assert!(matches!(
        store
            .answer(trust, |serial| {
                assert_eq!(serial, 42);
                false
            })
            .reply,
        Refused
    ));
    assert!(matches!(
        store.answer(read(Block::Trust), never).reply,
        Missing { .. }
    ));
    assert!(matches!(
        store.answer(StoreCall::Seal { round: 1 }, never).reply,
        Sealed
    ));
    assert!(matches!(
        store.answer(read(Block::Keys), never).reply,
        Refused
    ));
}

#[test]
fn a_link_to_an_unrelated_file_is_never_accepted_as_settings() {
    let root = Root::new("link");
    let store = root.open();
    let outside = root.0.join("unrelated");
    fs::write(&outside, b"{}").unwrap();
    fs::hard_link(&outside, root.0.join(SETTINGS)).unwrap();
    assert!(store.update(|_| panic!("unexpected edit")).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"{}");
}

#[test]
fn bom_and_partly_invalid_settings_survive_an_unrelated_edit() {
    let root = Root::new("partial");
    let store = root.open();
    let source = json!({"terminal":{"confirmClose":false,"newTabAtHome":55},
        "shells":{"default":{"future":{"a":1}},"known":[{"id":"next"},{"id":"cmd"}],
        "manual":[false,{"id":"a","name":"kept","program":"test","icon":"m"}]}});
    fs::write(root.0.join(SETTINGS), format!("\u{feff}{source}")).unwrap();
    let saved = store
        .update(|s| {
            s.appearance.insert("font".into(), json!(15));
        })
        .unwrap();
    assert!(saved.recovered.is_none());
    assert!(!saved.settings.terminal.confirm_close);
    assert_eq!(saved.settings.shells.manual[0].name, "kept");
    let result: Value = serde_json::from_slice(&fs::read(root.0.join(SETTINGS)).unwrap()).unwrap();
    for ptr in [
        "/shells/default",
        "/shells/known",
        "/shells/manual/0",
        "/terminal/newTabAtHome",
    ] {
        assert_eq!(result.pointer(ptr), source.pointer(ptr));
    }
    for valid in [
        r#"{"shells":{"manual":123},"appearance":{"x":1}}"#,
        "null",
        "[]",
    ] {
        fs::write(root.0.join(SETTINGS), valid).unwrap();
        assert!(store.load().unwrap().recovered.is_none());
        assert_eq!(fs::read_to_string(root.0.join(SETTINGS)).unwrap(), valid);
    }
}

#[test]
fn merging_a_finished_probe_uses_the_latest_preferences() {
    let root = Root::new("scan-edit");
    let store = root.open();
    let other = root.open();
    let observation = super::super::probe(&store.load().unwrap().settings.shells).unwrap();
    let _ = other
        .update(|s| {
            s.shells.default = Target::Local(ShellId::Cmd);
            s.shells.known.push(crate::local_shell::Known {
                id: ShellId::Cmd,
                hidden: None,
                rename: Some("new".into()),
                extra: Default::default(),
            });
            s.shells.manual.push(crate::local_shell::Manual {
                id: "1".into(),
                program: "cmd".into(),
                name: "manual".into(),
                icon: "x".into(),
                arguments: "/d".into(),
                directory: None,
                hidden: false,
                extra: Default::default(),
            });
        })
        .unwrap();
    let (saved, catalog) = store.edit(|s, _| observation.merge(&mut s.shells)).unwrap();
    assert_eq!(saved.settings.shells.default, Target::Local(ShellId::Cmd));
    assert_eq!(
        catalog.available(&ShellId::Cmd).unwrap().name.as_deref(),
        Some("new")
    );
    assert_eq!(saved.settings.shells.manual[0].name, "manual");
    let (_, next) = other.refresh_shells().unwrap();
    assert_eq!(
        next.available(&ShellId::Manual("1".into()))
            .unwrap()
            .raw_arguments
            .as_deref(),
        Some("/d")
    );
}

#[test]
fn a_busy_name_retries_one_fingerprint_claim() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = Root::new("trust-race");
    let store = root.open();
    let write = |commit, expected, waiter| StoreCall::Write {
        name: Block::Trust,
        round: 1,
        commit,
        expected,
        bytes: Some(vec![1].into()),
        waiter,
    };
    let Durable { version } = store.answer(write(1, 0, None), |_| false).reply else {
        panic!()
    };
    let busy = fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(root.0.join("trust.bin"))
        .unwrap();
    // The first replacement exhausts its retries with the old file intact.
    let failed = store.answer(write(2, version, Some(11)), |serial| serial == 11);
    assert!(matches!(failed.reply, TrustRolledBack));
    private::ON_RETRY.set(Some(Box::new(move || drop(busy))));
    let mut claims = 0;
    let answer = store.answer(write(3, version, Some(12)), |serial| {
        claims += 1;
        let tmp = fs::read_dir(&root.0)
            .unwrap()
            .flatten()
            .find(|e| temporary_name(&e.file_name().to_string_lossy()))
            .unwrap();
        assert_eq!(
            private::access(&File::open(tmp.path()).unwrap()),
            DirectoryAccess::Private
        );
        serial == 12
    });
    assert!(matches!(answer.reply, Durable { .. }));
    assert_eq!(claims, 1);
    assert!(private::ON_RETRY.take().is_none());
}

#[test]
fn read_only_directory_and_blocks_are_readable_without_changing_permissions() {
    let root = Root::new("readonly");
    let store = root.open();
    let _ = store.update(|s| s.terminal.confirm_close = false).unwrap();
    let written = store.answer(
        StoreCall::Write {
            name: Block::Keys,
            round: 1,
            commit: 1,
            expected: 0,
            bytes: Some(vec![7].into()),
            waiter: None,
        },
        |_| false,
    );
    assert!(matches!(written.reply, Durable { .. }));
    drop(store);
    fs::remove_file(root.0.join("store.lock")).unwrap();
    let _settings_acl = private::ReadOnly::apply(&root.0.join(SETTINGS));
    let _keys_acl = private::ReadOnly::apply(&root.0.join("keys.bin"));
    let acl = private::ReadOnly::apply(&root.0);
    let store = root.open();
    let loaded = store.load().unwrap();
    assert_eq!(loaded.access, DirectoryAccess::TooBroad);
    assert!(!loaded.settings.terminal.confirm_close);
    let answer = store.answer(
        StoreCall::Read {
            name: Block::Keys,
            round: 1,
        },
        |_| false,
    );
    assert_eq!(answer.access, DirectoryAccess::TooBroad);
    assert!(matches!(answer.reply,Present{bytes,..} if bytes.as_ref()==[7]));
    assert!(store.update(|_| {}).is_err());
    assert!(!root.0.join("store.lock").exists());
    for name in [SETTINGS, "keys.bin"] {
        assert_eq!(
            private::access(&File::open(root.0.join(name)).unwrap()),
            DirectoryAccess::TooBroad
        );
    }
    drop(store);
    drop(acl);
}

#[test]
fn settings_survive_a_second_process_repeatedly_denying_delete_sharing() {
    use std::os::windows::fs::OpenOptionsExt;
    const CHILD: &str = "MOKE_TEST_BUSY_READER";
    const TIMES: usize = 16;
    let timeout = Duration::from_secs(10);
    if let Some(path) = std::env::var_os(CHILD) {
        let (send, recv) = mpsc::channel();
        std::thread::spawn(move || {
            for byte in io::stdin().lock().bytes().map_while(Result::ok) {
                if send.send(byte).is_err() {
                    break;
                }
            }
        });
        for i in 0..TIMES {
            assert_eq!(recv.recv_timeout(timeout).unwrap(), b'o');
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(3)
                .open(&path)
                .unwrap();
            let doc: Value = serde_json::from_reader(&file).unwrap();
            assert_eq!(doc["counter"], i);
            println!("reader-holding");
            assert_eq!(recv.recv_timeout(timeout).unwrap(), b'r');
            drop(file);
        }
        return;
    }
    let root = Root::new("reader");
    let store = root.open();
    let _ = store
        .update(|s| {
            s.extra.insert("counter".into(), json!(0));
        })
        .unwrap();
    let mut child=Command::new(std::env::current_exe().unwrap()).args([
        "--exact","windows::storage::tests::settings_survive_a_second_process_repeatedly_denying_delete_sharing","--nocapture"
    ]).env(CHILD,root.0.join(SETTINGS)).stdout(Stdio::piped()).stdin(Stdio::piped()).spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (send, recv) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line.contains("reader-holding") && send.send(()).is_err() {
                break;
            }
        }
    });
    let input = std::rc::Rc::new(std::cell::RefCell::new(child.stdin.take().unwrap()));
    for i in 1..=TIMES {
        input.borrow_mut().write_all(b"o").unwrap();
        recv.recv_timeout(timeout).unwrap();
        let release = input.clone();
        private::ON_RETRY.set(Some(Box::new(move || {
            release.borrow_mut().write_all(b"r").unwrap()
        })));
        let _ = store
            .update(|s| {
                s.extra.insert("counter".into(), json!(i));
            })
            .unwrap();
        assert!(private::ON_RETRY.take().is_none());
    }
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(exit) = child.try_wait().unwrap() {
            assert!(exit.success());
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("reader did not exit");
        }
        std::thread::yield_now();
    }
    assert_eq!(store.load().unwrap().settings.extra["counter"], TIMES);
}

#[test]
fn a_concurrent_host_binding_and_key_removal_cannot_both_commit() {
    for (first, second) in [(Block::Hosts, Block::Keys), (Block::Keys, Block::Hosts)] {
        let root = Root::new("binding");
        let a = root.open();
        let b = root.open();
        for store in [&a, &b] {
            for name in [Block::Keys, Block::Hosts] {
                assert!(matches!(
                    store
                        .answer(StoreCall::Read { name, round: 1 }, |_| false)
                        .reply,
                    Missing { version: 0 }
                ));
            }
        }
        let write = |name| StoreCall::Write {
            name,
            round: 1,
            commit: 1,
            expected: 0,
            bytes: Some(b"[]".to_vec().into()),
            waiter: None,
        };
        assert!(matches!(
            a.answer(write(first), |_| false).reply,
            Durable { .. }
        ));
        assert!(matches!(b.answer(write(second), |_| false).reply, Conflict));
    }
}

#[test]
#[ignore = "requires permission to create Windows symbolic links"]
fn storage_rejects_file_and_directory_symlinks() {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let root = Root::new("symlinks");
    let target = root.0.join("target");
    fs::create_dir(&target).unwrap();
    let original = target.join(SETTINGS);
    fs::write(&original, b"{}").unwrap();

    let file = root.0.join(SETTINGS);
    symlink_file(&original, &file).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"{}");
    assert_eq!(
        private::read(&file).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );

    let directory = root.0.join("directory");
    symlink_dir(&target, &directory).unwrap();
    assert_eq!(fs::read(directory.join(SETTINGS)).unwrap(), b"{}");
    assert_eq!(
        private::directory(&directory).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(original).unwrap(), b"{}");
}

#[test]
fn storage_rejects_a_directory_junction() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};

    let root = Root::new("junction");
    let target = root.0.join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join(SETTINGS), b"{}").unwrap();
    // A junction carries IO_REPARSE_TAG_MOUNT_POINT and needs no volume mount.
    // Use fixed relative names so the command never parses the temporary path.
    let system = super::super::discover::system_directory().unwrap();
    let mut cmd = Command::new(system.join("cmd.exe"))
        .args(["/d", "/c", "mklink", "/j", "entry", "target"])
        .current_dir(&root.0)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    // SAFETY: the child owns the process handle throughout this bounded wait.
    if unsafe { WaitForSingleObject(cmd.as_raw_handle(), 5000) } != WAIT_OBJECT_0 {
        let _ = cmd.kill();
        panic!("junction creation did not finish");
    }
    assert!(cmd.try_wait().unwrap().unwrap().success());
    let entry = root.0.join("entry");
    assert_eq!(fs::read(entry.join(SETTINGS)).unwrap(), b"{}");
    assert_eq!(
        private::directory(&entry).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    fs::remove_dir(entry).unwrap();
    assert_eq!(fs::read(target.join(SETTINGS)).unwrap(), b"{}");
}
