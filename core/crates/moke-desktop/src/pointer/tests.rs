// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn fine_scroll_keeps_the_fraction_when_changing_direction() {
    assert_eq!(advance(0, 10, 0, 8), (1, 112));
    assert_eq!(advance(-1, 10, 112, -4), (0, 116));
    assert_eq!(advance(-1, 10, 116, -8), (-1, 0));
    assert_eq!(advance(-1, 10, 112, 112), (0, 0));
    assert_eq!(advance(-9, 10, 0, 240), (1, 0));
    assert_eq!(crop_pixels(112, 18), 16);
}

#[test]
fn a_wheel_fraction_and_a_deferred_click_stay_on_their_original_route() {
    use PointerAction::*;
    let grid = Grid {
        binding: 1,
        frame_id: 1,
        first: 0,
        rows: 24,
        cols: 80,
        history: 80,
        shift: 0,
        screen: MouseScreen {
            reports: true,
            alternate: true,
        },
        any_motion: false,
        button_motion: true,
    };
    let mut motion = Motion::default();
    let pane = Some(MousePane {
        wants_mouse: false,
        panes: 1,
    });
    let p = Pointer {
        action: Down,
        button: 1,
        col: 2,
        row: 3,
        lines: 0,
        clicks: 1,
        modifiers: 0,
    };
    let mut step = |p| motion.route(grid, p, pane, None, || 3);
    assert!(matches!(step(p), Dispatch::Begin(_)));
    assert!(matches!(
        step(Pointer { action: Up, ..p }),
        Dispatch::Click(_)
    ));
    assert!(matches!(step(p), Dispatch::Begin(_)));
    assert!(matches!(
        step(Pointer {
            action: Move,
            col: 3,
            ..p
        }),
        Dispatch::Drag
    ));
    assert!(matches!(
        step(Pointer { action: Up, ..p }),
        Dispatch::Finish
    ));
    let fine = Pointer {
        action: Smooth,
        lines: 80,
        ..p
    };
    assert!(matches!(step(fine), Dispatch::Ignore));
    assert!(matches!(
        step(Pointer {
            modifiers: 2,
            ..fine
        }),
        Dispatch::History(240)
    ));
    assert!(matches!(step(fine), Dispatch::Ignore));
    assert!(matches!(
        step(fine),
        Dispatch::Report(Input::Encode(
            VtInput::Mouse {
                button: 64,
                x: 3,
                y: 4,
                pressed: true
            },
            1
        ))
    ));
    assert!(matches!(step(p), Dispatch::Begin(_)));
    motion.cancel_buttons();
    assert!(matches!(
        motion.route(grid, Pointer { action: Up, ..p }, pane, None, || 3),
        Dispatch::Ignore
    ));
    // Forty units left on the same terminal complete its next wheel step.
    assert!(matches!(
        motion.route(grid, fine, pane, None, || 3),
        Dispatch::Report(Input::Encode(VtInput::Mouse { button: 64, .. }, 1))
    ));
}
