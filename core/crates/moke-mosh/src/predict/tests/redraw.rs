// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

// Controlled redraws and a delayed password prompt. These are synthetic screens.
use super::{Echo, Glyph, Grid, Link, Position, Screen, Source};
use std::time::Duration;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

struct Row {
    text: Vec<char>,
    col: u16,
    style: u8,
}

impl Row {
    fn new(text: &str) -> Self {
        Self {
            text: text.chars().collect(),
            col: text.chars().count() as u16,
            style: 0,
        }
    }
    fn report(&self, e: &mut Echo<u8>, now: u64, through: usize) {
        let view = e.waiting().then_some(self as &dyn Screen<Style = u8>);
        e.frame(ms(now), through as u64, view);
    }
    fn composed(&self, e: &Echo<u8>) -> (String, usize) {
        let mut visible = self.text.clone();
        visible.resize(80, ' ');
        for cell in &e.shadow().cells {
            visible[cell.at.col as usize] = cell.text.unwrap_or(' ');
        }
        (
            visible.iter().collect::<String>().trim_end().into(),
            usize::from(e.shadow().cursor.unwrap_or(self.cursor()).col),
        )
    }
}
impl Screen for Row {
    type Style = u8;
    fn grid(&self) -> Grid {
        Grid { rows: 24, cols: 80 }
    }
    fn cursor(&self) -> Position {
        Position {
            row: 0,
            col: self.col,
        }
    }
    fn pen(&self) -> u8 {
        self.style
    }
    fn cell(&self, at: Position) -> (Glyph, u8) {
        assert!(at.row == 0 && at.col < 80);
        let i = usize::from(at.col);
        let glyph = match self.text.get(i) {
            None | Some(' ') => Glyph::Blank,
            Some(c) => Glyph::Char(*c),
        };
        (
            glyph,
            if i >= usize::from(self.col) && i < self.text.len() {
                2
            } else {
                self.style
            },
        )
    }
}

#[test]
fn redrawn_entry() {
    let phrase = "look at the parser again";
    let mut hits = 0;
    for i in 0..8 {
        let mut e = Echo::new();
        e.link(
            ms(0),
            Link {
                round_trip: ms(300),
            },
        );
        let mut raw = Row::new("❯ Enter a message");
        raw.col = 2;
        let mut reports = Vec::new();
        for j in 1..=phrase.len() {
            let start = (j - 1) as u64 * 110;
            reports.push((start + 300, j, j - 1));
            reports.push((start + 375, j, j));
        }
        let mut sent = 0;
        for t in (0..phrase.len() as u64 * 110 + 400).step_by(5) {
            for &(_, n, ack) in reports.iter().filter(|(at, _, _)| *at == t) {
                raw = Row::new(&format!("❯ {}", &phrase[..n]));
                raw.style = ((n + i) % 2) as u8;
                raw.report(&mut e, t, ack);
            }
            if t % 110 == 0 && sent < phrase.len() {
                sent += 1;
                e.send(
                    ms(t),
                    sent as u64,
                    Source::Key,
                    &phrase.as_bytes()[sent - 1..sent],
                    &raw,
                );
                let want = format!("❯ {}", &phrase[..sent]);
                let got = raw.composed(&e);
                if e.shadow().cursor.is_some() {
                    assert_eq!(got, (want.trim_end().into(), 2 + sent));
                    hits += 1;
                }
            }
        }
        assert!(!e.waiting());
    }
    println!("redrawn entry {hits}/{}", 8 * phrase.len());
    assert!(hits * 2 > 8 * phrase.len());
}

