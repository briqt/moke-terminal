// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Gesture-held selections. The host reports cells of the frames it drew;
//! the engine resolves, holds and revokes the selection. Classification
//! runs between the two session turns of a press, outside the session.
mod recognize;
pub use moke_text::SelectionCaps;
use moke_text::{DirectoryEvidence, PaneLines};
use moke_text::{GridSpan, SelectionStamp, TextAction, TextEntity, TextHit};
use moke_vt::Error as VtError;
use moke_vt::engine::PointerStep;
use moke_vt::engine::{Basis, FrameCell, Kind, Outcome, Probe, Reject};
pub use moke_vt::engine::{
    Basis as VtBasis, GridAnchor as VtGridAnchor, Held as VtHeld, Kind as VtSelectionKind,
    Reject as VtReject,
};
pub use moke_vt::engine::{Granularity, Pointer};
use moke_vt::{Span, Terminal};
use recognize::Context;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::LazyLock;

pub enum VtLink {
    None,
    Unavailable,
    Complete { target: String },
}

pub struct VtRecognition {
    pub link: VtLink,
    pub hit: Option<TextHit>,
}

#[derive(Clone)]
pub struct VtEvidence {
    pub directories: Vec<DirectoryEvidence>,
    pub pane_lines: Option<PaneLines>,
    /// Required by gesture-held selections, which drop evidence without it.
    pub basis: Option<VtBasis>,
}

/// A cell of a drawn frame, in that frame's grid coordinates.
#[derive(Clone, Copy, Debug)]
pub struct VtFrameCell {
    pub binding: i64,
    pub frame_id: i64,
    pub row: i32,
    pub col: i32,
    /// The rows of the frame that were drawn.
    pub first_row: i32,
    pub rows: i32,
}

#[allow(clippy::large_enum_variant)]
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

pub enum VtDrag {
    Rejected { reason: VtReject },
    Held { held: VtHeld },
}

pub enum VtCopy {
    Rejected { reason: VtReject },
    Text { text: String },
}

#[allow(clippy::large_enum_variant)]
pub enum VtAct {
    Rejected { reason: VtReject },
    Hit { link: VtLink, hit: TextHit },
}

/// Serialized access to the session terminal.
pub trait Access {
    fn with<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Terminal) -> T + Send + 'static,
    ) -> impl Future<Output = Result<T, VtError>> + Send;
}
impl Access for crate::session::Session {
    async fn with<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Terminal) -> T + Send + 'static,
    ) -> Result<T, VtError> {
        self.turn(move |d| f(d.terminal()))
            .await
            .map_err(|_| VtError::Closed)
    }
}

fn cell(at: VtFrameCell) -> Result<(i64, FrameCell), VtError> {
    Ok((
        at.binding,
        FrameCell {
            frame_id: at.frame_id,
            row: at.row,
            col: at.col.try_into().map_err(|_| VtError::Bounds)?,
            first_row: at.first_row,
            rows: at.rows,
        },
    ))
}

/// Move outside evidence onto the sampled grid. Evidence without a
/// basis, from another screen or generation, or newer than the sample is
/// dropped whole; open upper bounds stay open.
fn align(mut evidence: VtEvidence, sample: Basis, history: i32, rows: i32) -> VtEvidence {
    let delta = evidence
        .basis
        .filter(|e| {
            e.alternate == sample.alternate
                && e.screen_epoch == sample.screen_epoch
                && e.history_generation == sample.history_generation
                && e.shift <= sample.shift
        })
        .map(|e| sample.shift - e.shift);
    let Some(delta) = delta else {
        evidence.directories.clear();
        evidence.pane_lines = None;
        evidence.basis = None;
        return evidence;
    };
    let moved = |row: i32| (i64::from(row) - delta).max(i64::from(i32::MIN)) as i32;
    evidence.directories.retain_mut(|d| {
        d.from_row = moved(d.from_row);
        if d.until_row != i32::MAX {
            d.until_row = moved(d.until_row);
        }
        d.from_row < d.until_row
    });
    if let Some(p) = &mut evidence.pane_lines {
        p.top_row = moved(p.top_row);
    }
    evidence.pane_lines = evidence
        .pane_lines
        .filter(|p| (-history..rows).contains(&p.top_row));
    evidence.basis = Some(sample);
    evidence
}

static KEYS: LazyLock<RandomState> = LazyLock::new(RandomState::new);

