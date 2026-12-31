// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Layout-independent decisions after the platform resolves a character.
#[derive(Debug, PartialEq, Eq)]
pub enum TerminalShortcut {
    Copy,
    Paste,
    Interrupt,
}

/// On non-Latin layouts, keep the shortcut at the corresponding Latin key
/// position. A Latin remapping (e.g. Dvorak) takes priority over position.
pub fn shortcut_letter(symbol: Option<char>, position: Option<char>) -> Option<char> {
    symbol.map(|c| {
        if c.is_alphabetic() && !c.is_ascii() {
            position.unwrap_or(c)
        } else {
            c
        }
        .to_ascii_uppercase()
    })
}

pub fn windows_shortcut(
    letter: Option<char>,
    ctrl: bool,
    shift: bool,
    alt: bool,
    selected: bool,
) -> Option<TerminalShortcut> {
    use TerminalShortcut::*;
    if !ctrl || alt {
        return None;
    }
    match letter {
        Some('C') if shift || selected => Some(Copy),
        Some('C') => Some(Interrupt),
        Some('V') => Some(Paste),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{TerminalShortcut::*, *};
    #[test]
    fn layout_and_modifiers() {
        for (layout, character, position, shift, alt, selected, result) in [
            ("US", 'c', 'C', false, false, false, Some(Interrupt)),
            ("US", 'c', 'C', false, false, true, Some(Copy)),
            ("US", 'C', 'C', true, false, false, Some(Copy)),
            (
                "US-International",
                'V',
                'V',
                true,
                false,
                false,
                Some(Paste),
            ),
            ("US-International", '©', 'C', false, true, false, None),
            ("German", '@', 'Q', false, true, false, None),
            ("German", 'v', 'V', false, false, false, Some(Paste)),
            ("Dvorak", 'j', 'C', false, false, true, None),
            ("Dvorak", 'k', 'V', false, false, true, None),
            ("Dvorak", 'c', 'I', false, false, true, Some(Copy)),
            ("Russian", 'с', 'C', false, false, false, Some(Interrupt)),
            ("US", 'c', 'C', false, true, true, None),
        ] {
            let letter = shortcut_letter(Some(character), Some(position));
            assert_eq!(
                windows_shortcut(letter, true, shift, alt, selected),
                result,
                "{layout} {character}"
            );
        }
    }
}
