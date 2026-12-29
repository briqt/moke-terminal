// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Selection gestures use the kernel's confirmed grid and its content proofs.
//! The renderer consumes the same rows without serializing them for display.
use crate::session::{Result, Shell};
use moke_kernel::selection::{self, Pointer, VtCopy, VtEvidence, VtFrameCell, VtHeld, VtPress};
use moke_vt::{
    Frame, Point,
    engine::{Outcome, VtFrameRequest},
};

pub(crate) const BINDING: i64 = 1;
pub struct Range {
    pub held: VtHeld,
    pub start: Point,
    pub end: Point,
    pub shift: i64,
}

pub fn request(session_id: String, frame: &Frame) -> VtFrameRequest {
    VtFrameRequest {
        session_id,
        binding: BINDING,
        window_id: 1,
        first_row: frame.first,
        shift: Some(frame.shift as i64),
        extra_rows: u32::from(frame.first < 0),
        base_id: 0,
        pending_id: 0,
        part: 0,
        high_contrast: false,
    }
}

impl Shell {
    pub async fn gesture(
        &self,
        frame: &Frame,
        serial: u64,
        at: Option<(i32, i32, Pointer)>,
    ) -> Result<Range> {
        if self.published == 0 {
            return Err("changed");
        }
        let selected = match at {
            Some((row, col, action)) => {
                let cell = VtFrameCell {
                    binding: BINDING,
                    frame_id: self.published,
                    row,
                    col,
                    first_row: frame.first,
                    rows: frame.rows.len() as i32,
                };
                let evidence = VtEvidence {
                    directories: vec![],
                    pane_lines: None,
                    basis: None,
                };
                selection::pointer(
                    &self.session,
                    serial,
                    cell,
                    action,
                    selection::SelectionCaps {
                        can_open: false,
                        can_forward: false,
                        can_sftp: false,
                    },
                    evidence,
                )
                .await
            }
            None => selection::select_all(&self.session, BINDING, serial).await,
        }
        .map_err(|_| "changed")?;
        let VtPress::Selected { held, .. } = selected else {
            return Err("changed");
        };
        self.geometry(held).await
    }
    pub async fn geometry(&self, held: VtHeld) -> Result<Range> {
        self.session
            .turn(move |d| {
                let Outcome::Done((basis, spans)) = d
                    .terminal()
                    .selection_spans(BINDING, held.id, held.revision)
                    .map_err(|_| "changed")?
                else {
                    return Err("changed");
                };
                let first = spans.first().ok_or("changed")?;
                let last = spans.last().ok_or("changed")?;
                Ok(Range {
                    held,
                    start: Point {
                        row: first.row,
                        col: first.start,
                    },
                    end: Point {
                        row: last.row,
                        col: last.end - 1,
                    },
                    shift: basis.shift,
                })
            })
            .await
            .map_err(|_| "closed")?
    }
    pub async fn selected(&self, held: VtHeld) -> Result<String> {
        match selection::text(&self.session, BINDING, held.id, held.revision).await {
            Ok(VtCopy::Text { text }) => Ok(text),
            Err(moke_vt::Error::Limit) => Err("too_large"),
            _ => Err("changed"),
        }
    }
}
