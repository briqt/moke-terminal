// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_desktop::protocol;
use windows::Win32::{Foundation::HANDLE, System::Threading::SetEvent};

pub type Events = protocol::Events<Wake>;

#[derive(Clone, Copy)]
pub struct Wake(pub usize);
impl Wake {
    pub fn signal(self) {
        if self.0 != 0 {
            // The UI owns the event until all workers have stopped.
            unsafe {
                let _ = SetEvent(HANDLE(self.0 as _));
            }
        }
    }
}

impl protocol::Wake for Wake {
    fn signal(&self) {
        (*self).signal()
    }

    fn session_delivered(&self) {
        crate::timing::mark("session.ui");
    }
}
