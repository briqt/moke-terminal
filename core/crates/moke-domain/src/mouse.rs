// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whose a movement of the mouse is in a desktop terminal. A terminal only
//! knows that whatever is in it asked for the mouse. When that is tmux with
//! its mouse on, it is asked of every program alike, and tmux would take a
//! drag for its own way to select. Only its report on the current pane tells
//! whether the program there wants the mouse.

/// What the screen itself tells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseScreen {
    /// It asked for the mouse.
    pub reports: bool,
    /// Its full screen has no history of its own.
    pub alternate: bool,
}

/// What tmux last told of the pane in front, in a session opened here and set
/// up for scrolling. Without a current report there is none of this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MousePane {
    pub wants_mouse: bool,
    /// Panes in its window.
    pub panes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wheel {
    /// The lines this terminal keeps.
    History,
    /// Up and down keys for a program that knows no mouse.
    Arrows,
    Program,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftButton {
    /// Selects here. The program never hears of it.
    Select,
    /// Selects here too. A click that selected nothing goes to the program
    /// once the button is up.
    SelectOrClick,
    Program,
}

pub fn wheel(screen: MouseScreen, shift: bool) -> Wheel {
    if shift {
        Wheel::History
    } else if screen.reports {
        Wheel::Program
    } else if screen.alternate {
        Wheel::Arrows
    } else {
        Wheel::History
    }
}

/// Decided when the button goes down. It stays so until it is up again.
pub fn left_button(screen: MouseScreen, shift: bool, pane: Option<MousePane>) -> LeftButton {
    if shift || !screen.reports {
        return LeftButton::Select;
    }
    match pane {
        // With more of them side by side, a selection here would run on into
        // the next pane.
        Some(pane) if !pane.wants_mouse && pane.panes == 1 => LeftButton::SelectOrClick,
        _ => LeftButton::Program,
    }
}

/// The click that a press may still turn out to be, by the cell it was in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PendingClick(Option<(i32, i32)>);

impl PendingClick {
    /// `clicks` counts the presses in a row. The second and third select a
    /// word and a line, and the program got the first already.
    pub fn press(&mut self, button: LeftButton, clicks: u32, cell: (i32, i32)) {
        let single = button == LeftButton::SelectOrClick && clicks < 2;
        self.0 = single.then_some(cell);
    }
    /// A button that has been elsewhere drags, even if it comes back.
    pub fn moved(&mut self, cell: (i32, i32)) {
        self.0 = self.0.filter(|at| *at == cell);
    }
    /// Whether the program gets the press and the release now.
    pub fn release(&mut self, cell: (i32, i32)) -> bool {
        self.moved(cell);
        self.0.take().is_some()
    }
    /// Another pane is in front now, or the button is not ours any more.
    pub fn cancel(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROMPT: MouseScreen = MouseScreen {
        reports: false,
        alternate: false,
    };
    const FULL: MouseScreen = MouseScreen {
        reports: false,
        alternate: true,
    };
    const MOUSE: MouseScreen = MouseScreen {
        reports: true,
        alternate: true,
    };

    #[test]
    fn a_direct_program_gets_what_it_asked_for() {
        let at_prompt = MouseScreen {
            alternate: false,
            ..MOUSE
        };
        for (screen, turned, pressed) in [
            (PROMPT, Wheel::History, LeftButton::Select),
            (FULL, Wheel::Arrows, LeftButton::Select),
            (MOUSE, Wheel::Program, LeftButton::Program),
            (at_prompt, Wheel::Program, LeftButton::Program),
        ] {
            assert_eq!(wheel(screen, false), turned, "{screen:?}");
            assert_eq!(left_button(screen, false, None), pressed, "{screen:?}");
            // Shift keeps both here, whatever runs.
            assert_eq!(wheel(screen, true), Wheel::History, "{screen:?}");
            let shifted = left_button(screen, true, None);
            assert_eq!(shifted, LeftButton::Select, "{screen:?}");
        }
    }

    #[test]
    fn tmux_keeps_the_wheel_and_leaves_the_selection_here() {
        use LeftButton::*;
        // tmux has the full screen and the mouse, whatever is in its panes.
        for (wants_mouse, panes, pressed) in [
            // A prompt, or a full-screen program that knows no mouse.
            (false, 1, SelectOrClick),
            (true, 1, Program),
            // Several panes: tmux selects within one.
            (false, 2, Program),
            (true, 2, Program),
        ] {
            let pane = Some(MousePane { wants_mouse, panes });
            assert_eq!(wheel(MOUSE, false), Wheel::Program);
            assert_eq!(left_button(MOUSE, false, pane), pressed, "{pane:?}");
            assert_eq!(left_button(MOUSE, true, pane), Select, "{pane:?}");
        }
    }

    #[test]
    fn only_a_single_click_that_selected_nothing_goes_on() {
        let pressed = |button, clicks| {
            let mut click = PendingClick::default();
            click.press(button, clicks, (4, 2));
            click
        };
        let mut click = pressed(LeftButton::SelectOrClick, 1);
        click.moved((4, 2));
        assert!(click.release((4, 2)));
        // Once.
        assert!(!click.release((4, 2)));
        for (button, clicks) in [
            (LeftButton::SelectOrClick, 2),
            (LeftButton::SelectOrClick, 3),
            (LeftButton::Select, 1),
            (LeftButton::Program, 1),
        ] {
            assert!(
                !pressed(button, clicks).release((4, 2)),
                "{button:?} {clicks}"
            );
        }
        let mut dragged = pressed(LeftButton::SelectOrClick, 1);
        dragged.moved((5, 2));
        dragged.moved((4, 2));
        assert!(!dragged.release((4, 2)));
        assert!(!pressed(LeftButton::SelectOrClick, 1).release((4, 3)));
        let mut switched = pressed(LeftButton::SelectOrClick, 1);
        switched.cancel();
        assert!(!switched.release((4, 2)));
    }

    #[test]
    fn without_a_report_or_the_mouse_of_tmux_only_the_screen_counts() {
        // Not read yet, out of date, of another pane, or not one of ours.
        assert_eq!(left_button(MOUSE, false, None), LeftButton::Program);
        // With the mouse of tmux off, the screen tells by itself.
        for wants_mouse in [false, true] {
            let pane = Some(MousePane {
                wants_mouse,
                panes: 1,
            });
            assert_eq!(left_button(FULL, false, pane), LeftButton::Select);
        }
        assert_eq!(wheel(FULL, false), Wheel::Arrows);
    }
}