/// The fields an action depends on, with rows relative to the touch.
fn fingerprint(hit: &TextHit, touch: i32) -> u64 {
    fn text(h: &mut impl Hasher, s: &str) {
        h.write_usize(s.len());
        h.write(s.as_bytes());
    }
    fn optional(h: &mut impl Hasher, s: Option<&str>) {
        h.write_u8(s.is_some() as u8);
        text(h, s.unwrap_or_default());
    }
    fn spans(h: &mut impl Hasher, spans: &[GridSpan], touch: i32) {
        h.write_usize(spans.len());
        for s in spans {
            h.write_i64(i64::from(s.row) - i64::from(touch));
            h.write_i32(s.start_col);
            h.write_i32(s.end_col);
        }
    }
    fn actions(h: &mut impl Hasher, actions: &[TextAction]) {
        h.write_usize(actions.len());
        for a in actions {
            h.write_u8(*a as u8);
        }
    }
    fn forward(h: &mut impl Hasher, f: Option<&moke_text::ForwardEndpoint>) {
        optional(h, f.map(|f| f.host.as_str()));
        h.write_u16(f.map_or(0, |f| f.port));
    }
    let mut h = KEYS.build_hasher();
    h.write_u8(match hit.entity {
        TextEntity::Text => 0,
        TextEntity::Url => 1,
        TextEntity::AbsolutePath => 2,
        TextEntity::RelativePath => 3,
    });
    h.write_u8(hit.path.is_some() as u8);
    if let Some(p) = &hit.path {
        text(&mut h, &p.spelling);
        h.write_u64(p.line.map_or(0, |n| u64::from(n) + 1));
        h.write_u64(p.column.map_or(0, |n| u64::from(n) + 1));
        optional(&mut h, p.resolved.as_deref());
    }
    optional(&mut h, hit.url.as_deref());
    text(&mut h, &hit.copy_text);
    forward(&mut h, hit.forward.as_ref());
    actions(&mut h, &hit.actions);
    h.write_u8(hit.inferred as u8 | (hit.may_be_cut as u8) << 1 | (hit.needs_confirm as u8) << 2);
    h.write_usize(hit.joins.len());
    for &j in &hit.joins {
        h.write_u32(j);
    }
    h.write_usize(hit.candidates.len());
    for c in &hit.candidates {
        text(&mut h, &c.url);
        forward(&mut h, c.forward.as_ref());
        actions(&mut h, &c.actions);
        spans(&mut h, &c.spans, touch);
    }
    spans(&mut h, &hit.spans, touch);
    h.finish().max(1)
}

struct Plan {
    spans: Vec<Span>,
    kind: Kind,
    mark: u64,
    link: VtLink,
    hit: Option<TextHit>,
}

/// Classify the proven window. A long press falls back to the
/// touched cluster; a tap selects only a hit with a link target.
fn plan(
    probe: &Probe,
    hold: bool,
    caps: SelectionCaps,
    evidence: VtEvidence,
) -> Result<Option<Plan>, VtError> {
    let (columns, rows) = probe.grid();
    let context = Context {
        identity: SelectionStamp {
            session_id: probe.session().into(),
            binding: probe.binding(),
            alternate: probe.basis.alternate,
            screen_epoch: probe.basis.screen_epoch,
            generation: probe.basis.history_generation,
            shift: probe.basis.shift,
            version: probe.version(),
        },
        columns: columns.into(),
        terminal_rows: rows.into(),
        pointer_word: probe.pointer_word(),
        cut_above: probe.cut_above,
        cut_below: probe.cut_below,
    };
    let evidence = align(evidence, probe.basis, probe.window.history, rows.into());
    let found = recognize::classify(&probe.window, context, probe.point, caps, evidence)?;
    let touch = probe.point;
    match found.hit {
        Some(hit) if !hit.spans.is_empty() && (hold || hit.url.is_some()) => {
            let spans = hit
                .spans
                .iter()
                .map(|s| {
                    Ok(Span {
                        row: s.row,
                        start: s.start_col.try_into().map_err(|_| VtError::Bounds)?,
                        end: s.end_col.try_into().map_err(|_| VtError::Bounds)?,
                    })
                })
                .collect::<Result<_, VtError>>()?;
            Ok(Some(Plan {
                spans,
                kind: if hold { Kind::Entity } else { Kind::Tap },
                mark: fingerprint(&hit, touch.row),
                link: found.link,
                hit: Some(hit),
            }))
        }
        _ if hold => Ok(Some(Plan {
            spans: vec![Span {
                row: touch.row,
                start: touch.col,
                end: touch.col + 1,
            }],
            kind: Kind::Range,
            mark: 0,
            link: VtLink::None,
            hit: None,
        })),
        _ => Ok(None),
    }
}

