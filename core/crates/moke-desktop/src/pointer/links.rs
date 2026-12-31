// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only actions have no selection side effects. Only an openable
//! target on a confirmed grid can take a click away from the terminal.
use super::{Grid, PointerAction};
use moke_kernel::{
    selection::{Link, VtFrameCell, link_at},
    session::Session,
};
use moke_vt::Span;
use std::sync::Arc;

impl Grid {
    pub async fn link(self, session: &Session, (col, row): (i32, i32)) -> Option<Link> {
        if self.frame_id == 0 || !(0..self.cols).contains(&col) || !(0..self.rows).contains(&row) {
            return None;
        }
        let at = VtFrameCell {
            binding: self.binding,
            frame_id: self.frame_id,
            first_row: self.first,
            rows: self.rows,
            row: self.first + row,
            col,
        };
        link_at(session, at).await.ok()?
    }
}

#[derive(Default)]
pub struct Hover {
    pub point: Option<(i32, i32)>,
    pub spans: Arc<[Span]>,
    pressed: bool,
}

impl Hover {
    pub fn update(&mut self, link: Option<Link>) -> bool {
        let spans = link
            .filter(|l| l.opens)
            .map(|l| l.spans)
            .unwrap_or_default();
        if spans.as_slice() == &*self.spans {
            return false;
        }
        self.spans = spans.into();
        true
    }

    pub fn press(&mut self, link: Option<Link>) -> Option<String> {
        let link = link.filter(|l| l.opens)?;
        self.pressed = true;
        Some(link.url)
    }

    /// Even after the modifier is released, the program must not receive
    /// a mouse-up for a press it never saw.
    pub fn consume(&mut self, action: PointerAction, button: u8) -> bool {
        if button != 1 {
            return false;
        }
        match action {
            PointerAction::Move => self.pressed,
            PointerAction::Up | PointerAction::Lost => std::mem::take(&mut self.pressed),
            PointerAction::Down => {
                self.pressed = false;
                false
            }
            _ => false,
        }
    }
}

#[test]
fn copy_only_links_never_capture_a_click() {
    use PointerAction::{Move, Up};
    let mut hover = Hover::default();
    let link = |opens| {
        Some(Link {
            url: "https://example.org".into(),
            opens,
            spans: vec![Span {
                row: 1,
                start: 2,
                end: 5,
            }],
        })
    };
    assert!(!hover.update(link(false)));
    assert!(hover.press(link(false)).is_none());
    assert!(!hover.consume(Up, 1));
    assert!(hover.update(link(true)));
    assert!(!hover.update(link(true)));
    assert!(hover.press(link(true)).is_some());
    assert!(hover.update(None));
    assert!(!hover.consume(Up, 2));
    assert!(hover.consume(Move, 1));
    assert!(hover.consume(Up, 1));
    assert!(!hover.consume(Up, 1));
}
