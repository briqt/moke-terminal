// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Files,
    Image,
}

/// Query formats in preference order. Do not materialize local resources
/// for a connection which accepts only text.
pub fn preferred(local: bool, mut available: impl FnMut(Format) -> bool) -> Option<Format> {
    [Format::Text, Format::Files, Format::Image]
        .into_iter()
        .find(|&f| (local || f == Format::Text) && available(f))
}

use std::sync::atomic::{AtomicBool, Ordering};

/// User requests and best-effort program writes have separate bounds.
/// The system clipboard sequence is sampled before any wait and checked
/// again while the platform owns the clipboard.
#[derive(Default)]
pub struct Clipboard {
    user: AtomicBool,
    program: AtomicBool,
}

pub struct Claim<'a> {
    slot: &'a AtomicBool,
    user: &'a AtomicBool,
    program_sequence: Option<u32>,
}

impl Clipboard {
    pub fn claim(&self, program_sequence: Option<u32>) -> Option<Claim<'_>> {
        let slot = if program_sequence.is_some() {
            &self.program
        } else {
            &self.user
        };
        if program_sequence == Some(0)
            || program_sequence.is_some() && self.user.load(Ordering::Acquire)
            || slot.swap(true, Ordering::AcqRel)
        {
            return None;
        }
        Some(Claim {
            slot,
            user: &self.user,
            program_sequence,
        })
    }
}

impl Claim<'_> {
    pub fn current(&self, sequence: u32) -> bool {
        self.program_sequence
            .is_none_or(|original| original == sequence && !self.user.load(Ordering::Acquire))
    }
}
impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.slot.store(false, Ordering::Release);
    }
}

#[test]
fn mixed_clipboard_prefers_text_and_never_probes_remote_attachments() {
    use Format::*;
    for (offered, expected) in [
        (&[Image, Text][..], Some(Text)),
        (&[Image, Files], Some(Files)),
        (&[Image], Some(Image)),
        (&[], None),
    ] {
        assert_eq!(preferred(true, |f| offered.contains(&f)), expected);
        let remote = preferred(false, |f| {
            assert_eq!(f, Text);
            offered.contains(&f)
        });
        assert_eq!(remote, expected.filter(|f| *f == Text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_pending_program_write_yields_to_user_operations_and_new_clipboard_content() {
        let clipboard = Clipboard::default();
        let pending = clipboard.claim(Some(7)).unwrap();
        assert!(pending.current(7));
        assert!(clipboard.claim(Some(7)).is_none());
        let user = clipboard
            .claim(None)
            .expect("program must not reserve the user's slot");
        assert!(!pending.current(7));
        assert!(user.current(8));
        drop(user);
        assert!(!pending.current(8));
        drop(pending);
        assert!(clipboard.claim(Some(0)).is_none());
        let _user = clipboard.claim(None).unwrap();
        assert!(clipboard.claim(Some(8)).is_none());
    }
}
