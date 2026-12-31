// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::Key;
use moke_kernel::session::Input;
use moke_vt::engine::{ConsoleKey, VtInput};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::*,
    WindowsAndMessaging::{
        SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    },
};
pub const SHIFT: u32 = 4;
const CTRL: u32 = 8;
const ALT: u32 = 16;

impl Key {
    pub fn up(self) -> bool {
        matches!(self.message, 0x101 | 0x105)
    }
    pub fn ctrl(self) -> bool {
        self.modifiers & CTRL != 0
    }
    pub fn shift(self) -> bool {
        self.modifiers & SHIFT != 0
    }
    pub fn alt(self) -> bool {
        self.modifiers & ALT != 0 || self.scan_flags & (1 << 29) != 0
    }
}

#[derive(Clone, Copy)]
pub struct Stroke {
    raw: Key,
    symbol: Option<char>,
    pub letter: Option<char>,
    pub paste: Option<u32>,
}
impl std::ops::Deref for Stroke {
    type Target = Key;
    fn deref(&self) -> &Key {
        &self.raw
    }
}
/// What the terminal does with a press itself. Every other key goes to the program.
#[derive(Debug, PartialEq)]
pub enum Local {
    Copy,
    Paste(u32),
    /// Whole pages of local scrollback, up when positive.
    Pages(i32),
}
impl Stroke {
    pub fn interrupt(&self) -> bool {
        self.letter == Some('C') && self.ctrl() && !self.shift() && !self.alt()
    }
    pub fn local(&self, selected: bool, alternate: bool) -> Option<Local> {
        use moke_domain::keyboard::{TerminalShortcut, windows_shortcut};
        if self.up() {
            return None;
        }
        if windows_shortcut(self.letter, self.ctrl(), self.shift(), self.alt(), selected)
            == Some(TerminalShortcut::Copy)
        {
            return Some(Local::Copy);
        }
        if let Some(sequence) = self.paste {
            return Some(Local::Paste(sequence));
        }
        match self.vk {
            // A full-screen program has no local scrollback to show.
            33 | 34 if self.shift() && !self.ctrl() && !self.alt() && !alternate => {
                Some(Local::Pages(if self.vk == 33 { 1 } else { -1 }))
            }
            _ => None,
        }
    }
    fn resolve(k: Key, symbol: Option<char>) -> Self {
        let position = match k.scan_flags >> 16 & 255 {
            0x2e => Some('C'),
            0x2f => Some('V'),
            _ => None,
        };
        let letter = moke_domain::keyboard::shortcut_letter(symbol, position);
        // The console also needs ETX when the shortcut came from a
        // non-Latin key position rather than a literal C.
        let symbol = if k.ctrl() && !k.alt() && letter == Some('C') {
            letter
        } else {
            symbol
        };
        use moke_domain::keyboard::{TerminalShortcut, windows_shortcut};
        let paste = windows_shortcut(letter, k.ctrl(), k.shift(), k.alt(), false)
            == Some(TerminalShortcut::Paste)
            || (k.shift() && !k.ctrl() && !k.alt() && k.vk == 45);
        Self {
            paste: paste.then(crate::clipboard_sequence),
            raw: k,
            symbol,
            letter,
        }
    }
}

fn translate(
    layout: HKL,
    vk: u32,
    scan: u32,
    state: &[u8; 256],
    flags: u32,
) -> (i32, Option<char>) {
    let mut out = [0; 8];
    let n = unsafe { ToUnicodeEx(vk, scan, state, &mut out, flags, Some(layout)) };
    let c = (n != 0)
        .then(|| char::decode_utf16(out).next()?.ok())
        .flatten();
    (n, c)
}

