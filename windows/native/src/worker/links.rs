// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::graphics::Presented;
pub(super) use moke_desktop::pointer::links::Hover;
use moke_desktop::pointer::{Grid, PointerAction};
use moke_kernel::selection::Link;

/// Copy a link without touching the selection or a paste in progress.
pub(super) async fn copy(window: usize, url: String, cancel: Arc<AtomicBool>) -> Result<()> {
    let write = exchange(window, Some(url), cancel.clone(), 0, TEXT);
    match tokio::time::timeout(std::time::Duration::from_secs(2), write).await {
        Ok(result) => result.map(|_| ()),
        Err(_) => {
            cancel.store(true, Ordering::Release);
            Err("clipboard")
        }
    }
}

impl View {
    pub(super) fn crop_pixels(&self, frame: &Frame) -> i32 {
        self.cropped * i32::from(frame.size.cell_height) / 120
    }

    fn link_cell(&self, (x, y): (i32, i32)) -> Option<(i32, i32)> {
        let frame = self.frame.as_ref()?;
        let g = frame.size;
        let x = x.checked_sub(self.size.padding())?;
        let y = y.checked_sub(self.size.px(10) as i32)?;
        let h = i32::from(g.cell_height);
        if x < 0 || y < 0 || y >= h * i32::from(g.rows) {
            return None;
        }
        Some((
            x / i32::from(g.cell_width),
            (y + self.crop_pixels(frame)) / h,
        ))
    }

    async fn link(&self, point: (i32, i32)) -> Option<Link> {
        let cell = self.link_cell(point)?;
        let frame = self.frame.as_ref()?;
        let shell = self.shell.as_ref()?;
        Grid::new(
            crate::selection::BINDING,
            shell.published,
            frame,
            self.crop_pixels(frame) as u16,
        )
        .link(&shell.session, cell)
        .await
    }

    /// The link in the picture that was on screen, or none if the view has changed since.
    pub(super) async fn drawn_link(&self, point: (i32, i32), drawn: Presented) -> Option<Link> {
        let frame = self.frame.as_ref()?;
        if !drawn.matches(frame, self.crop_pixels(frame), self.size, self.generation) {
            return None;
        }
        self.link(point).await
    }

    pub(super) async fn refresh_hover(&mut self) {
        if let Some(point) = self.hover.point {
            let link = self.link(point).await;
            self.hover.update(link);
        }
    }

    pub(super) async fn panel_pointer(
        &mut self,
        p: Pointer,
        sequence: u32,
        drawn: Presented,
    ) -> Result<()> {
        let action = match p.action {
            0 => PointerAction::Move,
            1 => PointerAction::Down,
            2 => PointerAction::Up,
            4 => PointerAction::Lost,
            5 => {
                let point = (p.modifiers & 8 != 0 && self.window != 0).then_some((p.x, p.y));
                let old = self.hover.point;
                self.hover.point = point;
                if point.is_none() {
                    if self.hover.update(None) {
                        self.paint();
                    }
                } else if old.and_then(|p| self.link_cell(p))
                    != point.and_then(|p| self.link_cell(p))
                {
                    self.refresh_hover().await;
                    self.paint();
                }
                return Ok(());
            }
            _ => return self.pointer(p, sequence).await,
        };
        if self.hover.consume(action, p.button as u8) {
            return Ok(());
        }
        if matches!(action, PointerAction::Down) && p.button == 1 && p.modifiers & 28 == 8 {
            let link = self.drawn_link((p.x, p.y), drawn).await;
            if !self.revoked.load(Ordering::Acquire)
                && let Some(url) = self.hover.press(link)
            {
                self.shared
                    .events
                    .notify(self.id, "openLink", Value::String(url));
                return Ok(());
            }
        }
        self.pointer(p, sequence).await
    }
}
