// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Prepare terminal text once. A decision authorizes only that text on
//! that session, in the place it was prepared for. Whether the program takes
//! a paste as a whole can change at any time, so that is only decided as the
//! text leaves, together with the writer.
use super::*;
use moke_vt::engine::VtInput;
use std::sync::{OnceLock, atomic::AtomicBool};
use zeroize::Zeroizing;

const OPEN: &str = "\x1b[200~";
const CLOSE: &str = "\x1b[201~";

pub struct Paste {
    session: Session,
    expected: Context,
    /// What the program gets, without the brackets around it.
    text: Zeroizing<String>,
    /// Whether each line of it would be a command, as far as is known.
    asks: bool,
    approved: bool,
}

/// Why not all of a paste was sent.
pub enum Unsent {
    /// Nothing was. The program now takes each line as a command, which the
    /// user has to agree to first.
    Asks(Box<Paste>),
    /// The program stopped taking the paste as a whole in the middle of it.
    Interrupted,
    Refused(InputResult),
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
    ) -> InputResult {
        cancelled.store(true, Ordering::Release);
        self.turn(move |d| {
            if d.insert
                .as_ref()
                .and_then(|i| i.paste.as_ref())
                .is_some_and(|p| p.cancelled_by(&cancelled))
                && let Some(queued) = d.insert.take()
            {
                d.queue.withdraw_paste(d.context);
                let _ = queued.receipt.send(InputResult::Stale);
            }
            if opened.swap(false, Ordering::AcqRel) {
                d.queue.finish_paste();
            }
            InputResult::Accepted
        })
        .await
        .unwrap_or(InputResult::Closed)
    }

    /// The caller retains the returned value until the user decides.
    pub async fn prepare_paste(
        &self,
        mut text: String,
        expected: Context,
    ) -> Result<Paste, InputResult> {
        // A terminal may interpret other C0 bytes as editing commands.
        text.retain(|c| matches!(c, '\t' | '\r' | '\n') || !c.is_control());
        if text.is_empty() {
            return Err(InputResult::Stale);
        }
        let text = self
            .turn(move |d| {
                if d.stage != Stage::Ready
                    || !expected.visible
                    || d.context != expected
                    || expected.sample != d.place.lock().unwrap().pane
                {
                    return None;
                }
                let revision = d.encoding_revision();
                d.terminal()
                    .encode_input(revision, VtInput::Paste { text })
                    .ok()
                    .flatten()
            })
            .await
            .map_err(|_| InputResult::Closed)?
            .ok_or(InputResult::Stale)?;
        let encoded = Zeroizing::new(String::from_utf8(text).map_err(|_| InputResult::Stale)?);
        // The encoder strips embedded escape characters before adding its own.
        let whole = encoded
            .strip_prefix(OPEN)
            .and_then(|text| text.strip_suffix(CLOSE));
        let text = Zeroizing::new(whole.unwrap_or(&encoded).to_owned());
        Ok(Paste {
            session: self.clone(),
            expected,
            asks: whole.is_none() && text.contains('\r'),
            approved: false,
            text,
        })
    }
}

impl Paste {
    /// The user saw the preview and agreed to each of its lines.
    pub fn approve(mut self) -> Self {
        self.approved = true;
        self
    }

