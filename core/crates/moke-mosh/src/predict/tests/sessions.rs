// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Echo, Glyph, Grid, Link, Position, Screen, Shadow, Source};
use std::collections::BTreeMap;
use std::io::Read;
use std::time::Duration;

const COLS: usize = 80;

struct Frame {
    cursor: Position,
    line: [char; COLS],
}

impl Screen for Frame {
    type Style = ();
    fn grid(&self) -> Grid {
        Grid {
            rows: 24,
            cols: COLS as u16,
        }
    }
    fn cursor(&self) -> Position {
        self.cursor
    }
    fn pen(&self) {}
    fn cell(&self, at: Position) -> (Glyph, ()) {
        assert_eq!(at.row, self.cursor.row);
        let ch = self.line[usize::from(at.col)];
        (
            if ch == ' ' {
                Glyph::Blank
            } else {
                Glyph::Char(ch)
            },
            (),
        )
    }
}

struct Step<'a> {
    at: u64,
    kind: &'a str,
    bytes: Vec<u8>,
    end: u64,
    frame: Frame,
}

fn step<'a>(s: &'a str, total: &mut u64) -> Step<'a> {
    let mut f = s.split('\t');
    let at = f.next().unwrap().parse().unwrap();
    let kind = f.next().unwrap();
    let hex = f.next().unwrap();
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    *total += bytes.len() as u64;
    let row = f.next().unwrap().parse().unwrap();
    let col = f.next().unwrap().parse().unwrap();
    let mut line = [' '; COLS];
    for (i, c) in f.next().unwrap().chars().enumerate() {
        line[i] = c;
    }
    Step {
        at,
        kind,
        bytes,
        end: *total,
        frame: Frame {
            cursor: Position { row, col },
            line,
        },
    }
}

#[derive(Default, Debug)]
struct Counts {
    early: u64,
    chars: u64,
    edits: u64,
    early_edits: u64,
    wrong: u64,
    duration: u64,
    longest: u64,
    leaks: u64,
    lost: u64,
    attempts: u64,
    retreats: u64,
    retreat_time: u64,
    text_retreats: u64,
}

struct Network {
    seed: u64,
    loss: u64,
    rtt: u64,
}
impl Network {
    fn retry(&mut self, stats: &mut Counts) -> u64 {
        let mut delay = 0;
        loop {
            stats.attempts += 1;
            self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            if (self.seed >> 32) % 100 >= self.loss {
                return delay;
            }
            stats.lost += 1;
            delay += self.rtt;
        }
    }
}

#[derive(Default)]
struct Events {
    frame: Option<(u64, usize, usize)>,
    keys: Vec<usize>,
}

// Ordered input retries, cumulative screen snapshots, and a delayed lower bound.
fn events(keys: &[Step], net: &mut Network, stats: &mut Counts) -> BTreeMap<u64, Events> {
    let mut peer = BTreeMap::<u64, (usize, usize)>::new();
    let mut timeline = BTreeMap::<u64, Events>::new();
    let mut arrive = 0;
    for (i, k) in keys.iter().enumerate().skip(1) {
        timeline.entry(k.at).or_default().keys.push(i);
        arrive = arrive.max(k.at + net.rtt / 2 + net.retry(stats));
        peer.entry(arrive).or_default().0 = i;
        peer.entry(arrive + 75_000).or_default().1 = i;
    }
    let (mut view, mut ack) = (0, 0);
    for (stamp, (v, a)) in peer {
        view = view.max(v);
        ack = ack.max(a);
        let at = stamp + net.rtt / 2 + net.retry(stats);
        timeline.entry(at).or_default().frame = Some((stamp, view, ack));
    }
    timeline
}

fn accurate(raw: &Frame, overlay: &Shadow<()>, want: &Frame) -> bool {
    let mut line = raw.line;
    let mut prev = None;
    for c in &overlay.cells {
        assert_eq!(c.at.row, raw.cursor.row);
        assert!(prev.is_none_or(|p| p < c.at));
        prev = Some(c.at);
        line[c.at.col as usize] = c.text.unwrap_or(' ');
    }
    line == want.line && overlay.cursor.unwrap_or(raw.cursor) == want.cursor
}

