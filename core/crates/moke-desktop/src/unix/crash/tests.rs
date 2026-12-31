// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

const BUILD: Build = Build {
    version: [0, 3, 1, 5],
    version_code: 73,
    os: [12, 4, 1],
    arch: Architecture::Arm64,
    debug: true,
};
const CHILD: &str = "MOKE_TEST_CRASH_CHILD";
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(crate::new_id().unwrap());
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    fn open(&self) -> Journal {
        Journal::open_directory(&self.0.join("reports")).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn child(kind: &str) {
    let home = std::env::current_dir().unwrap();
    assert_eq!(
        home.file_name(),
        std::env::var_os("MOKE_TEST_DIRECTORY").as_deref()
    );
    // SAFETY: these changes apply only to the disposable child process.
    unsafe {
        let zero = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(libc::setrlimit(libc::RLIMIT_CORE, &zero), 0);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let journal = Journal::open_directory(&home.join("reports")).unwrap();
    journal.install(BUILD).unwrap();
    // SAFETY: query, without changing the process's ignored signal.
    unsafe {
        let mut sa = std::mem::MaybeUninit::uninit();
        assert_eq!(
            libc::sigaction(libc::SIGPIPE, std::ptr::null(), sa.as_mut_ptr()),
            0
        );
        assert_eq!(sa.assume_init().sa_sigaction, libc::SIG_IGN);
    }
    assert_eq!(
        journal.install(BUILD).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    drop(journal);
    if kind == "panic" {
        let _ = std::panic::catch_unwind(|| panic!("sensitive test payload"));
        return;
    }
    if kind == "pty" {
        let program = moke_pty::Program {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "kill -s PIPE $$".into()],
            clear_environment: true,
            ..Default::default()
        };
        let (control, _output, _input) =
            moke_pty::spawn(&program, moke_pty::Size { cols: 80, rows: 24 }).unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                assert_eq!(
                    tokio::time::timeout(Duration::from_secs(6), control.exited())
                        .await
                        .unwrap(),
                    128 + libc::SIGPIPE as u32
                );
            });
        return;
    }
    let kind = if let Some(signal) = kind.strip_prefix("caught-") {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            panic!("caught at the boundary")
        }));
        assert!(caught.is_err());
        signal
    } else {
        kind
    };
    let signal = kind.parse::<i32>().unwrap();
    assert!(emergency::SIGNALS.contains(&signal));
    // SAFETY: the test only raises a fatal signal in this disposable process.
    unsafe {
        libc::raise(signal);
    }
    panic!("fatal signal was swallowed");
}

fn exercise(root: &Temp, kind: &str) -> std::process::ExitStatus {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .current_dir(&root.0)
        .env(CHILD, kind)
        .env("MOKE_TEST_DIRECTORY", root.0.file_name().unwrap())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    rx.recv_timeout(Duration::from_secs(15)).unwrap().unwrap()
}

#[test]
fn only_the_faulting_process_records_a_bounded_numeric_capture() {
    if let Ok(kind) = std::env::var(CHILD) {
        return child(&kind);
    }
    let root = Temp::new();
    assert!(exercise(&root, "pty").success());
    assert_eq!(root.open().crashes().unwrap()["reports"], json!([]));
    assert!(exercise(&root, "panic").success());
    let journal = root.open();
    let notice = journal.crash_notice().unwrap();
    let id = notice["reportId"].as_str().expect("missing panic");
    let bytes = journal.export(id).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(
        !text.contains("_capture") && !text.contains("sensitive") && !text.contains("tests.rs")
    );
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["kind"], "uncaught");
    assert_eq!(report["versionCode"], 73);
    assert_eq!(report["platform"], std::env::consts::OS);
    assert_eq!(journal.crash_notice().unwrap()["reportId"], Value::Null);
}

#[cfg(target_os = "linux")]
#[test]
fn fatal_signals_still_terminate_the_child_by_the_original_signal() {
    use std::os::unix::process::ExitStatusExt;
    if let Ok(kind) = std::env::var(CHILD) {
        return child(&kind);
    }
    for signal in emergency::SIGNALS {
        let root = Temp::new();
        assert_eq!(exercise(&root, &signal.to_string()).signal(), Some(signal));
        let files: Vec<_> = fs::read_dir(root.0.join("reports"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("fault_"))
            .collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].metadata().unwrap().len(), 48);
        let list = root.open().crashes().unwrap();
        let report = &list["reports"][0]["report"];
        assert_eq!(report["kind"], "native_crash");
        assert_eq!(report["summary"], format!("Signal {signal}"));
        assert!(!files[0].path().exists());
    }
}