    /// No preview is necessary for bracketed input or a single line with
    /// no return. A final return submits the last line, even an empty one.
    pub fn preview(&self) -> Option<PastePreview> {
        if !self.asks || self.approved {
            return None;
        }
        let rows = self.text.split_terminator('\r');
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

    /// Consume after approval. Short pastes are one write. For longer ones
    /// the owner must close the bracket on completion or abort if the writer
    /// took the opener. Never split a scalar or a delimiter.
    pub async fn send(
        mut self,
        cancelled: Arc<AtomicBool>,
        revoked: Arc<AtomicBool>,
        opened: Arc<AtomicBool>,
    ) -> Result<(), Unsent> {
        const PART: usize = 2048;
        let refusal = Arc::new(OnceLock::new());
        let (mut sent, length) = (0, self.text.len());
        while sent < length {
            let rest = &self.text[sent..];
            let part = &rest[..rest.floor_char_boundary(PART)];
            let first = sent == 0;
            sent += part.len();
            let input = Input::Bytes(part.as_bytes().to_vec());
            let guard = Guard {
                cancelled: cancelled.clone(),
                revoked: revoked.clone(),
                refusal: refusal.clone(),
                opener: first.then(|| Opener {
                    commands: !self.approved && self.text.contains('\r'),
                    rest: (sent < length).then(|| opened.clone()),
                }),
            };
            let opened = opened.clone();
            let (tx, rx) = oneshot::channel();
            let expected = self.expected;
            if self
                .session
                .turn(move |d| {
                    if !guard.current(d) {
                        let _ = tx.send(InputResult::Stale);
                        return;
                    }
                    let open = !first && opened.load(Ordering::Acquire);
                    if d.insert.is_some() || d.queue.paste_open() != open {
                        let _ = tx.send(InputResult::Busy);
                        return;
                    }
                    if first {
                        let _ = d.terminal().read_from(None);
                    }
                    d.queue_insert(input, expected, tx, Some(guard));
                })
                .await
                .is_err()
            {
                return Err(Unsent::Refused(InputResult::Closed));
            }
            match rx.await.unwrap_or(InputResult::Closed) {
                InputResult::Accepted => (),
                other => {
                    return Err(match refusal.get() {
                        Some(Refusal::Commands) => {
                            self.asks = true;
                            Unsent::Asks(self.into())
                        }
                        Some(Refusal::Closed) => Unsent::Interrupted,
                        None => Unsent::Refused(other),
                    });
                }
            }
            if sent < length {
                tokio::time::sleep(Duration::from_millis(4)).await;
            }
        }
        Ok(())
    }
}

/// The program is still there, but does not take this part as it is.
enum Refusal {
    Commands,
    Closed,
}

/// What only the first part of a paste has to settle.
struct Opener {
    /// Each line would be a command without the brackets, and nobody agreed to that.
    commands: bool,
    /// More parts follow. The bracket then stays open, which this tells the owner.
    rest: Option<Arc<AtomicBool>>,
}

pub(super) struct Guard {
    cancelled: Arc<AtomicBool>,
    revoked: Arc<AtomicBool>,
    refusal: Arc<OnceLock<Refusal>>,
    opener: Option<Opener>,
}
impl Guard {
    pub(super) fn cancelled_by(&self, cancelled: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.cancelled, cancelled)
    }

    /// Whether this part can leave the bracket open behind it.
    pub(super) fn opens(&self) -> bool {
        self.opener.as_ref().is_some_and(|o| o.rest.is_some())
    }

    fn current(&self, d: &Display) -> bool {
        d.stage == Stage::Ready
            && !self.cancelled.load(Ordering::Acquire)
            && !self.revoked.load(Ordering::Acquire)
    }

    /// Asked as the part leaves. Other modes do not change what a paste means. An open bracket
    /// belongs to the one request of the program that it was opened for.
    pub(super) fn admits(&self, d: &Display) -> bool {
        if !self.current(d) {
            return false;
        }
        let asked = d.terminal.paste_request();
        let refusal = match &self.opener {
            Some(opener) if asked.is_none() && opener.commands => Refusal::Commands,
            None if d.queue.paste_abandoned(asked) => Refusal::Closed,
            _ => return true,
        };
        let _ = self.refusal.set(refusal);
        false
    }

    /// Adds the brackets that the program asks for now to the part that leaves.
    pub(super) fn enclose(self, d: &mut Display, text: &mut Vec<u8>, sample: u64) {
        let Some((opener, request)) = self.opener.zip(d.terminal.paste_request()) else {
            return;
        };
        text.splice(..0, OPEN.bytes());
        if let Some(opened) = opener.rest {
            d.queue.reserve_paste_end(sample, request);
            opened.store(true, Ordering::Release);
        } else {
            text.extend(CLOSE.bytes());
        }
    }
}
