// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Terminal schemes use stable identifiers on disk and 0xRRGGBB in memory.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::LazyLock};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SchemePair {
    pub name: String,
    pub dark: String,
    pub light: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ExtraScheme {
    pub name: String,
    pub id: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct TerminalSchemes {
    pub pairs: Vec<SchemePair>,
    /// These choices only replace the dark side of a pair.
    pub more: Vec<ExtraScheme>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub ansi: [u32; 16],
    pub fg: u32,
    pub bg: u32,
}

impl Palette {
    /// ANSI, the standard six-level RGB cube and gray ramp, then the
    /// foreground, background and a neutral cursor on the opposite ground.
    pub fn table(&self) -> [[u8; 3]; 259] {
        let rgb = |value: u32| {
            let [_, r, g, b] = value.to_be_bytes();
            [r, g, b]
        };
        let mut table = [[0; 3]; 259];
        table[..16].copy_from_slice(&self.ansi.map(rgb));
        let levels = [0, 95, 135, 175, 215, 255];
        for (i, color) in table[16..232].iter_mut().enumerate() {
            *color = [levels[i / 36], levels[i / 6 % 6], levels[i % 6]];
        }
        for (i, color) in table[232..256].iter_mut().enumerate() {
            *color = [8 + 10 * i as u8; 3];
        }
        table[256] = rgb(self.fg);
        table[257] = rgb(self.bg);
        let [r, g, b] = table[257].map(u32::from);
        let brightness = 241 * r * r + 691 * g * g + 68 * b * b;
        table[258] = if brightness < 130 * 130 * 1000 {
            [255; 3]
        } else {
            [0; 3]
        };
        table
    }
}

struct Catalog {
    list: TerminalSchemes,
    palettes: BTreeMap<String, Palette>,
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Data {
        pairs: Vec<SchemePair>,
        more: Vec<String>,
        schemes: BTreeMap<String, Colors>,
    }
    #[derive(Deserialize)]
    struct Colors {
        ansi: [String; 16],
        fg: String,
        bg: String,
    }
    fn rgb(hex: String) -> u32 {
        u32::from_str_radix(hex.strip_prefix('#').unwrap(), 16).unwrap()
    }

    let data: Data = serde_json::from_str(include_str!("colors/schemes.json")).unwrap();
    let more = data
        .more
        .into_iter()
        .map(|id| {
            let name = match id.as_str() {
                "nord" => "Nord",
                "ayu_dark" => "Ayu",
                "monokai" => "Monokai",
                "april_dark" => "April",
                "rose_pine" => "Rosé Pine",
                "owl" => "Owl",
                "seafoam" => "Seafoam",
                "night" => "Night",
                _ => &id,
            }
            .to_owned();
            ExtraScheme { name, id }
        })
        .collect();
    let palettes = data
        .schemes
        .into_iter()
        .map(|(id, c)| {
            (
                id,
                Palette {
                    ansi: c.ansi.map(rgb),
                    fg: rgb(c.fg),
                    bg: rgb(c.bg),
                },
            )
        })
        .collect();
    Catalog {
        list: TerminalSchemes {
            pairs: data.pairs,
            more,
        },
        palettes,
    }
});

pub fn schemes() -> &'static TerminalSchemes {
    &CATALOG.list
}

/// Only the built-in pair follows the interface tone. Empty tone selects ink.
pub fn palette(id: &str, tone: &str) -> Palette {
    let (id, mut colors) = match CATALOG.palettes.get(id) {
        Some(&colors) => (id, colors),
        None => ("default", CATALOG.palettes["default"]),
    };
    colors.bg = match (id, tone) {
        ("default", "paper") => 0x0e0d0b,
        ("default", "bamboo") => 0x0a0e0d,
        ("default", "hills") => 0x0a0d11,
        ("default", "dusk") => 0x0e0c11,
        ("default_light", "paper") => 0xfefdfb,
        ("default_light", "bamboo") => 0xfbfefd,
        ("default_light", "hills") => 0xfcfdfe,
        ("default_light", "dusk") => 0xfdfcff,
        _ => colors.bg,
    };
    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_palette_is_listed_once() {
        let list = schemes();
        assert_eq!((list.pairs.len(), list.more.len()), (8, 9));
        let mut ids = list
            .pairs
            .iter()
            .flat_map(|p| [&p.dark, &p.light])
            .chain(list.more.iter().map(|e| &e.id))
            .collect::<Vec<_>>();
        ids.sort();
        assert!(ids.into_iter().eq(CATALOG.palettes.keys()));
        for (id, colors) in &CATALOG.palettes {
            assert_eq!(palette(id, "ink"), *colors);
            assert!(
                colors
                    .ansi
                    .iter()
                    .chain([&colors.fg, &colors.bg])
                    .all(|&c| c <= 0xffffff)
            );
        }
        assert_eq!(palette("missing", "paper"), palette("default", "paper"));
        assert_eq!(palette("default", "paper").bg, 0x0e0d0b);
        assert_eq!(palette("default_light", "paper").bg, 0xfefdfb);
        assert_eq!(palette("xterm", "paper").bg, 0);
    }

    /// Status lines of multiplexers and monitors print black on a color. The
    /// same colors must stay legible as text.
    #[test]
    fn default_colors_carry_text_and_black_text() {
        let luminance = |rgb: u32| {
            let part = |shift: u32, weight: f64| {
                let c = f64::from((rgb >> shift) & 0xff) / 255.;
                weight
                    * if c <= 0.04045 {
                        c / 12.92
                    } else {
                        ((c + 0.055) / 1.055).powf(2.4)
                    }
            };
            part(16, 0.2126) + part(8, 0.7152) + part(0, 0.0722) + 0.05
        };
        let ratio = |a, b| {
            let (a, b) = (luminance(a), luminance(b));
            a.max(b) / a.min(b)
        };
        for id in ["default", "default_light"] {
            let p = palette(id, "ink");
            for &color in p.ansi[1..7].iter().chain(&p.ansi[9..15]) {
                assert!(ratio(color, p.bg) >= 4.5, "{id} {color:06x} as text");
                assert!(ratio(p.ansi[0], color) >= 3.5, "{id} black on {color:06x}");
            }
        }
    }

    #[test]
    fn neutral_cursor_follows_background_brightness() {
        let mut p = palette("default", "");
        for (dark, light) in [
            (0x818181, 0x828282),
            (0x009c00, 0x009d00),
            (0xff2a00, 0xff2b00),
        ] {
            p.bg = dark;
            assert_eq!(p.table()[258], [255; 3]);
            p.bg = light;
            assert_eq!(p.table()[258], [0; 3]);
        }
    }
}
