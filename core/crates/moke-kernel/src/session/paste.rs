// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Prepare terminal text once. A decision authorizes only that text on
//! that session, with the input modes and visibility it was prepared for.
use super::*;
use moke_vt::engine::{VtExtraKey, VtInput};
use std::sync::atomic::AtomicBool;
use zeroize::Zeroizing;

const OPEN: &str = "\x1b[200~";
const CLOSE: &str = "\x1b[201~";

pub struct Paste {
    session: Session,
    expected: Context,
    revision: i64,
    encoded: Zeroizing<String>,
}

pub struct PastePreview {
    pub lines: usize,
    pub first: Vec<String>,
}

impl Session {
    /// Run on the original session even when the transfer's future was
    /// dropped. The opener may have reached the writer before cancellation.
    pub async fn end_paste(
        &self,
        cancelled: Arc<AtomicBool>,
        opened: Arc<AtomicBool>,
        revision: i64,
    ) -> InputResult {
        cancelled.store(true, Ordering::Release);
        self.turn(move |d| {
            if d.insert
                .as_ref()
                .and_then(|i| i.paste.as_ref())
                .is_some_and(|p| Arc::ptr_eq(&p.cancelled, &cancelled))
                && let Some(queued) = d.insert.take()
            {
                d.queue.withdraw_paste(d.context);
                let _ = queued.receipt.send(InputResult::Stale);
            }
            if opened.swap(false, Ordering::AcqRel)
                && d.encoding_revision() == revision
                && d.stage == Stage::Ready
                && d.context.sample == *d.pane.lock().unwrap()
            {
                d.input(Input::Bytes(CLOSE.into()), Source::User)
            } else {
                InputResult::Accepted
            }
        })
        .await
        .unwrap_or(InputResult::Closed)
    }

    /// The caller retains the returned value until the user decides.
    pub async fn prepare_paste(
        &self,
        mut text: String,
        revision: i64,
        expected: Context,
    ) -> Result<Paste, InputResult> {
        // A terminal may interpret other C0 bytes as editing commands.
        text.retain(|c| matches!(c, '\t' | '\r' | '\n') || !c.is_control());
        if text.is_empty() {
            return Err(InputResult::Stale);
        }
        let encoded = self
            .turn(move |d| {
                if d.stage != Stage::Ready
                    || !expected.visible
                    || d.context != expected
                    || expected.sample != *d.pane.lock().unwrap()
                {
                    return None;
                }
                d.terminal()
                    .encode_input(revision, VtInput::Paste { text })
                    .ok()
                    .flatten()
            })
            .await
            .map_err(|_| InputResult::Closed)?
            .ok_or(InputResult::Stale)?;
        Ok(Paste {
            session: self.clone(),
            expected,
            revision,
            encoded: Zeroizing::new(String::from_utf8(encoded).map_err(|_| InputResult::Stale)?),
        })
    }
}

impl Paste {
    // The encoder strips embedded escape characters before adding its own.
    fn bracketed(&self) -> bool {
        self.encoded.starts_with(OPEN) && self.encoded.ends_with(CLOSE)
    }

    /// No preview is necessary for bracketed input or a single line with
    /// no return. A final return submits the last line, even an empty one.
    pub fn preview(&self) -> Option<PastePreview> {
        if self.bracketed() || !self.encoded.contains('\r') {
            return None;
        }
        let rows = self.encoded.split_terminator('\r');
        let first = rows
            .clone()
            .take(3)
            .map(|row| {
                let mut chars = row.chars().map(|c| match c {
                    '\u{61c}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}' => '\u{fffd}',
                    _ => c,
                });
                let mut sample: String = chars.by_ref().take(160).collect();
                if chars.next().is_some() {
                    sample.push('…');
                }
                sample
            })
            .collect();
        Some(PastePreview {
            lines: rows.count(),
            first,
        })
    }

    /// Consume after approval. Short bracketed pastes are one write. For
    /// longer ones the owner must close the bracket on completion or abort
    /// if the writer took the opener. Never split a scalar or a delimiter.
    pub async fn send(
        self,
        cancelled: Arc<AtomicBool>,
        revoked: Arc<AtomicBool>,
        opened: Arc<AtomicBool>,
    ) -> InputResult {
        const PART: usize = 2048;
        let split = self.encoded.len() > PART && self.bracketed();
        let mut rest = if split {
            &self.encoded[..self.encoded.len() - CLOSE.len()]
        } else {
            &self.encoded
        };
        let mut first = true;
        while !rest.is_empty() {
            let (part, next) = rest.split_at(rest.floor_char_boundary(PART));
            let key = VtExtraKey::Macro {
                bytes: part.as_bytes().to_vec(),
            };
            let guard = Guard {
                revision: self.revision,
                cancelled: cancelled.clone(),
                revoked: revoked.clone(),
                opener: (first && split).then(|| opened.clone()),
            };
            let (tx, rx) = oneshot::channel();
            let expected = self.expected;
            if self
                .session
                .turn(move |d| {
                    if !guard.current(d) {
                        let _ = tx.send(InputResult::Stale);
                        return;
                    }
                    if d.insert.is_some() {
                        let _ = tx.send(InputResult::Busy);
                        return;
                    }
                    if first {
                        let _ = d.terminal().read_from(None);
                    }
                    d.insert(VtInput::Extra { key, modifiers: 0 }, expected, tx);
                    if let Some(insert) = &mut d.insert {
                        insert.paste = Some(guard);
                    }
                })
                .await
                .is_err()
            {
                return InputResult::Closed;
            }
            match rx.await.unwrap_or(InputResult::Closed) {
                InputResult::Accepted => (),
                other => return other,
            }
            first = false;
            rest = next;
            if !rest.is_empty() {
                tokio::time::sleep(Duration::from_millis(4)).await;
            }
        }
        InputResult::Accepted
    }
}

pub(super) struct Guard {
    revision: i64,
    cancelled: Arc<AtomicBool>,
    revoked: Arc<AtomicBool>,
    pub(super) opener: Option<Arc<AtomicBool>>,
}
impl Guard {
    pub(super) fn current(&self, d: &Display) -> bool {
        d.stage == Stage::Ready
            && d.encoding_revision() == self.revision
            && !self.cancelled.load(Ordering::Acquire)
            && !self.revoked.load(Ordering::Acquire)
    }
}