fn run(name: &str, keys: &[Step], ms: u64, loss: u64, seed: u64) -> Counts {
    let mut stats = Counts::default();
    let mut net = Network {
        seed,
        loss,
        rtt: ms * 1000,
    };
    let mut e = Echo::new();
    e.link(
        Duration::ZERO,
        Link {
            round_trip: Duration::from_millis(ms),
        },
    );
    let (mut sent, mut current, mut latest) = (0, 0, 0);
    let secret = keys.iter().any(|s| s.kind == "secret");
    let mut wrong_since = None;
    let mut retreat_since = None;
    let mut changed_text = false;
    let mut visible = 0;
    let mut previous = 0;
    let mut held_at = None;
    for (at, events) in events(keys, &mut net, &mut stats) {
        let time = Duration::from_micros(at);
        if let Some(deadline) = e.deadline().filter(|&d| d <= time) {
            let prior = e.shadow().clone();
            e.tick(deadline);
            assert_eq!(e.shadow().cursor, prior.cursor);
            assert_eq!(e.shadow().cells.len(), prior.cells.len());
            for (a, b) in e.shadow().cells.iter().zip(prior.cells) {
                assert_eq!((a.at, a.text), (b.at, b.text));
            }
            assert!(e.shadow().cells.iter().all(|c| c.underline));
            assert!(e.deadline().is_none());
        }
        let mut inspect = |e: &Echo<()>, current: usize, sent: usize, kind: &str| {
            let overlay = e.shadow();
            let active = overlay.cursor.is_some() || !overlay.cells.is_empty();
            if ms == 40 {
                assert!(!active && !e.waiting(), "{name}");
            }
            let matches = |i: usize| accurate(&keys[current].frame, overlay, &keys[i].frame);
            let exact = matches(sent);
            let hit = active && exact;
            // An opaque write can leave the last correct display intact until the peer acts.
            if sent != previous {
                if matches!(kind, "enter" | "ctrl" | "paste")
                    || matches!(
                        keys[sent].bytes.as_slice(),
                        b"(" | b"[" | b"{" | b"\"" | b"'"
                    )
                {
                    held_at.get_or_insert(sent);
                }
                previous = sent;
            }
            if held_at.is_some_and(|i| i <= current) {
                held_at = None;
            }
            let held = held_at.is_some() && current < visible && matches(visible);
            if hit {
                visible = sent;
                held_at = None;
            } else {
                visible = visible.max(current);
            }
            // Distinguish a deliberate delete from an earlier prefix reappearing.
            let retreat = !exact
                && current < visible
                && !matches(visible)
                && !(visible + 1..sent).any(matches)
                && (current..visible).any(matches);
            if retreat {
                if retreat_since.is_none() && std::env::var_os("RETREAT_TRACE").is_some() {
                    eprintln!(
                        "retreat {name} {ms}/{loss}/{seed} {at} {kind} sent={sent} current={current} visible={visible} active={active} from {:?} to {:?}",
                        keys[visible]
                            .frame
                            .line
                            .iter()
                            .collect::<String>()
                            .trim_end(),
                        keys[current]
                            .frame
                            .line
                            .iter()
                            .collect::<String>()
                            .trim_end()
                    );
                }
                if retreat_since.is_none() {
                    changed_text = false;
                }
                let mut text = keys[current].frame.line;
                for cell in &overlay.cells {
                    text[cell.at.col as usize] = cell.text.unwrap_or(' ');
                }
                changed_text |= text != keys[visible].frame.line;
                retreat_since.get_or_insert(at);
            } else if let Some(start) = retreat_since.take()
                && start < at
            {
                stats.retreats += 1;
                stats.text_retreats += u64::from(changed_text);
                stats.retreat_time += at - start;
            }
            if kind == "char" {
                stats.chars += 1;
                stats.early += u64::from(hit);
            } else if matches!(kind, "left" | "right" | "back") {
                stats.edits += 1;
                stats.early_edits += u64::from(hit);
            }
            if secret
                && (keys[current]
                    .frame
                    .line
                    .iter()
                    .any(|&v| "QZWXJKVB".contains(v))
                    || overlay
                        .cells
                        .iter()
                        .any(|c| c.text.is_some_and(|v| "QZWXJKVB".contains(v))))
            {
                stats.leaks += 1;
            }
            if active && !hit && !held {
                if wrong_since.is_none() && std::env::var_os("ECHO_TRACE").is_some() {
                    let mut text = keys[current].frame.line;
                    for c in &overlay.cells {
                        text[c.at.col as usize] = c.text.unwrap_or(' ');
                    }
                    eprintln!(
                        "wrong {name} {ms} sent {sent} got {current} {:?} wanted {} {:?}, drew {} {:?}",
                        keys[sent].bytes,
                        keys[sent].frame.cursor.col,
                        keys[sent].frame.line.iter().collect::<String>().trim_end(),
                        overlay.cursor.unwrap_or(keys[current].frame.cursor).col,
                        text.iter().collect::<String>().trim_end()
                    );
                }
                wrong_since.get_or_insert(at);
            } else if let Some(start) = wrong_since.take() {
                stats.wrong += 1;
                stats.duration += at - start;
                stats.longest = stats.longest.max(at - start);
            }
        };
        if let Some((stamp, view, ack)) = events.frame
            && stamp > latest
        {
            current = view;
            latest = stamp;
            let raw = e
                .waiting()
                .then_some(&keys[current].frame as &dyn Screen<Style = ()>);
            e.frame(time, keys[ack].end, raw);
            inspect(&e, current, sent, "frame");
        }
        for i in events.keys {
            let k = &keys[i];
            sent = i;
            let src = if k.kind == "paste" {
                Source::Paste
            } else {
                Source::Key
            };
            e.send(time, k.end, src, &k.bytes, &keys[current].frame);
            inspect(&e, current, sent, k.kind);
        }
    }
    assert_eq!(current, sent);
    assert!(
        !e.waiting() && e.shadow().cells.is_empty() && e.shadow().cursor.is_none(),
        "{name}"
    );
    assert!(wrong_since.is_none() && retreat_since.is_none());
    assert_eq!(stats.leaks, 0, "{name} {ms} {loss}");
    stats
}

