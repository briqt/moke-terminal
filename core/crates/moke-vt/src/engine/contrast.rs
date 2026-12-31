// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! High contrast is a display transform. Neither palette queries nor terminal
//! state should see it. All calculations use the pair after video reversal.
use crate::Style;
use std::{cell::Cell, sync::LazyLock};

const DIM: u16 = 4;
const HIDDEN: u16 = 32;

fn linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

static LINEAR: LazyLock<[f64; 256]> =
    LazyLock::new(|| std::array::from_fn(|i| linear(i as f64 / 255.0)));

fn rgb(c: u32) -> [f64; 3] {
    let [_, r, g, b] = c.to_be_bytes();
    let table = &*LINEAR;
    [r, g, b].map(|v| table[v as usize])
}

fn luminance([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn ratio(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

// OKLab matrices. Scaling both chromatic axes by the same positive
// factor changes OKLCH chroma without changing hue.
fn lab([r, g, b]: [f64; 3]) -> [f64; 3] {
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ]
}

fn raw(light: f64, a: f64, b: f64) -> [f64; 3] {
    let l = (light + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (light - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (light - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
    ]
}

fn quantize(rgb: [f64; 3]) -> u32 {
    let [r, g, b] = rgb.map(|c| {
        let c = c.clamp(0., 1.);
        let v = if c <= 0.0031308 {
            12.92 * c
        } else {
            1.055 * c.powf(1. / 2.4) - 0.055
        };
        (255. * v).round_ties_even() as u8
    });
    u32::from_be_bytes([0, r, g, b])
}

fn gamut(light: f64, a: f64, b: f64, chroma: f64) -> u32 {
    let inside = |rgb: [f64; 3]| rgb.iter().all(|v| (-0.0001..=1.0001).contains(v));
    let original = raw(light, a, b);
    if inside(original) || chroma == 0. {
        return quantize(original);
    }
    // Find the smallest number of 0.002 chroma steps back into sRGB.
    let (mut lo, mut hi) = (0, (chroma / 0.002).ceil() as u32);
    let at = |steps: u32| {
        let scale = (1. - f64::from(steps) * 0.002 / chroma).max(0.);
        raw(light, a * scale, b * scale)
    };
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if inside(at(mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    quantize(at(hi))
}

fn lift(fg: u32, bg: u32, want: f64) -> u32 {
    let color = rgb(fg);
    let paper = luminance(rgb(bg));
    if ratio(luminance(color), paper) >= want {
        return fg;
    }
    let up = paper < 0.18;
    let mut best = if up { 0xffffff } else { 0 };
    if ratio(if up { 1. } else { 0. }, paper) < want {
        return best;
    }
    let [light, a, b] = lab(color);
    let chroma = a.hypot(b);
    let (mut lo, mut hi) = if up { (light, 1.) } else { (0., light) };
    for _ in 0..18 {
        let mid = (lo + hi) * 0.5;
        let trial = gamut(mid, a, b, chroma);
        let meets = ratio(luminance(rgb(trial)), paper) >= want;
        if meets {
            best = trial;
        }
        if up == meets {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    best
}

// Keep a bounded cache local to the rendering thread. An exact key check
// makes collisions harmless even with arbitrary true colors from the PTY.
thread_local! {
    static CACHE: [Cell<(u64,u32)>; 1024] = const { [const { Cell::new((0,0)) }; 1024] };
}

fn cached(fg: u32, bg: u32, twice_ratio: u8) -> u32 {
    let key =
        u64::from(twice_ratio) << 48 | u64::from(fg & 0xffffff) << 24 | u64::from(bg & 0xffffff);
    let index = (key.wrapping_mul(0x9e3779b97f4a7c15) >> 54) as usize;
    CACHE.with(|cache| {
        let (saved, mut result) = cache[index].get();
        if saved != key {
            result = lift(fg & 0xffffff, bg, f64::from(twice_ratio) * 0.5);
            cache[index].set((key, result));
        }
        result | (fg & 0xff000000)
    })
}

/// The cluster can contain a variation selector or a keycap after a text base.
pub(super) fn eligible(style: Style, mut chars: impl Iterator<Item = u32>) -> bool {
    if style.flags & HIDDEN != 0 {
        return false;
    }
    let Some(cp) = chars.next() else {
        return false;
    };
    if cp == 9
        || moke_glyph::classify(cp)
        || matches!(cp,
            0x25a0..=0x25ff | 0xe0b0..=0xe0d7 | 0x1fb00..=0x1fbff |
            0xfffc | 0x10eeee | 0x231a..=0x231b | 0x23e9..=0x23ec | 0x23f0 | 0x23f3 |
            0x2614..=0x2615 | 0x2648..=0x2653 | 0x267f | 0x2693 | 0x26a1 |
            0x26aa..=0x26ab | 0x26bd..=0x26be | 0x26c4..=0x26c5 | 0x26ce |
            0x26d4 | 0x26ea | 0x26f2..=0x26f3 | 0x26f5 | 0x26fa | 0x26fd |
            0x2705 | 0x270a..=0x270b | 0x2728 | 0x274c | 0x274e | 0x2753..=0x2755 |
            0x2757 | 0x2795..=0x2797 | 0x27b0 | 0x27bf | 0x2b1b..=0x2b1c |
            0x2b50 | 0x2b55 | 0x1f004 | 0x1f0cf | 0x1f18e | 0x1f191..=0x1f19a |
            0x1f1e6..=0x1f1ff | 0x1f201..=0x1f251 | 0x1f300..=0x1faff
        )
    {
        return false;
    }
    !chars.any(|c| matches!(c, 0xfe0f | 0x20e3))
}

pub(super) fn ink(style: Style, fg: u32, bg: u32) -> u32 {
    let target = if style.flags & DIM != 0 {
        9
    } else if style.fg == -1 && style.bg == -1 {
        36
    } else {
        14
    };
    cached(fg, bg, target)
}

/// Apply high contrast to the final desktop cell, including any overlays.
/// Both RGB and opaque ARGB inputs retain the foreground's alpha byte.
pub fn high_contrast(style: Style, text: &str, fg: u32, bg: u32) -> u32 {
    if eligible(style, text.chars().map(u32::from)) {
        ink(style, fg, bg)
    } else {
        fg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: Style = Style {
        fg: -1,
        bg: -1,
        underline: -1,
        flags: 0,
        protected: false,
    };

    #[test]
    fn background_and_target_are_part_of_the_cache_key() {
        let color = Style { fg: 8, ..TEXT };
        let dim = Style {
            flags: DIM,
            ..color
        };
        for _ in 0..2 {
            let ink = |s, bg| high_contrast(s, "文", 0xff707070, bg);
            assert_eq!(ink(TEXT, 0xff000000), 0xffeeeeee);
            assert_eq!(ink(color, 0xff000000), 0xff959595);
            assert_eq!(ink(dim, 0xff000000), 0xff757575);
            assert_eq!(ink(color, 0xffffffff), 0xff595959);
            assert_eq!(ink(TEXT, 0xff404040), 0xffffffff);
            assert_eq!(ink(TEXT, 0xffeeeeee), 0xff000000);
        }
    }

    #[test]
    fn keep_tiles_hidden_text_and_pictographs_intact() {
        for text in [
            "\t",
            "─",
            "▌",
            "⢇",
            "\u{e0b0}",
            "\u{e0c1}",
            "\u{1fb82}",
            "🧑‍💻",
            "☀️",
            "1️⃣",
            "\u{10eeee}",
            "\u{fffc}",
        ] {
            assert_eq!(high_contrast(TEXT, text, 1, 2), 1, "{text}");
        }
        assert_eq!(
            high_contrast(
                Style {
                    flags: HIDDEN,
                    ..TEXT
                },
                "X",
                1,
                2
            ),
            1
        );
        assert_ne!(high_contrast(TEXT, "x\u{301}", 1, 2), 1);
    }
}