/// A link and its spans in the supplied frame's coordinates.
pub struct Link {
    pub url: String,
    /// Whether it may be opened without asking. Otherwise it can only be copied.
    pub opens: bool,
    pub spans: Vec<Span>,
}

/// A hover or direct click has no selection or confirmation UI. Classify
/// only proven rows and check the sample again before returning a target.
pub async fn link_at<A: Access>(access: &A, at: VtFrameCell) -> Result<Option<Link>, VtError> {
    let (binding, cell) = cell(at)?;
    let Outcome::Done(probe) = access
        .with(move |t| t.inspect_cell(binding, cell))
        .await??
    else {
        return Ok(None);
    };
    let caps = SelectionCaps {
        can_open: true,
        can_forward: false,
        can_sftp: false,
    };
    let evidence = VtEvidence {
        directories: vec![],
        pane_lines: None,
        basis: None,
    };
    let Some(Plan {
        hit: Some(hit),
        mut spans,
        ..
    }) = plan(&probe, false, caps, evidence)?
    else {
        return Ok(None);
    };
    let opens = hit.actions.contains(&TextAction::Open) && !hit.needs_confirm && !hit.may_be_cut;
    for span in &mut spans {
        span.row += at.row - probe.point.row;
    }
    if !access.with(move |t| t.inspection_current(&probe)).await? {
        return Ok(None);
    }
    Ok(hit.url.map(|url| Link { url, opens, spans }))
}

/// Probe, classify outside the session, commit; on changed content resample
/// once inside the same gesture.
pub async fn press<A: Access>(
    access: &A,
    serial: u64,
    at: VtFrameCell,
    hold: bool,
    caps: SelectionCaps,
    evidence: VtEvidence,
) -> Result<VtPress, VtError> {
    let (binding, at) = cell(at)?;
    let probe = match access
        .with(move |t| t.probe_cell(binding, serial, at))
        .await??
    {
        Outcome::Done(p) => p,
        Outcome::Rejected(r) => return Ok(VtPress::Rejected { reason: r }),
    };
    classify_press(access, at, probe, Press::Touch { hold }, caps, evidence).await
}

enum Press {
    Touch { hold: bool },
    Word,
}

async fn classify_press<A: Access>(
    access: &A,
    at: FrameCell,
    mut probe: Probe,
    mode: Press,
    caps: SelectionCaps,
    evidence: VtEvidence,
) -> Result<VtPress, VtError> {
    let mut resampled = false;
    loop {
        let plan = match mode {
            Press::Touch { hold } => plan(&probe, hold, caps, evidence.clone())?,
            Press::Word => Some(word_plan(&probe, caps, evidence.clone())?),
        };
        let Some(plan) = plan else {
            return Ok(VtPress::Missed);
        };
        let Plan {
            spans,
            kind,
            mark,
            link,
            hit,
        } = plan;
        let (back, result) = access
            .with(move |t| {
                let result = t.commit_selection(&probe, spans, kind, mark);
                (probe, result)
            })
            .await?;
        match result? {
            Outcome::Done(h) if h.kind == Kind::Range => return Ok(range(h)),
            Outcome::Done(h) => {
                return Ok(VtPress::Selected { held: h, link, hit });
            }
            Outcome::Rejected(Reject::Changed) if !resampled => {
                resampled = true;
                probe = match access.with(move |t| t.probe_again(&back, at)).await?? {
                    Outcome::Done(p) => p,
                    Outcome::Rejected(r) => return Ok(VtPress::Rejected { reason: r }),
                };
            }
            Outcome::Rejected(r) => return Ok(VtPress::Rejected { reason: r }),
        }
    }
}

pub async fn drag<A: Access>(
    access: &A,
    serial: u64,
    id: i64,
    start_handle: bool,
    at: VtFrameCell,
) -> Result<VtDrag, VtError> {
    let (binding, at) = cell(at)?;
    let outcome = access
        .with(move |t| t.drag_selection(binding, serial, id, start_handle, at))
        .await??;
    Ok(match outcome {
        Outcome::Done(h) => VtDrag::Held { held: h },
        Outcome::Rejected(r) => VtDrag::Rejected { reason: r },
    })
}

pub async fn clear<A: Access>(
    access: &A,
    binding: i64,
    serial: u64,
) -> Result<Option<VtReject>, VtError> {
    let outcome = access
        .with(move |t| t.clear_selection(binding, serial))
        .await??;
    Ok(match outcome {
        Outcome::Done(()) => None,
        Outcome::Rejected(r) => Some(r),
    })
}

