// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One wait per opaque swap chain. The renderer must remain free to draw
//! other panels, handle a rebind or stop while a present is outstanding.
use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::Win32::{
    Foundation::{E_FAIL, HANDLE},
    System::Threading::{
        CloseThreadpoolWait, CreateThreadpoolWait, PTP_CALLBACK_INSTANCE, PTP_WAIT,
        SetThreadpoolWait, WaitForThreadpoolWaitCallbacks,
    },
};

struct Signal {
    ready: Arc<AtomicBool>,
    shared: Arc<Shared>,
}

pub(super) struct Latency {
    event: OwnedHandle,
    wait: PTP_WAIT,
    signal: Arc<Signal>,
}

unsafe extern "system" fn available(
    _: PTP_CALLBACK_INSTANCE,
    context: *mut c_void,
    _: PTP_WAIT,
    _: u32,
) {
    // Latency owns this allocation until Drop drains all callbacks.
    let signal = unsafe { &*context.cast::<Signal>() };
    signal.ready.store(true, Ordering::Release);
    signal.shared.frame_shown.notify_one();
    signal.shared.repaint.notify_one();
}

impl Latency {
    pub(super) fn new(chain: &IDXGISwapChain1, shared: &Arc<Shared>) -> Result<Self> {
        let chain: IDXGISwapChain2 = chain.cast()?;
        let event = unsafe {
            chain.SetMaximumFrameLatency(1)?;
            let handle = chain.GetFrameLatencyWaitableObject();
            if handle.is_invalid() {
                return Err(E_FAIL.into());
            }
            OwnedHandle::from_raw_handle(handle.0)
        };
        let signal = Arc::new(Signal {
            ready: Arc::default(),
            shared: shared.clone(),
        });
        let wait = unsafe {
            CreateThreadpoolWait(
                Some(available),
                Some(Arc::as_ptr(&signal).cast_mut().cast()),
                None,
            )?
        };
        let this = Self {
            event,
            wait,
            signal,
        };
        this.arm(); // DXGI requires the wait before the first draw too.
        Ok(this)
    }

    pub(super) fn ready(&self) -> bool {
        self.signal.ready.load(Ordering::Acquire)
    }

    pub(super) fn capacity(&self) -> std::sync::Weak<AtomicBool> {
        Arc::downgrade(&self.signal.ready)
    }

    // The signal grants one present, not one attempt at painting. A scene
    // with no changed rows leaves the grant available for the next update.
    pub(super) fn arm(&self) {
        self.signal.ready.store(false, Ordering::Release);
        unsafe {
            SetThreadpoolWait(self.wait, Some(HANDLE(self.event.as_raw_handle())), None);
        }
    }
}

impl Drop for Latency {
    fn drop(&mut self) {
        // Cancel registration before closing the DXGI handle. A callback
        // that was already queued must finish before releasing the signal.
        unsafe {
            SetThreadpoolWait(self.wait, None, None);
            WaitForThreadpoolWaitCallbacks(self.wait, true);
            CloseThreadpoolWait(self.wait);
        }
        self.signal.ready.store(true, Ordering::Release);
        self.signal.shared.frame_shown.notify_one();
    }
}