#[test]
fn sessions() {
    // Synthetic input timings and the active row after each prefix.
    // The fixture contains no executable scripts or connection data.
    let mut data = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("sessions.tsv.gz")[..])
        .read_to_string(&mut data)
        .unwrap();
    let mut lines = data.lines();
    let mut count = 0;
    while let Some(header) = lines.next() {
        let fields: Vec<_> = header.split('\t').collect();
        let name = fields[0];
        let ms = fields[1].parse().unwrap();
        let source = fields[2];
        let n: usize = fields[3].parse().unwrap();
        let mut total = 0;
        let keys: Vec<_> = lines
            .by_ref()
            .take(n + 1)
            .map(|l| step(l, &mut total))
            .collect();
        assert_eq!(keys.len(), n + 1);
        for loss in [0, 20] {
            let trials = if loss == 0 { 1 } else { 5 };
            let mut s = Counts::default();
            for seed in 1..=trials {
                let trial = run(name, &keys, ms, loss, seed);
                s.early += trial.early;
                s.chars += trial.chars;
                s.edits += trial.edits;
                s.early_edits += trial.early_edits;
                s.wrong += trial.wrong;
                s.duration += trial.duration;
                s.longest = s.longest.max(trial.longest);
                s.leaks += trial.leaks;
                s.attempts += trial.attempts;
                s.retreats += trial.retreats;
                s.text_retreats += trial.text_retreats;
                s.retreat_time += trial.retreat_time;
                s.lost += trial.lost;
            }
            if std::env::var_os("MOKE_ECHO_STATS").is_some() {
                println!(
                    "RESULT {name} {source} {ms} {loss} {} {} {} {} {} {} {} {} {} {}",
                    s.early,
                    s.chars,
                    s.early_edits,
                    s.edits,
                    s.wrong,
                    s.duration,
                    s.longest,
                    s.leaks,
                    s.lost,
                    s.attempts
                );
                println!(
                    "STABILITY {name} {ms} {loss} {} {} {}",
                    s.retreats, s.retreat_time, s.text_retreats
                );
            }
            if name == "bash-type" && matches!(ms, 100 | 300) {
                assert!(s.early * 4 >= s.chars * 3, "{ms} {loss} {s:?}");
            }
            if matches!(
                name,
                "bash-type"
                    | "bash-edit"
                    | "split-lag"
                    | "autopair-back"
                    | "autopair"
                    | "noop-back"
                    | "noop-arrow"
            ) {
                assert_eq!(s.wrong, 0, "{name} {ms} {loss}");
            }
            if name == "bash-edit" && matches!(ms, 100 | 300) {
                assert!(s.early_edits * 4 >= s.edits * 3);
            }
            count += 1;
        }
    }
    assert!(count >= 46 * 10);
}
