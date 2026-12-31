// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::sync::atomic::AtomicBool;

pub(super) static FAIL_NEXT: AtomicBool = AtomicBool::new(false);

fn install() -> (Storage, &'static Writer) {
    let home = test_home().expect("isolated profile");
    let store = Storage::open_profile(&home).unwrap();
    assert!(store.crashes().unwrap().is_empty());
    assert_eq!(moke_diagnostics_start(ABI, 0x10000, 10, 1), OK);
    (store, WRITER.get().unwrap())
}

#[test]
#[ignore = "run alone in a fresh MOKE_TEST_HOME"]
fn writer_panic_releases_waiter_and_keeps_the_writer_alive() {
    let (store, w) = install();
    FAIL_NEXT.store(true, Release);
    signal(PANIC, 12, 0, &[]);
    assert_eq!(w.state.load(Acquire) & 3, IDLE);
    signal(PANIC, 13, 0, &[]);
    assert_eq!(store.crashes().unwrap().len(), 1);
}

#[test]
#[ignore = "run alone in a fresh MOKE_TEST_HOME"]
fn completed_panic_cannot_acknowledge_the_next_fault() {
    let (_, w) = install();
    signal(PANIC, 12, 0, &[]);
    assert_eq!(w.state.load(Acquire) & 3, IDLE);
    let ticket = w.claim(true, unsafe { GetTickCount64() }).unwrap();
    assert_eq!(ticket, 4 | WRITING_PANIC);
    assert!(!w.wait(ticket, unsafe { GetTickCount64() }.wrapping_sub(3000)));
    drop(Completion(w, ticket));
    assert_eq!(w.state.load(Acquire), 8);
}

#[test]
#[ignore = "run alone in a fresh MOKE_TEST_HOME"]
fn panic_holding_journal_lock_cannot_disable_subsequent_reports() {
    let (store, w) = install();
    signal(PANIC, 12, 0, &[]);
    let path = test_home().unwrap().join(".moke/crashes/store.lock");
    let lock = std::fs::File::open(path).unwrap();
    lock.try_lock().unwrap();
    signal(PANIC, 13, 0, &[]);
    assert_eq!(w.state.load(Acquire) & 3, IDLE);
    drop(lock);
    signal(PANIC, 14, 0, &[]);
    assert_eq!(store.crashes().unwrap().len(), 2);
}

#[test]
#[ignore = "run alone in a fresh MOKE_TEST_HOME"]
fn native_fault_writes_only_an_emergency_record() {
    let _installed = install();
    signal(NATIVE, 0xc0000005, 0, &[]);
    let dir = test_home().unwrap().join(".moke/crashes");
    assert!(
        std::fs::read_dir(&dir)
            .unwrap()
            .any(|e| e.unwrap().metadata().unwrap().len() == 48)
    );
    assert!(
        !std::fs::read_dir(dir).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".json"))
    );
}
