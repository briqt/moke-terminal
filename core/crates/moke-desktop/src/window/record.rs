// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::Window;
pub use crate::record::Fence;

pub struct Recorder(crate::record::Recorder<Window>);

impl Recorder {
    pub fn new(
        fence: Fence,
        mut save: impl FnMut(&[u8], &dyn Fn() -> bool) -> std::io::Result<()> + Send + 'static,
        warn: impl Fn() + Send + 'static,
    ) -> Self {
        Self(crate::record::Recorder::new(
            fence,
            move |snapshot: &Window, allowed| {
                snapshot.encode().is_ok_and(|bytes| save(&bytes, allowed).is_ok())
            },
            warn,
        ))
    }
    pub fn record(&self, snapshot: Window) {
        self.0.record(snapshot)
    }
    pub async fn finish(self) {
        self.0.finish().await
    }
}
