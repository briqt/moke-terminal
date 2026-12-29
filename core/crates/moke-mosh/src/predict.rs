// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Display-only local echo. The transport supplies a send interval and a
//! lower bound on the input visible in the latest peer screen.
use crate::Grid;
use std::time::Duration;

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Autofill and a fresh stream reset are used only in the engine tests"
    )
)]
mod echo {
    include!("predict/echo.rs");

    impl<S: Copy + PartialEq> super::Predictor<S> {
        /// Number of bytes the predictor has seen leave for the peer.
        pub fn sent(&self) -> u64 {
            self.0.sent
        }
    }
}
mod line;
#[cfg(test)]
mod tests;

use echo::{Echo, Source};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub row: u16,
    pub col: u16,
}

/// What a cell of the peer's screen holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    /// Nothing, or a space.
    Blank,
    /// One character in one column.
    Char(char),
    /// Half of a wide glyph, or more than one character.
    Other,
}

/// The screen as the peer sent it, without any guess.
pub trait Screen {
    type Style: Copy + PartialEq;
    fn grid(&self) -> Grid;
    fn cursor(&self) -> Position;
    /// The style of what the program prints next.
    fn pen(&self) -> Self::Style;
    /// Asked only for positions within the grid.
    fn cell(&self, at: Position) -> (Glyph, Self::Style);
}

/// One cell to draw in place of the peer's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowCell<S> {
    pub at: Position,
    /// Nothing shows a blank.
    pub text: Option<char>,
    pub style: S,
    /// Tell the user that the peer has not confirmed it.
    pub underline: bool,
}

/// Where the display differs from the peer's screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shadow<S> {
    pub cursor: Option<Position>,
    /// By row, then column, each position once.
    pub cells: Vec<ShadowCell<S>>,
}

#[derive(Clone, Copy)]
struct Link {
    round_trip: Duration,
}

/// Local edits on the current peer line, independent of terminal history.
pub struct Predictor<S: Copy + PartialEq>(Echo<S>);

impl<S: Copy + PartialEq> Default for Predictor<S> {
    fn default() -> Self {
        Self(Echo::new())
    }
}

impl<S: Copy + PartialEq> Predictor<S> {
    /// A key has left for the peer, ending at this cumulative byte count.
    pub fn typed(
        &mut self,
        bytes: &[u8],
        end: u64,
        now: Duration,
        screen: &impl Screen<Style = S>,
    ) {
        self.0.send(now, end, Source::Key, bytes, screen);
    }

    /// Pasted or generated text must never supply an echo.
    pub fn pasted(
        &mut self,
        bytes: &[u8],
        end: u64,
        now: Duration,
        screen: &impl Screen<Style = S>,
    ) {
        self.0.send(now, end, Source::Paste, bytes, screen);
    }

    /// Account for a write that cannot prove an echo or extend an edit.
    /// Its bytes are counted, never interpreted as keyboard input.
    pub fn opaque(
        &mut self,
        bytes: &[u8],
        end: u64,
        now: Duration,
        screen: &impl Screen<Style = S>,
    ) {
        self.0.send(now, end, Source::Macro, bytes, screen);
    }

    /// A pointer action or a change of pane interrupts the current edit.
    pub fn part(&mut self) {
        self.0.interrupt(Duration::ZERO);
    }

    /// Resetting the screen does not start another input stream or end
    /// an answer the user is still typing.
    pub fn clear(&mut self) {
        self.part();
    }

    pub fn shown(
        &mut self,
        echoed: u64,
        interval_ms: u64,
        now: Duration,
        screen: &impl Screen<Style = S>,
    ) {
        // The transport rounds half the smoothed round trip up, then clamps
        // it to 20..250 ms. Use the midpoint within each bucket and a
        // conservative delay for a saturated slow link.
        let ms = match interval_ms {
            ..=20 => 40,
            250.. => 600,
            n => 2 * n - 1,
        };
        self.0.link(
            now,
            Link {
                round_trip: Duration::from_millis(ms),
            },
        );
        let raw = self.waits().then_some(screen as &dyn Screen<Style = S>);
        self.0.frame(now, echoed, raw);
    }

    pub fn waits(&self) -> bool {
        self.0.waiting()
    }

    pub fn expire(&mut self, now: Duration) {
        self.0.tick(now);
    }

    pub fn due(&self) -> Option<Duration> {
        self.0.deadline()
    }

    pub fn shadow(&self, _screen: &impl Screen<Style = S>) -> Shadow<S> {
        self.0.shadow().clone()
    }
}
