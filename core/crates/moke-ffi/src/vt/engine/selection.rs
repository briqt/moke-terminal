// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::terminal::TerminalHandle;
use super::{VtBasis, VtError, VtEvidence, VtLink};
use moke_kernel::selection::{
    self, VtAct, VtCopy, VtDrag, VtFrameCell, VtGridAnchor, VtHeld, VtPress, VtReject,
    VtSelectionKind,
};
use moke_text::{SelectionCaps, TextHit};

/// A cell of a drawn frame, in that frame's grid coordinates.
#[uniffi::remote(Record)]
pub struct VtFrameCell {
    pub binding: i64,
    pub frame_id: i64,
    pub row: i32,
    pub col: i32,
    /// The rows of the frame that were drawn.
    pub first_row: i32,
    pub rows: i32,
}

#[uniffi::remote(Enum)]
pub enum VtReject {
    UnknownFrame,
    Gone,
    Changed,
    Superseded,
    Bounds,
}

#[uniffi::remote(Enum)]
pub enum VtSelectionKind {
    Range,
    Entity,
    Tap,
}

#[uniffi::remote(Record)]
pub struct VtHeld {
    pub id: i64,
    pub revision: i64,
    pub kind: VtSelectionKind,
    /// Frames after this one carry the selection record.
    pub after_frame: i64,
}

#[uniffi::remote(Enum)]
pub enum VtPress {
    Rejected {
        reason: VtReject,
    },
    /// Accepted without a selection; any earlier one is revoked.
    Missed,
    Selected {
        held: VtHeld,
        link: VtLink,
        hit: Option<TextHit>,
    },
}

#[uniffi::remote(Enum)]
pub enum VtDrag {
    Rejected { reason: VtReject },
    Held { held: VtHeld },
}

#[uniffi::remote(Enum)]
pub enum VtCopy {
    Rejected { reason: VtReject },
    Text { text: String },
}

#[uniffi::remote(Enum)]
pub enum VtAct {
    Rejected { reason: VtReject },
    Hit { link: VtLink, hit: TextHit },
}

#[uniffi::remote(Record)]
pub struct VtGridAnchor {
    pub row: i32,
    pub basis: VtBasis,
}

#[uniffi::export]
impl TerminalHandle {
    /// Long press (`hold`) or tap on a drawn cell. `serial` increases with
    /// every press, drag and clear of one binding.
    pub async fn press(
        &self,
        serial: u64,
        at: VtFrameCell,
        hold: bool,
        caps: SelectionCaps,
        evidence: VtEvidence,
    ) -> Result<VtPress, VtError> {
        Ok(selection::press(&self.0, serial, at, hold, caps, evidence).await?)
    }
    pub async fn drag(
        &self,
        serial: u64,
        id: i64,
        start_handle: bool,
        at: VtFrameCell,
    ) -> Result<VtDrag, VtError> {
        Ok(selection::drag(&self.0, serial, id, start_handle, at).await?)
    }
    /// `None` once cleared, even if nothing was selected.
    pub async fn clear_selection(
        &self,
        binding: i64,
        serial: u64,
    ) -> Result<Option<VtReject>, VtError> {
        Ok(selection::clear(&self.0, binding, serial).await?)
    }
    pub async fn selection_text(
        &self,
        binding: i64,
        id: i64,
        revision: i64,
    ) -> Result<VtCopy, VtError> {
        Ok(selection::text(&self.0, binding, id, revision).await?)
    }
    pub async fn act(
        &self,
        binding: i64,
        id: i64,
        revision: i64,
        caps: SelectionCaps,
        evidence: VtEvidence,
    ) -> Result<VtAct, VtError> {
        Ok(selection::act(&self.0, binding, id, revision, caps, evidence).await?)
    }
    /// The cursor row with its basis, or `None` if it cannot be sampled.
    pub async fn grid_anchor(&self) -> Option<VtGridAnchor> {
        selection::grid_anchor(&self.0).await
    }
}
