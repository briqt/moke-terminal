// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::Link;
use super::line::{Area, Key, Line, WIDTH};
use crate::{Screen, Shadow};
use std::{collections::VecDeque, time::Duration};
use zeroize::Zeroize;

const CAPACITY: usize = 34;
const ENABLE: Duration = Duration::from_millis(60);
const DISABLE: Duration = Duration::from_millis(40);
// The peer holds its report of an echo for 50 ms. The rest is jitter.
const SLACK: Duration = Duration::from_millis(100);
const MAX_WAIT: Duration = Duration::from_millis(1500);

/// Provenance of a single write to the peer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Key,
    Paste,
    Macro,
}

struct Operation {
    end: u64,
    warn: Duration,
    key: Key,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Proof {
    remaining: usize,
    started: bool,
    witness: Option<u64>,
}

impl Proof {
    fn observe(&mut self, end: u64) {
        if self.remaining > 0 {
            self.started = true;
            self.remaining -= 1;
            if self.remaining == 0 {
                self.witness = Some(end);
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Tracking,
    // An opaque operation must have reached the application before sampling.
    Wait(u64),
    // Up to 'skip' keys may already be in the sample.
    Sample {
        sent: u64,
        skip: usize,
    },
}

struct Hit {
    count: usize,
    area: Area,
    proof: Proof,
    first_new: Option<u64>,
}

// An opaque write ends prediction but does not contradict a displayed edit.
// Keep it only while the peer is still traversing the known prefix.
struct PendingLine<S> {
    boundary: u64,
    base: Line<S>,
    area: Area,
    keys: VecDeque<Operation>,
    first: usize,
}

impl<S: Copy + PartialEq> PendingLine<S> {
    fn reconcile(&mut self, raw: &Line<S>, ack: u64, out: &mut Shadow<S>) -> Option<()> {
        if ack >= self.boundary {
            return None;
        }
        let mut work = self.base.work();
        let mut area = self.area;
        let mut matched = None;
        for (n, op) in self.keys.iter().enumerate() {
            if matched.is_none() && n >= self.first && op.end > ack && work.agrees(raw, area) {
                matched = Some(n);
            }
            work.apply(&mut area, &op.key)?;
        }
        if work.agrees(raw, area) {
            return None;
        }
        self.first = matched?;
        work.diff(raw, area.suggestion, out);
        Some(())
    }
}

/// Text that is not foretold, as its width and form are the peer's to decide.
/// It follows what is shown and says nothing against it.
fn beyond_ascii(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        !text.is_empty() && text.chars().all(|c| !c.is_ascii() && !c.is_control())
    })
}

/// A bounded overlay for one ordered stream of input and peer snapshots.
pub struct Echo<S: Copy + PartialEq> {
    now: Duration,
    rtt: Duration,
    enabled: bool,
    answering: bool,
    pub(super) sent: u64,
    ack: u64,
    seen: u64,
    phase: Phase,
    base: Option<Line<S>>,
    areas: Vec<Area>,
    proof: Proof,
    ambiguous: bool,
    queue: VecDeque<Operation>,
    output: Shadow<S>,
    held: Option<PendingLine<S>>,
    displayed: usize,
}

impl<S: Copy + PartialEq> Default for Echo<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Copy + PartialEq> Drop for Echo<S> {
    fn drop(&mut self) {
        self.clear();
    }
}

impl<S: Copy + PartialEq> Echo<S> {
    pub fn new() -> Self {
        Self {
            now: Duration::ZERO,
            rtt: Duration::ZERO,
            enabled: false,
            answering: false,
            sent: 0,
            ack: 0,
            seen: 0,
            phase: Phase::Tracking,
            base: None,
            areas: Vec::new(),
            proof: Proof::default(),
            ambiguous: false,
            queue: VecDeque::with_capacity(CAPACITY),
            held: None,
            displayed: 0,
            output: Shadow {
                cursor: None,
                cells: Vec::with_capacity(WIDTH),
            },
        }
    }

    pub fn shadow(&self) -> &Shadow<S> {
        &self.output
    }

    /// Only pending input requires a snapshot on the next frame.
    pub fn waiting(&self) -> bool {
        self.held.is_some() || self.seen > self.ack || !self.queue.is_empty()
    }

