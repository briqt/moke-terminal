// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    ptr,
    sync::atomic::AtomicPtr,
};

const SAMPLE: &str = "private response";
static WATCH: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());
static WIPED: AtomicBool = AtomicBool::new(false);

#[global_allocator]
static ALLOCATOR: Inspect = Inspect;
struct Inspect;

// SAFETY: only the test binary uses this allocator. Forward the original
// layout and pointer unchanged. Do not allocate or panic in either hook.
unsafe impl GlobalAlloc for Inspect {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, data: *mut u8, layout: Layout) {
        if WATCH.load(Ordering::Acquire) == data {
            WATCH.store(ptr::null_mut(), Ordering::Release);
            // SAMPLE initialized this entire prefix. Observe it while the
            // allocation is still live, before returning it to the system.
            let wiped = layout.size() >= SAMPLE.len()
                && (0..SAMPLE.len()).all(|i| unsafe { data.add(i).read_volatile() } == 0);
            WIPED.store(wiped, Ordering::Release);
        }
        unsafe { System.dealloc(data, layout) }
    }
}

#[test]
fn rejected_answer_is_erased_before_free() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(10), async {
            let open = async |size| Shell::sample(&kernel, 1, size, b"ready".to_vec()).await;
            let mut view = shown(open).await;
            // The view still has the previous question. The kernel rejects
            // the commit rather than giving it to the running program.
            view.shell.as_mut().unwrap().question = 1;
            let mut text = moke_desktop::remote::InputText::new(SAMPLE.to_owned());
            WATCH.store(text.as_mut_ptr(), Ordering::Release);
            let result = view.action(&kernel, Message::Text(text)).await;
            assert_eq!(result, Err("input"));
            assert!(WIPED.load(Ordering::Acquire));
            view.close(&kernel).await;
        })
        .await
        .unwrap()
    })
}