#[test]
fn answer_then_eleven_real_echoes() {
    let mut bad = 0;
    for loss in [false, true] {
        let mut e = Echo::new();
        e.link(
            ms(0),
            Link {
                round_trip: ms(100),
            },
        );
        let mut raw = Row::new("go on? ");
        let bytes = b"yabcdefghijkZ";
        let mut first = None;
        for t in (0..=1000).step_by(10) {
            if (100..=870).contains(&t) && (t - 100) % 70 == 0 {
                let n = (t - 100) as usize / 70;
                if !loss || n % 5 != 2 {
                    raw = Row::new(std::str::from_utf8(&bytes[1..1 + n]).unwrap());
                    raw.report(&mut e, t, n + 1);
                }
            }
            if t == 900 {
                raw = Row::new("Password: ");
                raw.report(&mut e, t, bytes.len());
            }
            if t % 70 == 0 && t / 70 < bytes.len() as u64 {
                let i = t as usize / 70;
                e.send(ms(t), i as u64 + 1, Source::Key, &bytes[i..=i], &raw);
            }
            if raw.composed(&e).0.contains('Z') {
                first.get_or_insert(t);
            }
        }
        println!("delayed prompt loss={loss}, first unconfirmed last character at {first:?} ms");
        bad += usize::from(first.is_some());
        e.send(ms(1010), 14, Source::Key, b"\r", &raw);
        raw = Row::new("$ ");
        raw.report(&mut e, 1110, 14);
        e.send(ms(1120), 15, Source::Key, b"a", &raw);
        raw = Row::new("$ a");
        raw.report(&mut e, 1220, 15);
        e.send(ms(1230), 16, Source::Key, b"b", &raw);
        assert_eq!(raw.composed(&e).0, "$ ab");
    }
    assert_eq!(bad, 0);
}

#[test]
fn suggestion_appears_during_flight() {
    let mut e = Echo::new();
    e.link(
        ms(0),
        Link {
            round_trip: ms(300),
        },
    );
    let mut raw = Row::new("% ");
    for (i, b) in b"ech".iter().enumerate() {
        e.send(ms(110 * i as u64), i as u64 + 1, Source::Key, &[*b], &raw);
    }
    raw = Row::new("% echo words");
    raw.col = 3;
    raw.report(&mut e, 300, 1);
    assert_eq!(raw.composed(&e), ("% echo words".into(), 5));
    assert_eq!(e.shadow().cells.len(), 2);
    for c in &e.shadow().cells {
        assert_eq!(c.style, 0);
        assert_eq!(c.text, Some(raw.text[usize::from(c.at.col)]));
    }
    raw.col = 5;
    raw.report(&mut e, 520, 3);
    assert!(e.shadow().cells.is_empty());
}

#[test]
fn paired_backspace_removes_both_before_more_input() {
    let mut e = Echo::new();
    e.link(
        ms(0),
        Link {
            round_trip: ms(300),
        },
    );
    let mut raw = Row::new("alpha beta gamma");
    raw.col = 6;
    e.send(ms(0), 1, Source::Key, b"f", &raw);
    raw = Row::new("alpha fbeta gamma");
    raw.col = 7;
    raw.report(&mut e, 300, 1);
    e.send(ms(310), 2, Source::Key, b"(", &raw);
    raw = Row::new("alpha f()beta gamma");
    raw.col = 8;
    raw.report(&mut e, 610, 2);
    e.send(ms(620), 3, Source::Key, &[127], &raw);
    e.send(ms(630), 4, Source::Key, b"a", &raw);
    assert_eq!(raw.composed(&e), ("alpha fabeta gamma".into(), 8));
}

#[test]
fn held_prefix_does_not_reveal_deferred_punctuation() {
    let mut e = Echo::new();
    e.link(
        ms(0),
        Link {
            round_trip: ms(300),
        },
    );
    let mut raw = Row::new("alpha beta");
    raw.col = 6;
    e.send(ms(0), 1, Source::Key, b"f", &raw);
    raw = Row::new("alpha fbeta");
    raw.col = 7;
    raw.report(&mut e, 300, 1);
    for (i, b) in b"o(\r".iter().enumerate() {
        e.send(ms(310 + i as u64), i as u64 + 2, Source::Key, &[*b], &raw);
        assert_eq!(raw.composed(&e), ("alpha fobeta".into(), 8));
    }
    raw.report(&mut e, 340, 1);
    assert_eq!(raw.composed(&e), ("alpha fobeta".into(), 8));
    raw = Row::new("Password: ");
    raw.report(&mut e, 500, 2);
    assert!(e.shadow().cells.is_empty() && e.shadow().cursor.is_none());
}