#[derive(Default)]
pub struct Keys {
    held: std::collections::HashMap<u32, Stroke>,
    layout: Option<HKL>,
    altgr: bool,
    dead: bool,
}
impl Keys {
    pub fn alt_gr(&mut self, k: Key) -> bool {
        self.probe(unsafe { GetKeyboardLayout(0) });
        self.altgr && k.alt() && k.ctrl() && unsafe { GetKeyState(0xa5) } < 0
    }
    fn probe(&mut self, layout: HKL) {
        if self.layout != Some(layout) {
            self.layout = Some(layout);
            self.dead = false;
            let mut both = [0; 256];
            both[17] = 128;
            both[18] = 128;
            // Probe without advancing the layout's dead-key state.
            self.altgr = (48..=90).chain(186..=226).any(|vk| {
                let (_, c) = translate(layout, vk, 0, &both, 4);
                c.is_some_and(|c| {
                    !c.is_control() && Some(c) != translate(layout, vk, 0, &[0; 256], 4).1
                })
            });
        }
    }

    pub fn claim(&mut self, k: Key, composing: bool) -> Option<Stroke> {
        let layout = unsafe { GetKeyboardLayout(0) };
        let right = unsafe { GetKeyState(0xa5) } < 0;
        self.resolve(k, composing, layout, right)
    }
    fn resolve(&mut self, k: Key, composing: bool, layout: HKL, right: bool) -> Option<Stroke> {
        if k.up() {
            return self.held.remove(&k.vk).map(|s| Stroke { raw: k, ..s });
        }
        if composing
            || k.vk == 0xe5
            || !matches!(k.message, 0x100 | 0x104)
            || (k.alt() && matches!(k.vk, 0x73 | 0x20))
        {
            return None;
        }
        self.probe(layout);
        // Windows synthesizes a left Control before right Alt. On layouts
        // with AltGr, let Windows handle that modifier and its release.
        if self.altgr && (k.vk == 17 || right && (k.vk == 18 || k.ctrl() && k.alt())) {
            return None;
        }
        let scan = k.scan_flags >> 16 & 255;
        let mut state = [0; 256];
        state[16] = if k.shift() { 128 } else { 0 };
        state[20] = unsafe { GetKeyState(20) } as u8 & 1;
        if !(k.ctrl() || k.alt() || matches!(k.vk,8|9|13|16..=18|27|33..=40|45|46|112..=135)) {
            self.dead = translate(layout, k.vk, scan, &state, 4).0 < 0;
            return None;
        }
        if self.dead && !matches!(k.vk, 16..=18) {
            // TranslateMessage will be skipped. Consume the pending accent
            // in this input queue, without delivering a synthetic space.
            translate(layout, 32, 57, &[0; 256], 0);
            self.dead = false;
        }
        let symbol = translate(layout, k.vk, scan, &state, 4).1;
        let stroke = Stroke::resolve(k, symbol);
        self.held.insert(k.vk, stroke);
        Some(stroke)
    }
}

pub fn wheel_lines(rows: u16) -> i32 {
    let mut lines = 3u32;
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&mut lines as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    lines.min(rows.into()) as i32
}

