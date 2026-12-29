// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether memory that held a password is given back without being wiped.
use super::{password_tests::*, *};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::AtomicUsize;

/// Long enough to be in memory for no other reason.
const PASSWORD: &str = "kestrel-quartz-lantern-9d41";

#[global_allocator]
static MEMORY: Watch = Watch;
static ARMED: AtomicBool = AtomicBool::new(false);
static LEFT: AtomicUsize = AtomicUsize::new(0);

struct Watch;
impl Watch {
    /// # Safety
    /// `block` is an allocation of `size` bytes that is still valid.
    unsafe fn look(block: *mut u8, size: usize) {
        if size < PASSWORD.len() || !ARMED.load(Ordering::Relaxed) {
            return;
        }
        let mark = PASSWORD.as_bytes();
        for at in 0..=size - mark.len() {
            // SAFETY: `at` stays within the block. A volatile read makes no
            // assumption about bytes that were never written.
            let same = |n: &usize| unsafe { block.add(at + n).read_volatile() } == mark[*n];
            if (0..mark.len()).all(|n| same(&n)) {
                LEFT.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
    }
}
// SAFETY: every call is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for Watch {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller keeps the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller gives back a block of this layout.
        unsafe {
            Self::look(block, layout.size());
            System.dealloc(block, layout)
        }
    }
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: as for `dealloc`, and the new block is as large as asked for.
        unsafe {
            let next = System.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            if !next.is_null() {
                next.copy_from_nonoverlapping(block, layout.size().min(size));
                self.dealloc(block, layout);
            }
            next
        }
    }
}

/// What the steps so far have left behind.
fn left() -> usize {
    LEFT.swap(0, Ordering::Relaxed)
}

#[test]
fn a_password_leaves_no_copy_behind_when_it_is_saved_or_given_up() {
    ARMED.store(true, Ordering::Relaxed);
    // The watch itself works.
    drop(PASSWORD.to_owned());
    assert_eq!(left(), 1);
    run(one(), async |d| {
        // From the command of the form to the store.
        let command = zeroize::Zeroizing::new(format!("{{\"password\":\"{PASSWORD}\"}}"));
        let (_, secrets) = split_secrets(command.as_bytes()).unwrap();
        edit(
            d,
            0,
            json!({}),
            secrets.password.as_ref().map(|p| p.as_str()),
        )
        .await
        .unwrap();
        drop(secrets);
        assert_eq!(left(), 0, "saved by the form");
        edit(d, 0, json!({"name":"renamed"}), None).await.unwrap();
        d.catalog.list().await.unwrap();
        assert_eq!(left(), 0, "kept by an edit");
        let mut dial = Dial::new(d, 0, 1).await;
        dial.route(false).await;
        assert_eq!(*dial.silent(false).await, PASSWORD);
        assert_eq!(left(), 0, "sent");
        edit(d, 0, json!({}), Some("")).await.unwrap();
        assert_eq!(left(), 0, "cleared");

        // Entered for a login that succeeds with it, and for others.
        let mut dial = Dial::new(d, 0, 2).await;
        dial.route(false).await;
        dial.asked(false, kept(PASSWORD)).await;
        dial.takes(false);
        dial.accepted().await;
        while d.catalog.list().await.unwrap()["hosts"][0]["passwordSaved"] != true {
            tokio::task::yield_now().await;
        }
        assert_eq!(left(), 0, "saved by the login");
        edit(d, 0, json!({"address":"moved"}), None).await.unwrap();
        assert_eq!(left(), 0, "dropped with the route");
        let mut dial = Dial::new(d, 0, 3).await;
        dial.route(false).await;
        dial.asked(false, kept(PASSWORD)).await;
        // Refused once, not accepted the second time.
        dial.asked(false, kept(PASSWORD)).await;
        dial.accepted().await;
        assert_eq!(dial.unsaved().await, [false]);
        assert_eq!(left(), 0, "not saved");
        let mut dial = Dial::new(d, 0, 4).await;
        dial.route(false).await;
        dial.asked(false, kept(PASSWORD)).await;
        dial.login.stop();
        assert_eq!(left(), 0, "given up");
    });
    ARMED.store(false, Ordering::Relaxed);
}
