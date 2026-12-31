// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Echo, Glyph, Grid, Link, Position, Screen, Source};
use std::time::Duration as T;

fn ms(n: u64) -> T {
    T::from_millis(n)
}

pub(super) struct ScreenRow {
    text: String,
    col: u16,
    row: u16,
    width: u16,
    pen: u8,
}
impl ScreenRow {
    pub(super) fn new(s: &str) -> Self {
        Self {
            text: s.into(),
            col: s.chars().count() as u16,
            row: 0,
            width: 80,
            pen: 1,
        }
    }
    fn draw(&self, e: &Echo<u8>) -> (String, u16) {
        let mut cells: Vec<_> = self.text.chars().collect();
        cells.resize(self.width.into(), ' ');
        let sh = e.shadow();
        for cell in &sh.cells {
            assert_eq!(cell.at.row, self.row);
            cells[usize::from(cell.at.col)] = cell.text.unwrap_or(' ');
        }
        let text: String = cells.into_iter().collect();
        (
            text.trim_end().into(),
            sh.cursor.unwrap_or(self.cursor()).col,
        )
    }
}
impl Screen for ScreenRow {
    type Style = u8;
    fn grid(&self) -> Grid {
        Grid {
            rows: 24,
            cols: self.width,
        }
    }
    fn cursor(&self) -> Position {
        Position {
            row: self.row,
            col: self.col,
        }
    }
    fn pen(&self) -> u8 {
        self.pen
    }
    fn cell(&self, at: Position) -> (Glyph, u8) {
        assert_eq!(at.row, self.row);
        assert!(at.col < self.width);
        let ch = self.text.chars().nth(at.col.into()).unwrap_or(' ');
        (
            if ch == ' ' {
                Glyph::Blank
            } else {
                Glyph::Char(ch)
            },
            if ch == '~' { 2 } else { 1 },
        )
    }
}

struct Rig {
    e: Echo<u8>,
    screen: ScreenRow,
    n: u64,
    t: u64,
}
impl Rig {
    fn new(s: &str, rtt: u64) -> Self {
        let mut r = Self {
            e: Echo::new(),
            screen: ScreenRow::new(s),
            n: 0,
            t: 0,
        };
        r.link(rtt);
        r
    }
    fn link(&mut self, rtt: u64) {
        self.e.link(
            ms(self.t),
            Link {
                round_trip: ms(rtt),
            },
        )
    }
    fn send(&mut self, src: Source, b: &[u8]) {
        self.n += b.len() as u64;
        self.e.send(ms(self.t), self.n, src, b, &self.screen);
    }
    fn key(&mut self, b: &[u8]) {
        self.send(Source::Key, b)
    }
    fn report(&mut self, n: u64) {
        let raw = self
            .e
            .waiting()
            .then_some(&self.screen as &dyn Screen<Style = u8>);
        self.e.frame(ms(self.t), n, raw);
    }
    fn settle(&mut self, s: &str) {
        self.screen = ScreenRow::new(s);
        self.report(self.n);
    }
    fn empty(&self) {
        assert_eq!(self.e.shadow().cursor, None);
        assert!(self.e.shadow().cells.is_empty());
    }
    fn shows(&self, s: &str, c: u16) {
        assert_eq!(self.screen.draw(&self.e), (s.to_string(), c))
    }
    fn warm() -> Self {
        let mut r = Self::new("$ ", 300);
        r.key(b"a");
        r.empty();
        r.settle("$ a");
        assert!(!r.e.waiting());
        r
    }
}

#[test]
fn late_lower_bound_never_duplicates_or_authorizes_early() {
    let mut r = Rig::new("$ ", 300);
    for b in b"abc" {
        r.key(&[*b]);
        r.empty();
    }
    r.screen = ScreenRow::new("$ ab");
    r.report(0);
    r.empty();
    r.report(1);
    r.shows("$ abc", 5);
    r.key(b"c");
    r.shows("$ abcc", 6);
    r.screen = ScreenRow::new("$ abcc");
    r.report(2);
    r.empty();
    assert!(r.e.waiting());
    r.report(4);
    assert!(!r.e.waiting());
    r.key(b"x");
    r.shows("$ abccx", 7);
    r.settle("$ abcc");
    r.empty();
    r.key(b"y");
    r.empty();
}

