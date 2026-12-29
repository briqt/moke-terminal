// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::graphics::Presented;
use moke_kernel::selection::{OpenLink, VtFrameCell, link_at};

#[derive(Default)]
pub(super) struct Hover {
    point: Option<(i32, i32)>,
    pub spans: Arc<[moke_vt::Span]>,
    pressed: bool,
}

#[derive(Debug, PartialEq)]
enum Route {
    Hover,
    CheckLink,
    FinishClick,
    Pass,
}

// Translate panel messages before ordinary selection and mouse routing.
// Only a confirmed link takes ownership of a left click.
fn route(p: Pointer, pressed: bool) -> Route {
    match (p.action, p.button) {
        (5, _) => Route::Hover,
        (1, 1) if p.modifiers & 28 == 8 => Route::CheckLink,
        (0 | 2 | 4, 1) if pressed => Route::FinishClick,
        _ => Route::Pass,
    }
}

impl View {
    pub(super) fn crop_pixels(&self, frame: &Frame) -> i32 {
        i32::from(crop_pixels(self.cropped, frame.size.cell_height))
    }

    fn link_cell(&self, (x, y): (i32, i32)) -> Option<VtFrameCell> {
        let frame = self.frame.as_ref()?;
        let shell = self.shell.as_ref()?;
        let g = frame.size;
        let x = x.checked_sub(self.size.padding())?;
        let y = y.checked_sub(self.size.px(10) as i32)?;
        let h = i32::from(g.cell_height);
        let crop = self.crop_pixels(frame);
        let col = x / i32::from(g.cell_width);
        if shell.published == 0
            || x < 0
            || y < 0
            || col >= g.cols.into()
            || y >= h * i32::from(g.rows)
        {
            return None;
        }
        Some(VtFrameCell {
            binding: crate::selection::BINDING,
            frame_id: shell.published,
            first_row: frame.first,
            rows: i32::from(g.rows) + i32::from(crop > 0),
            row: frame.first + (y + crop) / h,
            col,
        })
    }

    async fn link(&self, point: (i32, i32)) -> Option<OpenLink> {
        let cell = self.link_cell(point)?;
        link_at(&self.shell.as_ref()?.session, cell).await.ok()?
    }

    pub(super) async fn refresh_hover(&mut self) {
        if let Some(point) = self.hover.point {
            self.hover.spans = self
                .link(point)
                .await
                .map(|l| l.spans.into())
                .unwrap_or_default();
        }
    }

    pub(super) async fn panel_pointer(
        &mut self,
        p: Pointer,
        sequence: u32,
        drawn: Presented,
    ) -> Result<()> {
        match route(p, self.hover.pressed) {
            Route::Hover => {
                let point = (p.modifiers & 8 != 0 && self.window != 0).then_some((p.x, p.y));
                let key = |pos: Option<(i32, i32)>| {
                    pos.and_then(|at| self.link_cell(at))
                        .map(|c| (c.row, c.col))
                };
                let changed = key(self.hover.point) != key(point)
                    || (point.is_none() && !self.hover.spans.is_empty());
                self.hover.point = point;
                if point.is_none() {
                    self.hover.spans = Arc::default();
                } else if changed {
                    self.refresh_hover().await;
                }
                if changed {
                    self.paint();
                }
                return Ok(());
            }
            Route::CheckLink => {
                if self.frame.as_ref().is_some_and(|f| {
                    drawn.matches(f, self.crop_pixels(f), self.size, self.generation)
                }) && let Some(link) = self.link((p.x, p.y)).await
                    && !self.revoked.load(Ordering::Acquire)
                {
                    self.hover.pressed = true;
                    self.shared
                        .events
                        .notify(self.id, "openLink", Value::String(link.url));
                    return Ok(());
                }
            }
            Route::FinishClick => {
                if p.action != 0 {
                    self.hover.pressed = false;
                }
                return Ok(());
            }
            Route::Pass => {}
        }
        self.pointer(p, sequence).await
    }
}
