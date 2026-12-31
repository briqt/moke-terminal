// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop gestures belong to the screen on which the press occurred.
//! Platform hosts supply cell coordinates, wheel units and clipboard access.
pub mod links;
mod proof;
pub use proof::Proof;
use moke_domain::mouse::{self, LeftButton, MousePane, MouseScreen, Wheel};
use moke_kernel::{
    selection::{
        self, Granularity, Pointer as Gesture, VtCopy, VtEvidence, VtFrameCell, VtHeld, VtPress,
    },
    session::{Input, Session},
};
use moke_vt::{
    Frame, Point,
    engine::{Outcome, Place, VtFrameRequest, VtInput},
};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerAction {
    Down,
    Move,
    Up,
    Wheel,
    Lost,
    /// Continuous scrolling in 120ths of a terminal row.
    Smooth,
    /// Re-evaluate the link at the pointer without forwarding motion.
    Hover,
}

#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    pub action: PointerAction,
    /// Zero based, relative to the first drawn row including any clipped part.
    pub col: i32,
    pub row: i32,
    /// 1 left, 2 middle, 3 right, 0 no button.
    pub button: u8,
    pub clicks: u8,
    /// Same modifier bits as VtInput.
    pub modifiers: u8,
    /// Positive up. Whole lines for Wheel, 120ths for Smooth.
    pub lines: i32,
}

/// Only metadata, so the host can let go of the painted cells immediately.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    binding: i64,
    frame_id: i64,
    pub first: i32,
    pub rows: i32,
    pub cols: i32,
    pub shift: i64,
    pub history: usize,
    screen: MouseScreen,
    any_motion: bool,
    button_motion: bool,
}
impl Grid {
    pub fn new(binding: i64, frame_id: i64, f: &Frame, crop: u16) -> Self {
        Self {
            binding,
            frame_id,
            first: f.first,
            shift: f.shift as i64,
            history: f.history,
            rows: (f.rows.len() as i32).min(i32::from(f.size.rows) + i32::from(crop > 0)),
            cols: i32::from(f.size.cols),
            screen: MouseScreen {
                reports: f.modes.mouse,
                alternate: f.alternate,
            },
            any_motion: f.modes.any_motion,
            button_motion: f.modes.button_motion,
        }
    }
    /// Returns a column and a viewport-relative row.
    pub fn clamp(self, event: Pointer) -> (i32, i32) {
        (
            event.col.clamp(0, self.cols - 1),
            event.row.clamp(0, self.rows - 1),
        )
    }