#[test]
fn insertion_backspace_cursor_styles_and_duplicate_prefixes() {
    let mut r = Rig::new("$ ab~ ", 300);
    r.key(b"c");
    r.settle("$ ab~ c");
    r.key(b"\x1bOD");
    r.key(b"\x1b[D");
    r.key(b"\x1b[D");
    r.shows("$ ab~ c", 4);
    r.key(b"X");
    r.shows("$ abX~ c", 5);
    assert!(
        r.e.shadow()
            .cells
            .iter()
            .any(|c| c.text == Some('~') && c.style == 2)
    );
    r.key(&[127]);
    r.shows("$ ab~ c", 4);
    r.screen.col = 4;
    r.report(r.n - 2);
    r.empty();
    r.key(b"p");
    r.shows("$ abp~ c", 5);
    r.report(r.n - 1);
    r.shows("$ abp~ c", 5);
    r.key(b"\x1bOC");
    r.key(&[8]);
    r.shows("$ abp c", 5);
    r.key(&[1]);
    r.shows("$ abp c", 2);
    r.key(&[5]);
    r.shows("$ abp c", 7);

    let mut r = Rig::warm();
    r.key(b"\x1b[D");
    r.key(b"\x1b[C");
    r.report(1);
    r.key(b"X");
    r.empty();
}

#[test]
fn threshold_hysteresis_and_unbounded_wait() {
    let mut r = Rig::new("$ ", 59);
    r.key(b"a");
    r.empty();
    assert!(!r.e.waiting());
    r.settle("$ a");
    r.link(60);
    r.key(b"b");
    r.settle("$ ab");
    r.key(b"c");
    r.shows("$ abc", 5);
    for n in [59, 60, 61, 58, 44, 41] {
        r.link(n);
        r.shows("$ abc", 5);
    }
    assert_eq!(r.e.deadline(), Some(ms(220)));
    r.e.tick(ms(219));
    assert!(!r.e.shadow().cells[0].underline);
    r.e.tick(ms(220));
    assert!(r.e.shadow().cells[0].underline);
    assert_eq!(r.e.deadline(), None);
    r.link(40);
    r.empty();
    assert!(!r.e.waiting());
    r.settle("$ abc");
    r.link(1750);
    r.key(b"d");
    r.t = 2000;
    r.settle("$ abcd");
    r.key(b"e");
    r.shows("$ abcde", 7);
    assert_eq!(r.e.deadline(), Some(ms(3500)));
    r.e.tick(ms(12000));
    r.shows("$ abcde", 7);
    assert!(r.e.shadow().cells[0].underline);
    r.settle("$ abcde");
    r.empty();
}

#[test]
fn quote_pairs_and_background_frames() {
    let mut r = Rig::warm();
    r.report(r.n);
    for (i, b) in b"('x') \"hi\"".iter().enumerate() {
        r.key(&[*b]);
        assert_eq!(r.e.shadow().cursor.unwrap().col, 4 + i as u16);
    }
    r.settle("$ a('x') \"hi\"");
    r.key(b"(");
    r.key(b"x");
    r.screen = ScreenRow::new("$ a('x') \"hi\"()");
    r.screen.col -= 1;
    r.report(r.n - 1);
    r.empty();
    r.key(&[127]);
    r.empty();
    let mut r = Rig::new("$       |one", 100);
    r.screen.col = 2;
    r.key(b"a");
    r.screen = ScreenRow::new("$ a     |two");
    r.screen.col = 3;
    r.report(1);
    r.report(1);
    r.screen.text = "$ a     |new".into();
    r.key(b"b");
    r.shows("$ ab    |new", 4);
    r.screen.text = "$ a     |end".into();
    r.report(1);
    r.shows("$ ab    |end", 4);
    r.screen.text = "PIN:    |end".into();
    r.report(1);
    r.empty();
}

