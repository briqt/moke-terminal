// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Echo, Glyph, Grid, Link, Position, Screen, Source};
use std::time::Duration;

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn dimension(&mut self) -> u16 {
        match self.next() % 9 {
            0 => 0,
            1 => 1,
            2 => 161,
            3 => 162,
            4 => u16::MAX,
            5 => self.next() as u16,
            _ => (self.next() % 100) as u16,
        }
    }
}

struct Noisy {
    grid: Grid,
    cursor: Position,
    salt: u64,
}
impl Screen for Noisy {
    type Style = u32;
    fn grid(&self) -> Grid {
        self.grid
    }
    fn cursor(&self) -> Position {
        self.cursor
    }
    fn pen(&self) -> u32 {
        0
    }
    fn cell(&self, p: Position) -> (Glyph, u32) {
        assert!(p.row < self.grid.rows && p.col < self.grid.cols);
        let mut r = Random(self.salt ^ u64::from(p.col));
        let ch = match r.next() % 8 {
            0 => Glyph::Other,
            1 => Glyph::Char(' '),
            2 => Glyph::Char('界'),
            3 => Glyph::Char(char::from(r.next() as u8)),
            _ => Glyph::Blank,
        };
        (ch, r.next() as u32)
    }
}

struct Plain(Vec<u8>);
impl Screen for Plain {
    type Style = u32;
    fn grid(&self) -> Grid {
        Grid { rows: 1, cols: 80 }
    }
    fn cursor(&self) -> Position {
        Position {
            row: 0,
            col: self.0.len() as u16,
        }
    }
    fn pen(&self) -> u32 {
        0
    }
    fn cell(&self, p: Position) -> (Glyph, u32) {
        assert!(p.row == 0 && p.col < 80);
        (
            match self.0.get(p.col as usize) {
                None | Some(b' ') => Glyph::Blank,
                Some(b) => Glyph::Char(char::from(*b)),
            },
            0,
        )
    }
}

fn check(e: &Echo<u32>, raw: &dyn Screen<Style = u32>, now: Duration) {
    let mut last = None;
    let grid = raw.grid();
    let valid = |p: Position| p.row < grid.rows && p.col < grid.cols;
    if let Some(p) = e.shadow().cursor {
        assert!(valid(p));
    }
    for cell in &e.shadow().cells {
        assert!(valid(cell.at));
        assert!(last.is_none_or(|prev| prev < cell.at));
        last = Some(cell.at);
    }
    assert!(e.deadline().is_none_or(|t| t > now && e.waiting()));
    if !e.waiting() {
        assert!(e.shadow().cells.is_empty() && e.shadow().cursor.is_none());
    }
}

#[test]
fn arbitrary_grids_and_writes() {
    let mut r = Random(0xb53d_4a8e_1079_5291);
    let mut e = Echo::new();
    for n in 0..10000 {
        e.reset(0);
        let mut now = Duration::from_nanos(r.next());
        e.link(
            now,
            Link {
                round_trip: if n % 5 == 0 {
                    Duration::MAX
                } else {
                    Duration::from_millis(300)
                },
            },
        );
        let mut raw = Noisy {
            grid: Grid {
                rows: r.dimension(),
                cols: r.dimension(),
            },
            cursor: Position {
                row: r.dimension(),
                col: r.dimension(),
            },
            salt: r.next(),
        };
        if n % 2 == 0 {
            raw.cursor = Position { row: 0, col: 0 };
        }
        if n % 31 == 0 {
            raw.grid = Grid { rows: 1, cols: 1 };
        }
        let mut end = 0;
        for k in 0..6 {
            let bytes = match k {
                0 => vec![n as u8],
                1 => vec![b'x'],
                2 => vec![],
                _ => (0..r.next() % 64).map(|_| r.next() as u8).collect(),
            };
            end += bytes.len() as u64;
            e.send(now, end, Source::Key, &bytes, &raw);
            check(&e, &raw, now);
            raw.salt = r.next();
            e.frame(now, end, Some(&raw));
            check(&e, &raw, now);
            now = if k == 4 {
                Duration::MAX
            } else {
                now.saturating_add(Duration::from_millis(r.next()))
            };
            e.tick(now);
            check(&e, &raw, now);
        }
    }
}

#[test]
fn active_edits_with_delayed_reports_and_screen_replacement() {
    let mut r = Random(4591);
    let mut e = Echo::new();
    for _ in 0..1000 {
        let mut s = Plain(b"$ ".to_vec());
        e.reset(0);
        let mut now = Duration::ZERO;
        e.link(
            now,
            Link {
                round_trip: Duration::from_millis(600),
            },
        );
        let mut sent = 0;
        for i in 0..50 {
            let ch = b'a' + (r.next() % 26) as u8;
            let key = match if i == 0 { 0 } else { r.next() % 10 } {
                1 => &b"\x1bOD"[..],
                2 => b"\x1b[C",
                3 => b"\x7f",
                4 => b" ",
                5 => b"\x01",
                _ => std::slice::from_ref(&ch),
            };
            sent += key.len() as u64;
            e.send(now, sent, Source::Key, key, &s);
            check(&e, &s, now);
            if i == 0 || r.next().is_multiple_of(4) {
                s.0.push(ch);
                e.frame(now, sent, Some(&s));
                check(&e, &s, now);
            }
            now += Duration::from_millis(r.next() % 230);
            e.tick(now);
            check(&e, &s, now);
        }
        let bad = Noisy {
            grid: Grid {
                cols: r.dimension(),
                rows: r.dimension(),
            },
            cursor: Position {
                row: u16::MAX,
                col: 0,
            },
            salt: r.next(),
        };
        e.frame(now, sent, Some(&bad));
        check(&e, &bad, now);
    }
}