    fn warning(&self) -> Option<Duration> {
        if let Some(prior) = &self.held {
            prior.keys.iter().skip(prior.first).map(|op| op.warn).min()
        } else {
            self.queue.iter().map(|op| op.warn).min()
        }
    }

    pub fn deadline(&self) -> Option<Duration> {
        if self.output.cells.is_empty() {
            return None;
        }
        self.warning().filter(|&t| t > self.now)
    }

    pub fn tick(&mut self, t: Duration) {
        self.now = self.now.max(t);
        if !self.output.cells.is_empty() && self.warning().is_some_and(|t| t <= self.now) {
            for cell in &mut self.output.cells {
                cell.underline = true;
            }
        }
    }

    pub fn link(&mut self, t: Duration, link: Link) {
        self.tick(t);
        self.rtt = link.round_trip;
        let on = self.rtt >= ENABLE || (self.enabled && self.rtt > DISABLE);
        if on != self.enabled {
            self.clear();
            self.enabled = on;
        }
    }

    pub fn interrupt(&mut self, t: Duration) {
        self.now = self.now.max(t);
        self.clear();
    }

    fn erase(&mut self) {
        self.displayed = 0;
        self.output.cursor = None;
        for cell in &mut self.output.cells {
            cell.text.zeroize();
        }
        self.output.cells.clear();
    }

    fn retire(&mut self, n: usize) {
        for _ in 0..n {
            if let Some(op) = self.queue.front_mut() {
                op.key.wipe();
                self.seen = op.end;
            }
            self.queue.pop_front();
        }
    }

    fn barrier(&mut self, raw: &dyn Screen<Style = S>) {
        if self.held.is_none()
            && self.areas.len() == 1
            && self.authorized()
            && !self.ambiguous
            && (!self.output.cells.is_empty() || self.output.cursor.is_some())
            && let Some(line) = Line::read(raw)
            && self
                .base
                .as_ref()
                .is_some_and(|base| base.agrees(&line, self.areas[0]))
        {
            // Never let an opaque write expose the deferred part of an edit.
            self.queue.truncate(self.displayed);
            self.held = Some(PendingLine {
                boundary: self.sent,
                base: line,
                area: self.areas[0],
                keys: std::mem::replace(&mut self.queue, VecDeque::with_capacity(CAPACITY)),
                first: 0,
            });
        }
        if self.held.is_some() {
            self.discard_input();
            self.phase = Phase::Wait(self.sent);
        } else {
            self.clear();
        }
    }

    fn clear(&mut self) {
        self.held = None;
        self.erase();
        self.discard_input();
    }

    fn discard_input(&mut self) {
        self.retire(self.queue.len());
        self.seen = self.ack;
        self.phase = Phase::Tracking;
        self.base = None;
        self.areas.clear();
        self.proof = Proof::default();
        self.ambiguous = false;
    }

    fn authorized(&self) -> bool {
        self.proof.witness.is_some_and(|end| self.ack >= end)
    }

    fn start(&mut self, line: Line<S>) -> Option<()> {
        let (areas, remaining) = line.candidates()?;
        self.base = Some(line);
        self.areas = areas;
        self.proof = Proof {
            remaining,
            started: false,
            witness: None,
        };
        Some(())
    }

    /// Supply the unmodified screen and the byte total including this write.
    pub fn send(
        &mut self,
        t: Duration,
        end: u64,
        source: Source,
        bytes: &[u8],
        raw: &dyn Screen<Style = S>,
    ) {
        self.tick(t);
        let prev = self.sent;
        self.sent = end;
        if end.checked_sub(prev) != u64::try_from(bytes.len()).ok() {
            self.clear();
            self.ack = self.ack.min(end);
            self.seen = self.ack;
            return;
        }
        if self.answering {
            if source == Source::Key && matches!(bytes, b"\r" | b"\n" | b"\x03") {
                self.answering = false;
            }
            return;
        }
        if !self.enabled {
            return;
        }
        // A yes/no exchange can transition through an echoing line before hiding input.
        if source == Source::Key
            && matches!(bytes, b"y" | b"Y" | b"n" | b"N")
            && Line::read(raw).is_some_and(|line| line.question())
        {
            self.clear();
            self.answering = true;
            return;
        }
        if source == Source::Paste
            || (source == Source::Key && beyond_ascii(bytes))
            || (self.held.is_some()
                && source == Source::Key
                && !matches!(bytes, [b' '..=b'~'] | []))
            || (source == Source::Key
                && matches!(
                    bytes,
                    b"\r" | b"\n" | b"\t" | b"\x1b" | b"\x15" | b"\x1bf" | b"\x1bb"
                ))
        {
            self.barrier(raw);
            return;
        }
        if source != Source::Key || (!bytes.is_empty() && self.enqueue(prev, bytes, raw).is_none())
        {
            self.clear();
        }
    }