#[test]
fn retention_notice_tampering_and_delete_use_the_original_identity() {
    let root = Temp::new();
    let journal = root.open();
    let capture = Capture {
        build: BUILD,
        fault: Fault::Signal(libc::SIGABRT),
    };
    for i in 1..=7 {
        journal
            .publish(1_700_000_000_000 + i, &crate::new_id().unwrap(), &capture)
            .unwrap();
        assert_eq!(
            journal.crash_notice().unwrap()["reportId"].is_string(),
            i < 3
        );
    }
    let id = crate::new_id().unwrap();
    journal.publish(1_700_000_011_000, &id, &capture).unwrap();
    assert_eq!(journal.crash_notice().unwrap()["reportId"], id);
    let list = journal.crashes().unwrap();
    assert_eq!(list["reports"].as_array().unwrap().len(), LIMIT);
    assert_eq!(
        list["reports"][0]["report"]["createdAt"],
        "2023-11-14T22:13:31.000Z"
    );
    let path = root
        .0
        .join("reports")
        .join(format!("report_1700000011000_{id}.json"));
    let mut disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    disk["summary"] = json!("injected content");
    fs::write(&path, disk.to_string()).unwrap();
    assert_eq!(journal.export(&id), Err("read"));
    assert!(journal.crashes().unwrap()["reports"][0]["report"].is_null());
    fs::write(&path, vec![0; MAX_BYTES + 1]).unwrap();
    assert_eq!(journal.export(&id), Err("read"));
    assert_eq!(journal.delete_crash("../unused"), Err("missing"));
    assert_eq!(journal.delete_crash(&id), Ok(json!({})));
    assert_eq!(journal.delete_crash(&id), Err("missing"));
    assert!(journal.crash_notice().unwrap()["reportId"].is_null());
    let held = journal.lock().unwrap();
    assert!(journal.crashes().is_err());
    drop(held);
    let dir = root.0.join("reports");
    fs::rename(&dir, root.0.join("gone")).unwrap();
    symlink(root.0.join("gone"), &dir).unwrap();
    assert!(journal.crashes().is_err());
    assert!(Journal::open_directory(&dir).is_err());
    fs::set_permissions(root.0.join("gone"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Journal::open_directory(&root.0.join("gone")).is_err());
}

#[test]
fn recovery_skips_live_records_and_discards_only_its_own_incomplete_files() {
    let root = Temp::new();
    let journal = root.open();
    let dir = root.0.join("reports");
    let name = format!("fault_{}.bin", crate::new_id().unwrap());
    let file = journal
        .0
        .file(&name, libc::O_CREAT | libc::O_EXCL | libc::O_RDWR)
        .unwrap();
    file.try_lock().unwrap();
    fs::write(dir.join("fault_other.bin"), [0; 48]).unwrap();
    fs::write(dir.join(&name), [0; 47]).unwrap();
    assert_eq!(journal.crashes().unwrap()["reports"], json!([]));
    assert!(dir.join(&name).exists());
    file.unlock().unwrap();
    drop(file);
    assert_eq!(journal.crashes().unwrap()["reports"], json!([]));
    assert!(!dir.join(name).exists());
    assert!(dir.join("fault_other.bin").exists());
}

// A concurrent fork can hold a copy of the open file description until
// exec. Ending a journal operation must release its lock even then.
#[test]
fn journal_lock_ends_with_the_operation_even_with_an_inherited_descriptor() {
    let temp = Temp::new();
    let journal = temp.open();
    let held = journal.lock().unwrap();
    let inherited = held.0.try_clone().unwrap();
    drop(held);
    let result = journal.crashes();
    drop(inherited);
    assert_eq!(result, Ok(json!({"reports":[]})));
}

#[cfg(target_os = "linux")]
#[test]
fn a_caught_panic_cannot_hide_a_later_fatal_signal() {
    use std::os::unix::process::ExitStatusExt;
    if let Ok(kind) = std::env::var(CHILD) {
        return child(&kind);
    }
    let root = Temp::new();
    let signal = libc::SIGSEGV;
    let status = exercise(&root, &format!("caught-{signal}"));
    assert_eq!(status.signal(), Some(signal));
    let list = root.open().crashes().unwrap();
    assert_eq!(list["reports"].as_array().unwrap().len(), 1);
    let report = &list["reports"][0]["report"];
    assert_eq!(report["kind"], "native_crash");
    assert_eq!(report["summary"], format!("Signal {signal}"));
}

#[test]
fn settings_lock_ends_even_if_a_child_holds_a_duplicate() {
    let root = Temp::new();
    let journal = root.open();
    let held = journal.0.lock().unwrap();
    let inherited = held.0.try_clone().unwrap();
    drop(held);
    let next = journal.0.file("store.lock", libc::O_RDWR).unwrap();
    let acquired = next.try_lock();
    drop(inherited);
    acquired.unwrap();
}
