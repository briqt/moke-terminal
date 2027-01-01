// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A line starts with a typed prefix, then a paste, an optional second
//! paste, typed letters and Return. The worker can pause at any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Complete,
    Empty,
    Failed,
    Blur,
    Interrupt,
    Rebind,
    Prompt,
}

#[derive(Debug, Clone, Copy)]
pub struct Line {
    pub event: Event,
    pub second: bool,
    pub letters: usize,
    /// How many items have left the channel when the event occurs.
    pub taken: usize,
    /// An activation can be observed before its message reaches the worker.
    pub refresh: bool,
}

pub fn lines(mut seed: u64) -> impl Iterator<Item = Line> {
    use Event::*;
    (0..48).map(move |_| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let bits = (seed >> 32) as usize;
        let event = [Complete, Empty, Failed, Blur, Interrupt, Rebind, Prompt][bits % 7];
        let second = matches!(event, Complete | Blur) && bits & 8 != 0;
        let letters = 1 + (bits >> 4) % 3;
        let queued = letters + usize::from(second);
        let taken = match event {
            Blur => 1 + (bits >> 8) % queued,
            Prompt => 0,
            _ => (bits >> 8) % (queued + 2),
        };
        Line {
            event,
            second,
            letters,
            taken,
            refresh: bits & 128 != 0,
        }
    })
}

/// Each run contains both answers, a backlog that loses a key or
/// a paste, and clipboard replies that arrive out of order.
#[derive(Clone, Debug)]
pub struct Round {
    pub accept: bool,
    pub excess: usize,
    pub paste_at_limit: bool,
    pub after: String,
    pub replies: [usize; 3],
}

pub fn rounds(mut seed: u64) -> impl Iterator<Item = Round> {
    (0..4).map(move |i| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let bits = (seed >> 32) as usize;
        Round {
            accept: i & 1 != 0,
            excess: 1 + bits % 44,
            paste_at_limit: i & 2 != 0,
            after: format!("p{}q", bits % 1000),
            replies: [[2, 0, 1], [1, 2, 0], [2, 1, 0]][bits % 3],
        }
    })
}

/// What happens around the questions of a window. Each line and each key has a letter of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// A paste that has to ask, which nobody ever agrees to.
    Lines(char, char),
    Line(char),
    Key(char),
    /// The window asks something else, and takes the keyboard for that long.
    Question,
}

pub struct Dice(pub u64);
impl Dice {
    pub fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as usize % sides
    }

    /// The last question is followed by input that has nothing to wait for.
    pub fn acts(&mut self) -> Vec<Act> {
        let mut letters = ('a'..='z').chain('A'..='Z');
        let mut next = || letters.next().unwrap();
        let mut acts = vec![];
        for section in (0..2 + self.roll(2)).rev() {
            for _ in 0..1 + self.roll(3) {
                acts.push(match self.roll(5) {
                    0 | 1 if section != 0 => Act::Lines(next(), next()),
                    2 => Act::Line(next()),
                    _ => Act::Key(next()),
                });
            }
            if section != 0 {
                acts.push(Act::Question);
            }
        }
        acts
    }
}

/// Lines never arrive without an answer, nor does the key that follows them. Whatever does
/// not follow any arrives in order, and a question begins that anew.
pub fn verify(acts: &[Act], got: &str) {
    let (mut behind, mut asked) = (false, false);
    let mut order = got.chars();
    for act in acts {
        let (letter, expected) = match *act {
            Act::Lines(a, b) => {
                assert!(!got.contains([a, b]), "{acts:?} sent {got:?}");
                (behind, asked) = (true, true);
                continue;
            }
            Act::Question => {
                behind = false;
                continue;
            }
            Act::Key(c) if behind && std::mem::take(&mut asked) => (c, Some(false)),
            // This one withdrew the question, or went with it.
            Act::Key(c) => (c, (!behind).then_some(true)),
            Act::Line(c) => {
                asked = false;
                (c, (!behind).then_some(true))
            }
        };
        let came = got.contains(letter);
        assert!(
            expected.is_none_or(|e| e == came),
            "{acts:?} sent {got:?}, {letter}"
        );
        if came {
            assert_eq!(order.next(), Some(letter), "{acts:?} sent {got:?}");
        }
    }
    assert_eq!(order.next(), None, "{acts:?} sent {got:?}");
}