    fn enqueue(&mut self, prev: u64, bytes: &[u8], raw: &dyn Screen<Style = S>) -> Option<()> {
        if self.queue.len() == CAPACITY {
            return None;
        }
        let key = Key::parse(bytes)?;
        // Either side sends its next packet up to half a round trip later.
        // Within that time a healthy link has no reason to mark anything.
        let delay = (self.rtt.saturating_mul(2).saturating_add(SLACK)).min(MAX_WAIT);
        let warn = self.now.saturating_add(delay);
        if warn <= self.now {
            return None;
        }
        if !self.waiting() {
            if self.ack < prev {
                self.clear();
                self.phase = Phase::Wait(prev);
            } else {
                self.phase = Phase::Tracking;
            }
        }
        if matches!(self.phase, Phase::Tracking) {
            let line = Line::read(raw)?;
            let same = self
                .base
                .as_ref()
                .is_some_and(|old| self.areas.iter().all(|&area| old.agrees(&line, area)));
            if !same {
                if self.waiting() {
                    return None;
                }
                self.clear();
                self.start(line)?;
            }
        }
        let undo_pair = matches!(key, Key::Back)
            && self
                .queue
                .back()
                .is_some_and(|prev| prev.key.mate().is_some());
        if !self.authorized() && !matches!(key, Key::Insert(_)) && !undo_pair {
            return None;
        }
        self.queue.push_back(Operation {
            end: self.sent,
            key,
            warn,
        });
        self.render()
    }

    /// Pass None while idle. A report is a lower bound, not an exact cursor in the queue.
    pub fn frame(&mut self, t: Duration, through: u64, raw: Option<&dyn Screen<Style = S>>) {
        self.tick(t);
        if through < self.ack || through > self.sent {
            self.clear();
            return;
        }
        let active = self.waiting();
        self.ack = through;
        if active && raw.and_then(|screen| self.receive(screen)).is_none() {
            self.clear();
        }
    }

    fn receive(&mut self, raw: &dyn Screen<Style = S>) -> Option<()> {
        if self.held.is_some() {
            self.erase();
            let line = Line::read(raw)?;
            if self
                .held
                .as_mut()?
                .reconcile(&line, self.ack, &mut self.output)
                .is_none()
            {
                self.held = None;
            }
            self.tick(self.now);
        }
        let (skip, sample) = match self.phase {
            Phase::Wait(boundary) => {
                if self.ack < boundary {
                    return Some(());
                }
                let n = self
                    .queue
                    .iter()
                    .take_while(|op| op.end <= self.ack)
                    .count();
                self.retire(n);
                if self.queue.is_empty() {
                    return None;
                }
                self.start(Line::read(raw)?)?;
                self.phase = Phase::Sample {
                    sent: self.sent,
                    skip: self.queue.len(),
                };
                return Some(());
            }
            Phase::Sample { sent, skip } => {
                if self.ack == sent && sent == self.sent {
                    return None;
                }
                if self.ack <= sent {
                    return Some(());
                }
                (skip, Some(sent))
            }
            Phase::Tracking => (0, None),
        };
        let line = Line::read(raw)?;
        let (hit, ambiguous) = self.align(&line, skip, sample)?;
        self.ambiguous = ambiguous;
        self.phase = Phase::Tracking;
        if hit.count != 0 {
            self.areas.clear();
            self.areas.push(hit.area);
            self.proof = hit.proof;
            self.retire(hit.count);
        }
        self.base = Some(line);
        if !self.waiting() && !self.proof.started {
            return None;
        }
        self.render()
    }

