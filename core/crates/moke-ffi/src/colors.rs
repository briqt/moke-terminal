// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use moke_domain::colors::{self, Contrast, ExtraScheme, SchemePair, TerminalSchemes};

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

#[uniffi::remote(Enum)]
pub enum Contrast {
    System,
    Standard,
    High,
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

#[uniffi::export]
pub fn resolve_contrast(setting: Contrast, system_high: bool) -> bool {
    colors::resolve(setting, system_high)
}
