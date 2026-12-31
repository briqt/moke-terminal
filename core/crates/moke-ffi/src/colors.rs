// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_domain::colors::{self, ExtraScheme, SchemePair, TerminalSchemes};

#[uniffi::remote(Record)]
pub struct SchemePair {
    pub name: String,
    pub dark: String,
    pub light: String,
}

#[uniffi::remote(Record)]
pub struct ExtraScheme {
    pub name: String,
    pub id: String,
}

#[uniffi::remote(Record)]
pub struct TerminalSchemes {
    pub pairs: Vec<SchemePair>,
    pub more: Vec<ExtraScheme>,
}

#[derive(uniffi::Record)]
pub struct TerminalPalette {
    pub ansi: Vec<u32>,
    pub fg: u32,
    pub bg: u32,
}

#[uniffi::export]
pub fn terminal_schemes() -> TerminalSchemes {
    colors::schemes().clone()
}

#[uniffi::export]
pub fn terminal_palette(id: String, tone: String) -> TerminalPalette {
    let palette = colors::palette(&id, &tone);
    TerminalPalette {
        ansi: palette.ansi.to_vec(),
        fg: palette.fg,
        bg: palette.bg,
    }
}

/// The engine seed uses signed, opaque ARGB entries.
#[uniffi::export]
pub fn terminal_color_table(id: String, tone: String) -> Vec<i32> {
    colors::palette(&id, &tone)
        .table()
        .into_iter()
        .map(|[r, g, b]| i32::from_be_bytes([255, r, g, b]))
        .collect()
}

/// What high contrast makes of `ink` on `paper`, both 0xRRGGBB, outside of a
/// terminal. Running text in the usual color goes further than any other.
#[cfg(feature = "vt")]
#[uniffi::export]
pub fn high_contrast_ink(ink: u32, paper: u32, usual: bool) -> u32 {
    let style = moke_vt::Style {
        fg: if usual { -1 } else { 0 },
        bg: -1,
        underline: -1,
        flags: 0,
        protected: false,
    };
    moke_vt::engine::high_contrast(style, "A", ink, paper)
}

#[cfg(all(test, feature = "vt"))]
mod tests {
    use super::*;
    use moke_vt::{Style, engine::high_contrast};

    fn luminance(rgb: u32) -> f64 {
        let [_, r, g, b] = rgb.to_be_bytes();
        let [r, g, b] = [r, g, b].map(|v| {
            let v = f64::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    #[test]
    fn high_contrast_meets_each_schemes_text_targets() {
        let schemes = terminal_schemes();
        let ids = schemes
            .pairs
            .iter()
            .flat_map(|s| [&s.dark, &s.light])
            .chain(schemes.more.iter().map(|m| &m.id));
        for id in ids {
            let p = terminal_palette(id.clone(), String::new());
            let paper = luminance(p.bg);
            let ratio = |fg| {
                let ink = luminance(fg);
                (ink.max(paper) + 0.05) / (ink.min(paper) + 0.05)
            };
            for (index, &fg) in std::iter::once(&p.fg).chain(&p.ansi).enumerate() {
                let style = Style {
                    fg: index as i32 - 1,
                    bg: -1,
                    underline: -1,
                    flags: 0,
                    protected: false,
                };
                let target: f64 = if index == 0 { 18. } else { 7. };
                let ink = high_contrast(style, "A", fg, p.bg);
                assert!(
                    ratio(ink) >= target.min(ratio(0).max(ratio(0xffffff))),
                    "{id} {index}"
                );
                if ratio(fg) >= target {
                    assert_eq!(ink, fg);
                }
                let [_, r, g, b] = fg.to_be_bytes();
                let [r, g, b] = [r, g, b].map(|c| (u16::from(c) * 2 / 3) as u8);
                let dim = u32::from_be_bytes([0, r, g, b]);
                let ink = high_contrast(Style { flags: 4, ..style }, "A", dim, p.bg);
                assert!(ratio(ink) >= 4.5, "{id} {index} dim");
            }
        }
    }
}
