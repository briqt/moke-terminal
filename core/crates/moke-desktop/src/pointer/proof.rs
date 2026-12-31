// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::rules::{InputResult, Source};
use moke_vt::engine::{VtFrameStamp, VtScrollMode};

/// The screen and input mode observed by the pointer. All validation and
/// mutation runs in the same session turn, including successive wheel deltas.
#[derive(Clone)]
pub struct Proof {
    pub stamp: VtFrameStamp,
    pub generation: i64,
    pub epoch: u64,
}

impl Proof {
    fn check(&self, t: &moke_vt::Terminal) -> Result<()> {
        if t.grid_epoch() != self.epoch {
            return Err("stale");
        }
        t.scroll_route(
            &self.stamp,
            self.generation,
            VtScrollMode::Smart,
            false,
            true,
        )
        .map(|_| ())
        .map_err(|_| "stale")
    }

    pub async fn scroll(&self, session: &Session, crop: i32, units: i32) -> Result<(bool, i32)> {
        let proof = self.clone();
        session
            .turn(move |d| {
                let t = d.terminal();
                proof.check(t)?;
                let first = t.reading().map_or(0, |r| r.row.min(0));
                let history = t.history().map_err(|_| "scroll")?;
                let (lines, cropped) =
                    advance(first, history, if first == 0 { 0 } else { crop }, units);
                if lines != 0 {
                    let basis = t.cursor_anchor().map_err(|_| "scroll")?.basis;
                    t.read_from(place(
                        first,
                        history,
                        basis.shift,
                        basis.history_generation,
                        lines,
                    ))
                    .map_err(|_| "scroll")?;
                }
                Ok((lines != 0 || crop != cropped, cropped))
            })
            .await
            .map_err(|_| "closed")?
    }

    pub async fn report<const N: usize>(
        &self,
        session: &Session,
        token: u64,
        valid: impl FnOnce() -> bool + Send + 'static,
        inputs: [Input; N],
    ) -> Result<()> {
        let proof = self.clone();
        session
            .turn(move |d| {
                proof.check(d.terminal())?;
                if !valid() {
                    return Err("stale");
                }
                for input in inputs {
                    match d.typed(0, input, Source::Scroll(token, proof.generation)) {
                        InputResult::Accepted => (),
                        InputResult::Busy => return Err("busy"),
                        _ => return Err("stale"),
                    }
                }
                Ok(())
            })
            .await
            .map_err(|_| "closed")?
    }
}
