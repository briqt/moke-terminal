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