pub async fn text<A: Access>(
    access: &A,
    binding: i64,
    id: i64,
    revision: i64,
) -> Result<VtCopy, VtError> {
    let outcome = access
        .with(move |t| t.selection_text(binding, id, revision))
        .await??;
    Ok(match outcome {
        Outcome::Done(text) => VtCopy::Text { text },
        Outcome::Rejected(r) => VtCopy::Rejected { reason: r },
    })
}

/// Recognize again where the original hit lies now, within the rows the
/// press could prove, and act only on the same hit.
pub async fn act<A: Access>(
    access: &A,
    binding: i64,
    id: i64,
    revision: i64,
    caps: SelectionCaps,
    evidence: VtEvidence,
) -> Result<VtAct, VtError> {
    let origin = match access
        .with(move |t| t.selection_origin(binding, id, revision))
        .await??
    {
        Outcome::Done(o) => o,
        Outcome::Rejected(r) => return Ok(VtAct::Rejected { reason: r }),
    };
    if origin.mark == 0 {
        return Ok(VtAct::Rejected {
            reason: VtReject::Bounds,
        });
    }
    let (columns, rows) = origin.grid();
    let context = Context {
        identity: SelectionStamp {
            session_id: origin.session().into(),
            binding,
            alternate: origin.basis.alternate,
            screen_epoch: origin.basis.screen_epoch,
            generation: origin.basis.history_generation,
            shift: origin.basis.shift,
            version: origin.version(),
        },
        columns: columns.into(),
        terminal_rows: rows.into(),
        pointer_word: origin.pointer_word,
        cut_above: origin.cut_above,
        cut_below: origin.cut_below,
    };
    let evidence = align(evidence, origin.basis, origin.window.history, rows.into());
    let found = recognize::classify(&origin.window, context, origin.point, caps, evidence)?;
    Ok(match found.hit {
        Some(hit) if fingerprint(&hit, origin.point.row) == origin.mark => VtAct::Hit {
            link: found.link,
            hit,
        },
        _ => VtAct::Rejected {
            reason: VtReject::Changed,
        },
    })
}

/// The cursor row with its basis, or `None` if it cannot be sampled.
pub async fn grid_anchor<A: Access>(access: &A) -> Option<VtGridAnchor> {
    access.with(|t| t.cursor_anchor().ok()).await.ok().flatten()
}

/// Start with a character, word or logical line. Drag and shift-click
/// carry the selection id, never an anchor coordinate or a new unit.
pub async fn pointer<A: Access>(
    access: &A,
    serial: u64,
    at: VtFrameCell,
    action: Pointer,
    caps: SelectionCaps,
    evidence: VtEvidence,
) -> Result<VtPress, VtError> {
    let (binding, at) = cell(at)?;
    let word = match access
        .with(move |t| t.pointer(binding, serial, at, action))
        .await??
    {
        Outcome::Done(PointerStep::Classify(word)) => word,
        Outcome::Done(PointerStep::Held(held)) => return Ok(range(held)),
        Outcome::Rejected(reason) => return Ok(VtPress::Rejected { reason }),
    };
    classify_press(access, at, *word, Press::Word, caps, evidence).await
}

fn range(held: VtHeld) -> VtPress {
    VtPress::Selected {
        held,
        link: VtLink::None,
        hit: None,
    }
}

/// Select the full active buffer. Copying it with [text] returns
/// `VtError::Limit` if the result exceeds 8 MiB. The host should
/// tell the user when the selection is too large to copy.
pub async fn select_all<A: Access>(
    access: &A,
    binding: i64,
    serial: u64,
) -> Result<VtPress, VtError> {
    Ok(
        match access
            .with(move |t| t.select_all(binding, serial))
            .await??
        {
            Outcome::Done(held) => range(held),
            Outcome::Rejected(reason) => VtPress::Rejected { reason },
        },
    )
}

fn word_plan(probe: &Probe, caps: SelectionCaps, evidence: VtEvidence) -> Result<Plan, VtError> {
    let mut plan = plan(probe, true, caps, evidence)?.ok_or(VtError::Native)?;
    // Keep explicit links (including unavailable targets), paths and
    // addresses exactly as recognized, with the original copy policy.
    if !matches!(plan.link, VtLink::None)
        || plan
            .hit
            .as_ref()
            .is_some_and(|h| h.entity != TextEntity::Text)
    {
        return Ok(plan);
    }
    plan.kind = Kind::Range;
    plan.mark = 0;
    plan.hit = None;
    let p = probe.point;
    plan.spans = vec![Span {
        row: p.row,
        start: p.col,
        end: p.col + 1,
    }];
    Ok(plan)
}

#[cfg(test)]
mod tests;