    pub async fn gesture(
        self,
        session: &Session,
        serial: u64,
        at: Option<(i32, i32, Gesture)>,
    ) -> Result<Range> {
        if self.frame_id == 0 {
            return Err("changed");
        }
        let selected = match at {
            Some((row, col, action)) => {
                let cell = VtFrameCell {
                    binding: self.binding,
                    frame_id: self.frame_id,
                    row,
                    col,
                    first_row: self.first,
                    rows: self.rows,
                };
                let evidence = VtEvidence {
                    directories: vec![],
                    pane_lines: None,
                    basis: None,
                };
                selection::pointer(
                    session,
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
            None => selection::select_all(session, self.binding, serial).await,
        }
        .map_err(|_| "changed")?;
        let VtPress::Selected { held, .. } = selected else {
            return Err("changed");
        };
        geometry(session, self.binding, held).await
    }
}

pub fn request(session_id: String, binding: i64, frame: &Frame) -> VtFrameRequest {
    VtFrameRequest {
        session_id,
        binding,
        window_id: 1,
        first_row: frame.first,
        shift: Some(frame.shift as i64),
        extra_rows: frame
            .rows
            .len()
            .saturating_sub(usize::from(frame.size.rows)) as u32,
        base_id: 0,
        pending_id: 0,
        high_contrast: false,
        part: 0,
    }
}

pub struct Range {
    pub held: VtHeld,
    pub start: Point,
    pub end: Point,
    pub shift: i64,
}
pub async fn geometry(session: &Session, binding: i64, held: VtHeld) -> Result<Range> {
    session
        .turn(move |d| {
            let Outcome::Done((basis, spans)) = d
                .terminal()
                .selection_spans(binding, held.id, held.revision)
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

pub async fn selected(session: &Session, binding: i64, held: VtHeld) -> Result<String> {
    match selection::text(session, binding, held.id, held.revision).await {
        Ok(VtCopy::Text { text }) => Ok(text),
        Err(moke_vt::Error::Limit) => Err("too_large"),
        _ => Err("changed"),
    }
}

pub enum Dispatch {
    Ignore,
    History(i32),
    Arrows(Input),
    Report(Input),
    Click([Input; 2]),
    Begin(Gesture),
    Drag,
    Finish,
    Local(u8),
}

#[derive(Default)]
pub struct Motion {
    drag: bool,
    click: mouse::PendingClick,
    button: u8,
    wheel: i32,
}

impl Motion {
    pub fn cancel_click(&mut self) {
        self.click.cancel();
    }
    pub fn cancel_drag(&mut self) {
        self.drag = false;
    }
    /// Detaching a surface ends button gestures, but a partial wheel
    /// step belongs to the terminal that received it.
    pub fn cancel_buttons(&mut self) {
        self.cancel_drag();
        self.cancel_click();
        self.button = 0;
    }
    pub fn dragging(&self) -> bool {
        self.drag
    }
    pub fn route(
        &mut self,
        grid: Grid,
        p: Pointer,
        pane: Option<MousePane>,
        held: Option<VtHeld>,
        wheel_lines: impl FnOnce() -> i32,
    ) -> Dispatch {
        use PointerAction::{Down, Lost, Move, Smooth, Up};
        let (x, y) = grid.clamp(p);
        let cell = (x, y + grid.first);
        let shift = p.modifiers & 2 != 0;
        if !grid.screen.reports {
            self.button = 0;
        }
        let left = mouse::left_button(grid.screen, shift, pane);
        if p.action == Down && p.button == 1 {
            self.click.press(left, p.clicks.into(), cell);
        }
        let modifiers = if p.modifiers & 4 != 0 { 16 } else { 0 } | (p.modifiers & 8);
        let encode = |code: u8, pressed, steps| {
            Input::Encode(
                VtInput::Mouse {
                    button: code | modifiers,
                    x: x + 1,
                    y: y + 1,
                    pressed,
                },
                steps,
            )
        };
        if matches!(p.action, PointerAction::Wheel | Smooth) {
            let route = mouse::wheel(grid.screen, shift);
            let factor = if route == Wheel::Program {
                1
            } else {
                wheel_lines()
            };
            let units = p
                .lines
                .saturating_mul(if p.action == Smooth { 1 } else { 120 })
                .saturating_mul(factor);
            if route == Wheel::History {
                self.wheel = 0;
                return Dispatch::History(units);
            }
            self.wheel = self.wheel.saturating_add(units);
            let lines = (self.wheel / 120).clamp(-1024, 1024);
            self.wheel %= 120;
            if lines == 0 {
                return Dispatch::Ignore;
            }
            let steps = lines.unsigned_abs() as usize;
            if route == Wheel::Arrows {
                let key = if lines > 0 { "DPAD_UP" } else { "DPAD_DOWN" };
                return Dispatch::Arrows(Input::Encode(
                    VtInput::Physical {
                        key: key.into(),
                        modifiers: 0,
                    },
                    steps,
                ));
            }
            return Dispatch::Report(encode(if lines > 0 { 64 } else { 65 }, true, steps));
        }
        // The press owns its release even if a modifier changes during drag.
        let report = match p.action {
            Down if p.button == 1 => left == LeftButton::Program,
            _ if p.button == 1 => self.button != 0,
            _ => grid.screen.reports && (!shift || self.button != 0) && !self.drag,
        };
        if report {
            let button = match p.action {
                Down => {
                    self.button = p.button;
                    p.button.saturating_sub(1)
                }
                Up | Lost if self.button != 0 => std::mem::take(&mut self.button) - 1,
                Move if grid.any_motion || self.button != 0 && grid.button_motion => {
                    32 + if self.button == 0 { 3 } else { self.button - 1 }
                }
                _ => return Dispatch::Ignore,
            };
            return Dispatch::Report(encode(button, !matches!(p.action, Up | Lost), 1));
        }
        match p.action {
            Down if p.button == 1 => {
                let unit = match p.clicks {
                    2 => Granularity::Word,
                    3 => Granularity::Line,
                    _ => Granularity::Character,
                };
                self.drag = true;
                Dispatch::Begin(match (shift, held) {
                    (true, Some(h)) => Gesture::Shift { id: h.id },
                    _ => Gesture::Start(unit),
                })
            }
            Down => Dispatch::Local(p.button),
            Move => {
                self.click.moved(cell);
                if self.drag {
                    Dispatch::Drag
                } else {
                    Dispatch::Ignore
                }
            }
            Lost => {
                self.drag = false;
                self.click.cancel();
                Dispatch::Ignore
            }
            Up => {
                let dragged = std::mem::take(&mut self.drag);
                if self.click.release(cell) {
                    Dispatch::Click([true, false].map(|pressed| encode(0, pressed, 1)))
                } else if dragged {
                    Dispatch::Finish
                } else {
                    Dispatch::Ignore
                }
            }
            _ => Dispatch::Ignore,
        }
    }
}

/// The terminal tracks the first partially visible line. The renderer
/// translates the grid by the remaining fraction inside that line.
pub fn advance(first: i32, history: usize, cropped: i32, units: i32) -> (i32, i32) {
    let from_bottom = (-first * 120 - cropped)
        .saturating_add(units)
        .clamp(0, history as i32 * 120);
    let rows = (from_bottom + 119) / 120;
    (first + rows, rows * 120 - from_bottom)
}
pub fn crop_pixels(cropped: i32, height: u16) -> u16 {
    (cropped * i32::from(height) / 120) as u16
}
pub fn place(first: i32, history: usize, shift: i64, generation: i64, lines: i32) -> Option<Place> {
    let row = first.saturating_sub(lines).clamp(-(history as i32), 0);
    (row < 0).then_some(Place {
        history_generation: generation,
        position: shift + i64::from(row),
    })
}

#[cfg(test)]
mod tests;
