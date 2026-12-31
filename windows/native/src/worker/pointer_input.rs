// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::pointer::{Dispatch, PointerAction};
use moke_kernel::selection::Pointer as Gesture;

impl View {
    pub(super) async fn pointer(&mut self, p: Pointer, sequence: u32) -> Result<()> {
        let pane = self
            .link
            .as_ref()
            .and_then(|link| link.mouse_pane(self.pane_sample(), std::time::Instant::now()));
        self.point(p, sequence, pane).await
    }

    async fn report<const N: usize>(&self, inputs: [Input; N]) -> Result<()> {
        let link = self.link.clone();
        let sample = self.pane_sample();
        let Some(shell) = &self.shell else {
            return Ok(());
        };
        shell
            .report(inputs, move || {
                link.is_none_or(|l| l.ready_stage() == "ready" && l.pane_sample() == sample)
            })
            .await
    }

    pub(super) async fn point(
        &mut self,
        p: Pointer,
        sequence: u32,
        pane: Option<MousePane>,
    ) -> Result<()> {
        let (Some(frame), Some(shell)) = (&self.frame, &self.shell) else {
            return Ok(());
        };
        let crop = self.crop_pixels(frame);
        let grid = shell.grid(frame, crop);
        let g = frame.size;
        let x = p.x.saturating_sub(self.size.padding()) / i32::from(g.cell_width);
        let y =
            p.y.saturating_sub(self.size.px(10) as i32)
                .saturating_add(crop)
                / i32::from(g.cell_height);
        let event = pointer::Pointer {
            action: match p.action {
                0 => PointerAction::Move,
                1 => PointerAction::Down,
                2 => PointerAction::Up,
                3 => PointerAction::Smooth,
                4 => PointerAction::Lost,
                _ => return Ok(()),
            },
            col: x,
            row: y,
            button: p.button as u8,
            clicks: p.clicks.min(3) as u8,
            modifiers: ((p.modifiers & 28) >> 1) as u8,
            lines: p.delta,
        };
        let (x, y) = grid.clamp(event);
        match self
            .motion
            .route(grid, event, pane, self.held, || input::wheel_lines(g.rows))
        {
            Dispatch::Local(3) => {
                let action = if self.end.is_some() && !self.shared.auto_copy.load(Ordering::Acquire)
                {
                    Action::Copy { automatic: false }
                } else {
                    Action::Paste(sequence)
                };
                self.start_transfer(action, 0, Default::default()).await?;
            }
            Dispatch::Ignore | Dispatch::Local(_) => (),
            Dispatch::History(units) => {
                let (changed, cropped) = shell.scroll(units, self.cropped).await?;
                if changed {
                    self.cropped = cropped;
                    self.refresh().await?;
                }
            }
            Dispatch::Arrows(key) | Dispatch::Report(key) => self.report([key]).await?,
            Dispatch::Click(keys) => self.report(keys).await?,
            Dispatch::Begin(action) => self.gesture(Some((grid.first + y, x, action))).await?,
            Dispatch::Drag => {
                // WinUI repeats moves while captured outside the viewport.
                if p.y < 0 || p.y >= self.size.height as i32 {
                    self.scroll(if p.y < 0 { 1 } else { -1 }).await?;
                }
                let (Some(held), Some(frame)) = (self.held, &self.frame) else {
                    return Ok(());
                };
                let row = frame.first + y.min(frame.rows.len() as i32 - 1);
                if self.end.is_none()
                    && self
                        .anchor
                        .is_some_and(|m| m.point(frame) == Point { row, col: x as u16 })
                {
                    return Ok(());
                }
                self.gesture(Some((row, x, Gesture::Drag { id: held.id })))
                    .await?;
            }
            Dispatch::Finish => self.auto_copy().await?,
        }
        Ok(())
    }
}
