// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

pub mod osc52 {
    pub use crate::osc52::*;
}

/// Bound peak memory for decoding and converting one picture.
pub const MAX_PIXELS: usize = 75_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Files,
    Image,
}

/// What the programs in a terminal can do with a file of this computer.
#[derive(Clone)]
pub enum Target {
    /// They read it, by its path in this shell.
    Local(crate::local_shell::PasteShell),
    /// It has to be sent to them first.
    Remote,
    /// Nothing. The code says why.
    Text(&'static str),
}

/// Query formats in preference order: text, even beside a picture of it.
pub fn preferred(mut available: impl FnMut(Format) -> bool) -> Option<Format> {
    [Format::Text, Format::Files, Format::Image]
        .into_iter()
        .find(|&f| available(f))
}

use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use zeroize::Zeroizing;

/// A user action has its own slot. Program writes share a single worker
/// and at most one waiting value. Never hold this lock across platform I/O.
#[derive(Default)]
pub struct Clipboard(Mutex<State>);

#[derive(Default)]
struct State {
    user: bool,
    running: bool,
    committing: bool,
    sequence: u32,
    generation: u64,
    pending: Option<Write>,
}

/// Captured before awaiting the originating session's visibility check.
pub struct Sample(u64);

struct Write {
    window: usize,
    text: Zeroizing<String>,
    cancel: Arc<AtomicBool>,
    owner: Weak<()>,
    sample: Sample,
}

impl Write {
    fn live(&self) -> bool {
        !self.cancel.load(Ordering::Acquire) && self.owner.strong_count() != 0
    }
}

pub struct User<'a>(&'a Clipboard);

impl Drop for User<'_> {
    fn drop(&mut self) {
        self.0.lock().user = false;
    }
}

pub struct Writer<'a> {
    clipboard: &'a Clipboard,
    write: Option<Write>,
}

impl Clipboard {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn user(&self) -> Option<User<'_>> {
        let mut state = self.lock();
        if state.user {
            return None;
        }
        state.user = true;
        state.committing = false;
        state.generation = state.generation.wrapping_add(1);
        state.pending = None;
        Some(User(self))
    }

    pub fn sample(&self, sequence: impl FnOnce() -> u32) -> Option<Sample> {
        let mut state = self.lock();
        if state.user {
            return None;
        }
        let sequence = sequence();
        if sequence == 0 {
            return None;
        }
        // During EmptyClipboard/SetClipboardData the visible sequence can
        // already be different. Only the writer can confirm that transition.
        if !state.committing && sequence != state.sequence {
            state.sequence = sequence;
            state.generation = state.generation.wrapping_add(1);
            state.pending = None;
        }
        Some(Sample(state.generation))
    }

    pub fn offer(
        &self,
        sample: Sample,
        window: usize,
        text: &str,
        cancel: Arc<AtomicBool>,
        owner: Weak<()>,
    ) -> Option<Writer<'_>> {
        let write = Write {
            window,
            text: Zeroizing::new(text.to_owned()),
            cancel,
            owner,
            sample,
        };
        let mut state = self.lock();
        if window == 0 || !write.live() || state.user || state.generation != write.sample.0 {
            return None;
        }
        if state.running {
            state.pending = Some(write);
            return None;
        }
        state.running = true;
        Some(Writer {
            clipboard: self,
            write: Some(write),
        })
    }

    pub fn discard_revoked(&self) {
        let mut state = self.lock();
        if state.pending.as_ref().is_some_and(|w| !w.live()) {
            state.pending = None;
        }
    }
}

impl Writer<'_> {
    pub fn window(&self) -> usize {
        self.write.as_ref().unwrap().window
    }
    pub fn text(&self) -> &str {
        &self.write.as_ref().unwrap().text
    }
    fn allowed(&self, state: &State, sequence: u32) -> bool {
        self.write.as_ref().is_some_and(|w| {
            w.live() && !state.user && w.sample.0 == state.generation && sequence == state.sequence
        })
    }
    pub fn current(&self, sequence: u32) -> bool {
        self.allowed(&self.clipboard.lock(), sequence)
    }
    /// Called while the platform clipboard is open, immediately before mutation.
    pub fn begin(&self, sequence: u32) -> bool {
        let mut state = self.clipboard.lock();
        if !self.allowed(&state, sequence) {
            return false;
        }
        state.committing = true;
        true
    }
    /// Only advance the expected sequence for a change made by this worker.
    /// If nothing changed, the next request must still match its sample.
    pub fn advance(&mut self, owned_sequence: Option<u32>) -> bool {
        let done = self.write.take().unwrap();
        let mut state = self.clipboard.lock();
        if state.committing
            && state.generation == done.sample.0
            && let Some(sequence) = owned_sequence.filter(|v| *v != 0)
        {
            state.sequence = sequence;
        }
        state.committing = false;
        self.write = state
            .pending
            .take()
            .filter(|w| w.live() && w.sample.0 == state.generation);
        state.running = self.write.is_some();
        state.running
    }
}

impl Drop for Writer<'_> {
    fn drop(&mut self) {
        // Spawning the worker can fail. An already drained worker must
        // never reset a new one that started in the meantime.
        if self.write.is_some() {
            let mut state = self.clipboard.lock();
            state.pending = None;
            state.committing = false;
            state.running = false;
        }
    }
}

#[test]
fn a_mixed_clipboard_prefers_text_and_an_unknown_one_offers_nothing() {
    use Format::*;
    for (offered, expected) in [
        (&[Image, Text][..], Some(Text)),
        (&[Image, Files], Some(Files)),
        (&[Image], Some(Image)),
        (&[], None),
    ] {
        assert_eq!(preferred(|f| offered.contains(&f)), expected);
    }
}

#[cfg(test)]
mod tests;