#[test]
fn continued_text_and_wrap_reacquire() {
    for prefix in ["# ", "custom λ ", "some existing bytes", "| > name "] {
        let mut r = Rig::new(prefix, 300);
        let mut text = prefix.to_owned();
        for b in b"abcde" {
            r.key(&[*b]);
            text.push(*b as char);
            r.settle(&text);
        }
        r.key(b"f");
        text.push('f');
        r.shows(&text, text.chars().count() as u16);
    }
    let mut r = Rig::new("$ 123456", 100);
    r.screen.width = 10;
    r.key(b"a");
    r.screen.text = "$ 123456a".into();
    r.screen.col = 9;
    r.report(1);
    r.key(b"b");
    r.empty();
    r.key(b"c");
    r.empty();
    r.screen = ScreenRow::new("");
    r.screen.row = 1;
    r.screen.width = 10;
    r.report(2);
    r.key(b"d");
    r.screen.text = "cd".into();
    r.screen.col = 2;
    r.report(4);
    for b in b"efgh" {
        r.key(&[*b]);
        r.screen.text.push(*b as char);
        r.screen.col += 1;
        r.report(r.n);
    }
    r.key(b"i");
    r.shows("cdefghi", 7);
}

#[test]
fn secrets_and_discontinuities_invalidate_trust() {
    for src in [Source::Paste, Source::Macro] {
        let mut r = Rig::warm();
        r.key(b"b");
        r.send(src, b"Q");
        if src == Source::Paste {
            r.shows("$ ab", 4);
        } else {
            r.empty();
        }
        r.key(b"W");
        if src == Source::Paste {
            r.shows("$ ab", 4);
        } else {
            r.empty();
        }
        r.settle("Password: ");
        for b in b"secret" {
            r.key(&[*b]);
            r.empty();
            r.settle("Password: ");
        }
    }
    for prompt in ["PIN: ", "sure [y/n] ", "id: ", ""] {
        let mut r = Rig::new(prompt, 300);
        let mut s = prompt.to_string();
        for ch in "user".chars() {
            r.key(&[ch as u8]);
            r.empty();
            s.push(ch);
            r.settle(&s);
        }
        r.key(b"Q");
        r.empty();
    }
    let mut r = Rig::warm();
    r.key(b"b");
    r.e.interrupt(ms(1));
    r.empty();
    r.key(b"x");
    r.empty();
    r.e = Echo::new();
    r.empty();
    assert!(!r.e.waiting());
    r.e.send(ms(2), 1, Source::Key, b"Q", &r.screen);
    r.empty();
}

#[test]
fn limits_and_invalid_reports_fail_closed() {
    let mut r = Rig::warm();
    for _ in 0..34 {
        r.key(b"a");
    }
    assert_eq!(r.e.shadow().cells.len(), 34);
    r.key(b"a");
    r.empty();
    assert!(!r.e.waiting());
    let mut r = Rig::warm();
    r.key(b"x");
    r.report(r.n + 1);
    r.empty();
    let mut r = Rig::warm();
    r.key(b"z");
    r.e.send(T::MAX, u64::MAX, Source::Key, b"x", &r.screen);
    r.empty();
    assert_eq!(r.e.deadline(), None);
}

#[test]
fn suggested_text_can_only_authorize_cursor_motion() {
    let mut r = Rig::new("% echo hello", 100);
    r.screen.col = 3;
    r.key(b"c");
    r.screen.col = 4;
    r.report(1);
    r.key(b"h");
    r.shows("% echo hello", 5);
    assert!(r.e.shadow().cells.is_empty());
    r.key(b"Q");
    r.empty();
    r.settle("% echQ");
    r.empty();

    let mut r = Rig::new("[me@box:~]# ", 100);
    r.key(b"a");
    r.settle("[me@box:~]# a");
    r.key(b"b");
    r.shows("[me@box:~]# ab", 14);
}

