// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Adapt the single Windows surface to the desktop selection API.
use crate::session::{Result, Shell};
use moke_desktop::pointer::{self, Grid, Range};
use moke_kernel::selection::{Pointer, VtHeld};
use moke_vt::{Frame, engine::VtFrameRequest};

pub(crate) const BINDING: i64 = 1;

pub fn request(session_id: String, frame: &Frame) -> VtFrameRequest {
    pointer::request(session_id, BINDING, frame)
}

impl Shell {
    pub async fn gesture(
        &self,
        frame: &Frame,
        crop: u16,
        serial: u64,
        at: Option<(i32, i32, Pointer)>,
    ) -> Result<Range> {
        Grid::new(BINDING, self.published, frame, crop)
            .gesture(&self.session, serial, at)
            .await
    }
    pub async fn geometry(&self, held: VtHeld) -> Result<Range> {
        pointer::geometry(&self.session, BINDING, held).await
    }
    pub async fn selected(&self, held: VtHeld) -> Result<String> {
        pointer::selected(&self.session, BINDING, held).await
    }
}