pub fn encode(k: Stroke) -> Input {
    let up = k.up();
    let vk = k.vk;
    let scan = (k.scan_flags >> 16) & 255;
    let ext = k.scan_flags & (1 << 24) != 0;
    let mods = ((k.modifiers >> 1) as u8 & 6) | if k.alt() { 8 } else { 0 };
    let physical = match vk {
        8 => "DEL",
        9 => "TAB",
        13 => "ENTER",
        27 => "ESCAPE",
        32 => "SPACE",
        33 => "PAGE_UP",
        34 => "PAGE_DOWN",
        35 => "MOVE_END",
        36 => "MOVE_HOME",
        37 => "DPAD_LEFT",
        38 => "DPAD_UP",
        39 => "DPAD_RIGHT",
        40 => "DPAD_DOWN",
        45 => "INSERT",
        46 => "FORWARD_DEL",
        _ => "",
    };
    let unit = match vk {
        8 if k.ctrl() => 127,
        8 | 9 | 13 | 27 => vk as u16,
        _ => k.symbol.map_or(0, |symbol| {
            if k.ctrl()
                && let Ok(bytes) = moke_vt::engine::encode_character(symbol as u32, true, 4)
                && let [control] = bytes.as_slice()
            {
                return u16::from(*control);
            }
            u16::try_from(symbol as u32).unwrap_or_default()
        }),
    };
    let state = (if k.ctrl() { 8 } else { 0 })
        | (if k.alt() { 2 } else { 0 })
        | (if k.shift() { 16 } else { 0 })
        | (if ext { 256 } else { 0 });
    let fallback = if up || matches!(vk, 16..=18) {
        None
    } else if vk == 13 && k.shift() && !k.ctrl() && !k.alt() {
        Some(VtInput::Character {
            scalar: 10,
            physical: false,
            modifiers: 0,
        })
    } else if !physical.is_empty() || (112..=123).contains(&vk) {
        Some(VtInput::Physical {
            key: if physical.is_empty() {
                format!("F{}", vk - 111)
            } else {
                physical.into()
            },
            modifiers: mods,
        })
    } else {
        k.symbol.map(|symbol| VtInput::Character {
            scalar: symbol as u32,
            physical: true,
            modifiers: mods,
        })
    };
    // The console expects generic VK_SHIFT, VK_CONTROL and VK_MENU.
    // The scan code and enhanced-key bit preserve the side of the key.
    Input::Keys(
        vec![ConsoleKey {
            virtual_key: vk as u16,
            scan_code: scan as u16,
            unit,
            down: !up,
            state,
            repeat: (k.scan_flags as u16).max(1),
        }],
        fallback,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Copy, paste and local scrollback, and nothing else, stay in the terminal.
    #[test]
    fn every_other_key_goes_to_the_program() {
        for (selected, alternate) in [(false, false), (true, false), (false, true), (true, true)] {
            for vk in 1..255u32 {
                for modifiers in (0..=28).step_by(4) {
                    let symbol = (65..=90).contains(&vk).then(|| char::from(vk as u8));
                    let stroke = Stroke::resolve(
                        Key {
                            message: 256,
                            vk,
                            scan_flags: 1,
                            modifiers,
                        },
                        symbol,
                    );
                    let expected = match (modifiers, vk) {
                        (12, 67) => Some(Local::Copy),
                        (8, 67) if selected => Some(Local::Copy),
                        (8 | 12, 86) | (4, 45) => Some(Local::Paste(1)),
                        (4, 33) if !alternate => Some(Local::Pages(1)),
                        (4, 34) if !alternate => Some(Local::Pages(-1)),
                        _ => None,
                    };
                    assert_eq!(
                        stroke.local(selected, alternate),
                        expected,
                        "key {vk} modifiers {modifiers}"
                    );
                }
            }
        }
    }
    #[test]
    fn cyrillic_interrupt_uses_etx() {
        let stroke = Stroke::resolve(
            Key {
                message: 256,
                vk: 67,
                scan_flags: 46 << 16 | 1,
                modifiers: 8,
            },
            Some('с'),
        );
        let Input::Keys(keys, _) = encode(stroke) else {
            panic!()
        };
        assert_eq!(keys[0].unit, 3);
    }
    #[test]
    fn shifted_and_control_units() {
        for (vk, symbol, modifiers, expected) in
            [(190, '>', 20, 62), (189, '_', 12, 31), (219, '[', 8, 27)]
        {
            let stroke = Stroke::resolve(
                Key {
                    message: 256,
                    vk,
                    scan_flags: 1,
                    modifiers,
                },
                Some(symbol),
            );
            let Input::Keys(keys, Some(VtInput::Character { scalar, .. })) = encode(stroke) else {
                panic!()
            };
            assert_eq!(keys[0].unit, expected);
            assert_eq!(scalar, symbol as u32);
        }
    }
}