/// Both sides pace their packets, and the peer holds its report back a little.
/// Steady typing over such a link must never look like a stalled one.
#[test]
fn steady_typing_on_a_healthy_link_is_never_marked() {
    for (interval, gap) in [(50, 40), (150, 90), (150, 200), (250, 120)] {
        let rtt = 2 * interval - 1;
        let mut r = Rig::new("$ ", rtt);
        let typed = "abcdefghijklmnop";
        // Both sides send on multiples of the interval. What a report covers
        // had reached the peer 50 ms before that was sent.
        let covered = |now: u64| {
            let back = now.checked_sub(rtt / 2 + 50 + rtt / 2);
            back.map_or(0, |t| {
                (t / interval * interval / gap + 1).min(typed.len() as u64)
            })
        };
        let mut shown = false;
        for t in 0..gap * 16 + 4 * rtt + 200 {
            r.t = t;
            if t % gap == 0
                && let Some(key) = typed.as_bytes().get((t / gap) as usize)
            {
                r.key(&[*key]);
            }
            if t % interval == 0 {
                let n = covered(t);
                r.screen = ScreenRow::new(&format!("$ {}", &typed[..n as usize]));
                r.report(n);
            }
            r.e.tick(ms(t));
            shown |= !r.e.shadow().cells.is_empty();
            let marked = r.e.shadow().cells.iter().any(|c| c.underline);
            assert!(!marked, "{interval} {gap} {t}");
        }
        assert!(shown && !r.e.waiting(), "{interval} {gap}");
    }
}

#[test]
fn other_scripts_follow_what_is_shown_without_taking_it_back() {
    let mut r = Rig::warm();
    for b in b"bc" {
        r.key(&[*b]);
    }
    r.shows("$ abc", 5);
    for text in ["中", "é"] {
        r.key(text.as_bytes());
        r.shows("$ abc", 5);
    }
    // Nothing is added to it until the peer has caught up.
    r.key(b"d");
    r.shows("$ abc", 5);
    r.screen = ScreenRow::new("$ ab");
    r.report(2);
    r.shows("$ abc", 5);
    r.settle("$ abc中éd");
    r.empty();
    // In an answer they are as hidden as anything else.
    let mut r = Rig::new("Password: ", 300);
    for text in ["s", "中", "e"] {
        r.key(text.as_bytes());
        r.empty();
        r.settle("Password: ");
        r.empty();
    }
}

#[test]
fn tab_and_enter_hold_only_the_proven_line() {
    for key in *b"\t\r" {
        let mut r = Rig::new("$ ", 300);
        for b in b"ca" {
            r.key(&[*b]);
        }
        r.settle("$ ca");
        for b in b"t al" {
            r.key(&[*b]);
        }
        r.shows("$ cat al", 8);
        r.key(&[key]);
        r.shows("$ cat al", 8);
        r.key(b"Q");
        r.shows("$ cat al", 8);
        r.screen = ScreenRow::new("$ cat");
        r.report(2);
        r.shows("$ cat al", 8);
        r.e.tick(ms(700));
        assert!(r.e.shadow().cells.iter().all(|c| c.underline));
        r.screen = ScreenRow::new(if key == b'\t' {
            "$ cat alpha"
        } else {
            "Password: "
        });
        r.report(3);
        r.empty();
        r.key(b"X");
        r.empty();
    }
}

#[test]
fn consecutive_deletes_survive_a_late_matching_prefix() {
    let mut r = Rig::new("$ echo brown ", 300);
    r.key(b"f");
    r.settle("$ echo brown f");
    r.key(b"o");
    r.key(b"x");
    r.key(&[127]);
    r.key(&[127]);
    r.shows("$ echo brown f", 14);
    r.screen = ScreenRow::new("$ echo brown fo");
    r.report(1);
    r.shows("$ echo brown f", 14);
    r.key(&[127]);
    r.shows("$ echo brown", 13);
    r.screen = ScreenRow::new("$ echo brown fox");
    r.report(2);
    r.shows("$ echo brown", 13);
    r.screen = ScreenRow::new("$ echo brown fo");
    r.report(4);
    r.shows("$ echo brown", 13);
}