    // Match whole edits. A repeated row may only retire the shared prefix.
    fn align(&self, line: &Line<S>, skip: usize, sample: Option<u64>) -> Option<(Hit, bool)> {
        let base = self.base.as_ref()?;
        let required = self
            .queue
            .iter()
            .take_while(|op| op.end <= self.ack)
            .count();
        let mut best: Option<Hit> = None;
        let mut ambiguous = false;
        for &initial in &self.areas {
            let try_pair = !initial.command
                && !initial.paired
                && self.queue.iter().any(|op| op.key.mate().is_some());
            for pair in 0..=usize::from(try_pair) {
                for j in 0..=skip {
                    let mut work = base.work();
                    let mut area = initial;
                    let mut proof = self.proof;
                    let mut first_new = None;
                    for n in j..=self.queue.len() {
                        let offered = if n > j
                            && self
                                .queue
                                .iter()
                                .skip(j)
                                .all(|op| matches!(op.key, Key::Insert(_)))
                        {
                            work.offered(line, area)
                        } else {
                            None
                        };
                        if n >= required && (work.agrees(line, area) || offered.is_some()) {
                            let hit = Hit {
                                count: n,
                                area: offered.unwrap_or(area),
                                proof,
                                first_new,
                            };
                            if let Some(old) = &best {
                                let mut comparable = hit.area;
                                comparable.paired = old.area.paired;
                                let same_shape = comparable == old.area;
                                if (n != 0 || old.count != 0) && !same_shape {
                                    return None;
                                }
                                if n != old.count {
                                    // Outside a command line only cancel locally inserted
                                    // text, never a delete reaching into pre-existing text.
                                    let range = n.min(old.count)..n.max(old.count);
                                    let mut depth = 0isize;
                                    let edits = self.queue.range(range).all(|op| {
                                        match op.key {
                                            Key::Insert(_) => depth += 1,
                                            Key::Back => depth -= 1,
                                            _ => return false,
                                        }
                                        area.command || depth >= 0
                                    });
                                    ambiguous |=
                                        sample.is_some() || area.suggestion || !edits || depth != 0;
                                }
                                if sample.is_some()
                                    && (ambiguous
                                        || old.proof != proof
                                        || old.first_new != first_new)
                                {
                                    return None;
                                }
                            }
                            if best.as_ref().is_none_or(|old| n < old.count) {
                                best = Some(hit);
                            }
                        }
                        let Some(op) = self.queue.get(n) else {
                            break;
                        };
                        if pair == 1 && op.key.mate().is_some() {
                            area.paired = true;
                        }
                        let Some(changed) = work.apply(&mut area, &op.key) else {
                            break;
                        };
                        if changed && sample.is_none_or(|v| op.end > v) {
                            first_new.get_or_insert(op.end);
                            proof.observe(op.end);
                        }
                    }
                }
            }
        }
        let hit = best?;
        if sample.is_some() && hit.first_new.is_none_or(|end| end > self.ack) {
            return None;
        }
        Some((hit, ambiguous))
    }

    fn render(&mut self) -> Option<()> {
        if self.held.is_some() {
            return Some(());
        }
        let had_output = !self.output.cells.is_empty() || self.output.cursor.is_some();
        self.erase();
        if self.queue.is_empty() || !matches!(self.phase, Phase::Tracking) {
            return Some(());
        }
        let base = self.base.as_ref()?;
        let visible = self.authorized() && !self.ambiguous;
        self.areas.retain(|&initial| {
            let mut work = base.work();
            let mut area = initial;
            let mut defer = false;
            for (i, op) in self.queue.iter().enumerate() {
                if work.defer(area, &op.key)
                    && !(op.key.mate().is_some()
                        && self
                            .queue
                            .get(i + 1)
                            .is_some_and(|op| matches!(op.key, Key::Back)))
                {
                    defer = true;
                    if visible && had_output && i > 0 && op.key.mate().is_some() {
                        self.displayed = i;
                        work.diff(base, area.suggestion, &mut self.output);
                    }
                    break;
                }
                if work.apply(&mut area, &op.key).is_none() {
                    return false;
                }
            }
            if visible && !defer {
                self.displayed = self.queue.len();
                work.diff(base, area.suggestion, &mut self.output);
            }
            true
        });
        if self.areas.is_empty() {
            return None;
        }
        self.tick(self.now);
        Some(())
    }
}
