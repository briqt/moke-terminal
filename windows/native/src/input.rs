// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::Key;
use moke_kernel::session::Input;
use moke_vt::engine::{ConsoleKey, VtInput};
use windows::Win32::{
    Foundation::CloseHandle,
    System::Diagnostics::ToolHelp::*,
    UI::{
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::{
            SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
        },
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
}
impl std::ops::Deref for Stroke {
    type Target = Key;
    fn deref(&self) -> &Key {
        &self.raw
    }
}
impl Stroke {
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
        Self {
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

// Query only direct descendants of the live console owner. Its process
// handle is retained by the PTY. A GUI application is not the reader.
pub fn other_foreground(shell: u32) -> bool {
    use windows::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible},
    };
    use windows_core::BOOL;
    // Even a console-only reader can own USER objects. Exclude children
    // with visible top-level windows, without inspecting window contents.
    unsafe extern "system" fn check(window: HWND, param: LPARAM) -> BOOL {
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut owner));
            (owner != param.0 as u32 || !IsWindowVisible(window).as_bool()).into()
        }
    }
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return true;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as _,
            ..Default::default()
        };
        let mut valid = Process32FirstW(snapshot, &mut entry);
        let mut found = false;
        while valid.is_ok() {
            if entry.th32ParentProcessID == shell
                && EnumWindows(Some(check), LPARAM(entry.th32ProcessID as isize)).is_ok()
            {
                found = true;
                break;
            }
            valid = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
        found
    }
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
