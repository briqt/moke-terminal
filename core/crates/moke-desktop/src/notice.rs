// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether a failed operation is worth telling, and where. Every desktop
//! shell asks here and shows the text of `place.code` from [`crate::message`].

/// Where a failure is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Nowhere. The result can be seen, and there is nothing to do about it.
    Silent,
    /// Beside what it is about, a session, a form or a list.
    InPlace,
    /// Over the page, for a failure that would cost something unnoticed.
    Float,
}

/// `place` names the operation and `code` is its original error code, empty
/// when the request was never accepted. `attached` tells whether the session,
/// form or list it belongs to is still there.
pub fn route(place: &str, code: &str, attached: bool) -> Route {
    use Route::{Float, InPlace, Silent};
    let gone = matches!(code, "stale" | "missing");
    // A refused launch can leave no tab to tell the user what happened.
    if matches!(code, "" | "cancelled" | "closed" | "expired")
        || code == "busy" && !matches!(place, "launch" | "login")
    {
        return Silent;
    }
    match place {
        // An empty clipboard or a target that moved on inserts nothing.
        "paste" | "drop" | "upload" if gone || !attached => Silent,
        "paste" | "drop" | "copy" if matches!(code, "no_text" | "changed") => Silent,
        "copy" | "undo" if gone => Silent,
        // The original session is gone, so there is nothing to duplicate.
        "duplicate" if gone => Silent,
        // The session shows why it did not start.
        "launch" | "duplicate" if code == "already_open" => Silent,
        "launch" | "duplicate" if attached => InPlace,
        // What the terminal reports after the input it was about has gone.
        "terminal" if gone || matches!(code, "changed" | "scroll" | "context" | "no_text") => {
            Silent
        }
        "close" if gone => Silent,
        // The settled question or the changed list has its own text.
        "answer" | "control" if matches!(code, "stale" | "controlChallenge") => Silent,
        "login" if code == "stale" => Silent,
        "disconnect" if code == "missing" => Silent,
        "report" if gone => Silent,
        // Only what still shows it can say so.
        "terminal" | "close" | "disconnect" | "answer" | "control" | "shells" | "report" => {
            if attached {
                InPlace
            } else {
                Silent
            }
        }
        "start" => InPlace,
        "login" | "manage" | "hosts" if attached => InPlace,
        _ => Float,
    }
}

/// The rows of the picture somebody follows, counted from its top: the one
/// with the cursor and the last one with anything on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watched {
    pub cursor: Option<u16>,
    pub last: Option<u16>,
}

impl Watched {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn new(frame: &moke_vt::Frame, cropped: bool) -> Self {
        let drawn = |c: &moke_vt::Cell| {
            const MARKS: u16 = 16 | 64 | 128 | 7 << 8;
            !c.text.trim().is_empty() || c.style.bg != -1 || c.style.flags & MARKS != 0
        };
        // A partial scroll exposes one more row at the bottom.
        let count = (usize::from(frame.size.rows) + usize::from(cropped)).min(frame.rows.len());
        let cursor = frame.cursor.row - frame.first;
        Self {
            cursor: (frame.visible && (0..count as i32).contains(&cursor)).then_some(cursor as u16),
            last: frame
                .rows
                .iter()
                .take(count)
                .rposition(|row| row.cells.iter().any(drawn))
                .map(|row| row as u16),
        }
    }
}

/// Where the rows of a pane are, in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Rows {
    pub height: i32,
    /// Above the first row.
    pub top: i32,
    pub cell: i32,
}

/// Choose the bottom edge when the strip fits there. `reach` includes
/// the distance to the edge. A persistent end notice prefers the bottom;
/// the same picture and geometry always put it in the same place.
/// Other notices prefer the top and keep their side as the cursor moves.
pub fn below(
    watched: Watched,
    rows: Rows,
    reach: i32,
    was: Option<bool>,
    prefer_bottom: bool,
) -> bool {
    let start = |row: u16| rows.top + i32::from(row) * rows.cell;
    let top = |row: Option<u16>| row.is_some_and(|row| start(row) < reach);
    let bottom =
        |row: Option<u16>| row.is_some_and(|row| start(row) + rows.cell > rows.height - reach);
    if prefer_bottom {
        return reach <= rows.height && !bottom(watched.cursor) && !bottom(watched.last);
    }
    let follows = watched.cursor.or(watched.last);
    match was {
        None => top(watched.cursor) || top(watched.last),
        Some(false) => top(follows) && !bottom(follows),
        Some(true) => !bottom(follows) || top(follows),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Route::*;

    /// Place, codes, then the route with and without what it belongs to.
    const TABLE: &[(&str, &[&str], Route, Route)] = &[
        // The window and its host.
        ("window", &["busy", "closed"], Silent, Silent),
        ("window", &["host"], Float, Float),
        ("start", &["terminal"], InPlace, InPlace),
        // Preferences and their files.
        ("settings", &["read", "write"], Float, Float),
        ("settings", &["", "busy"], Silent, Silent),
        (
            "storage",
            &[
                "read",
                "write",
                "recovered",
                "tooBroad",
                "unverified",
                "layoutWrite",
            ],
            Float,
            Float,
        ),
        ("layout", &["read"], Float, Float),
        (
            "layout",
            &["", "busy", "closed", "cancelled"],
            Silent,
            Silent,
        ),
        // The clipboard and dropped files.
        (
            "paste",
            &[
                "no_text",
                "busy",
                "changed",
                "expired",
                "cancelled",
                "stale",
                "missing",
                "closed",
            ],
            Silent,
            Silent,
        ),
        (
            "paste",
            &[
                "clipboard",
                "too_large",
                "megapixels",
                "path_quoting",
                "telnet",
                "windowsServer",
                "uploading",
                "interrupted",
            ],
            Float,
            Silent,
        ),
        ("drop", &["stale", "missing", "busy"], Silent, Silent),
        (
            "drop",
            &[
                "clipboard",
                "too_large",
                "path_quoting",
                "telnet",
                "windowsServer",
                "uploading",
            ],
            Float,
            Silent,
        ),
        // What the user asked to send, unless its session is gone.
        (
            "upload",
            &["folder", "source", "too_large", "clipboard"],
            Float,
            Silent,
        ),
        // Its offer is still there to press again.
        (
            "upload",
            &["busy", "stale", "closed", "cancelled", "missing"],
            Silent,
            Silent,
        ),
        // Whoever copied believes that it worked, also after switching away.
        ("copy", &["clipboard", "too_large"], Float, Float),
        (
            "copy",
            &["changed", "busy", "stale", "missing", "closed"],
            Silent,
            Silent,
        ),
        // Reports of the terminal itself.
        (
            "terminal",
            &[
                "ime",
                "input",
                "too_large",
                "resize",
                "frame",
                "render",
                "surface",
            ],
            InPlace,
            Silent,
        ),
        (
            "terminal",
            &["scroll", "context", "changed", "busy", "stale", "closed"],
            Silent,
            Silent,
        ),
        // Opening, closing and restoring sessions.
        (
            "launch",
            &[
                "start",
                "busy",
                "missing",
                "denied",
                "blocked",
                "rejected",
                "unsupported",
                "panic",
            ],
            InPlace,
            Float,
        ),
        (
            "launch",
            &["already_open", "closed", "cancelled"],
            Silent,
            Silent,
        ),
        ("duplicate", &["busy", "missing", "stale"], Silent, Silent),
        (
            "duplicate",
            &["start", "denied", "blocked", "rejected", "unsupported"],
            InPlace,
            Float,
        ),
        ("close", &["closed", "missing", "stale"], Silent, Silent),
        ("close", &["panic"], InPlace, Silent),
        ("disconnect", &["stale", "unsupported"], InPlace, Silent),
        ("disconnect", &["busy", "closed", "missing"], Silent, Silent),
        ("undo", &["expired", "busy", "missing"], Silent, Silent),
        ("undo", &["panic"], Float, Float),
        // A changed host key is no changed selection.
        (
            "login",
            &[
                "busy",
                "changed",
                "revoked",
                "unverified",
                "refused",
                "conflict",
                "missing",
                "read",
                "write",
                "auth",
                "timeout",
                "connect",
                "jumpMissing",
                "keyMissing",
                "agentEmpty",
                "moshMissing",
                "opening",
            ],
            InPlace,
            Float,
        ),
        ("login", &["cancelled", "closed"], Silent, Silent),
        ("answer", &["auth", "timeout"], InPlace, Silent),
        ("answer", &["stale", "busy", "cancelled"], Silent, Silent),
        (
            "control",
            &["auth", "timeout", "changed", "connect", "conflict"],
            InPlace,
            Silent,
        ),
        (
            "control",
            &["stale", "cancelled", "busy", "controlChallenge"],
            Silent,
            Silent,
        ),
        (
            "manage",
            &["unknown", "exists", "invalid", "stale", "write"],
            InPlace,
            Float,
        ),
        ("manage", &["busy", "cancelled"], Silent, Silent),
        ("hosts", &["conflict"], InPlace, Float),
        ("hosts", &["busy"], Silent, Silent),
        // Menus and reports.
        ("shells", &["read"], InPlace, Silent),
        (
            "shells",
            &["busy", "closed", "cancelled", ""],
            Silent,
            Silent,
        ),
        ("report", &["clipboard", "write", "delete"], InPlace, Silent),
        ("report", &["busy", "missing"], Silent, Silent),
    ];

    #[test]
    fn every_failure_goes_where_the_table_says() {
        for (place, codes, attached, gone) in TABLE {
            for code in *codes {
                assert_eq!(route(place, code, true), *attached, "{place} {code}");
                assert_eq!(route(place, code, false), *gone, "{place} {code} gone");
            }
        }
        // A failure nobody has classified is not swallowed.
        assert_eq!(route("window", "unheard", true), Float);
    }

    #[test]
    fn what_is_shown_has_a_text_that_fits_the_place() {
        // These say what the code says everywhere.
        let common = ["login", "answer", "control", "manage"];
        for (place, codes, attached, gone) in TABLE {
            if (*attached, *gone) == (Silent, Silent) || matches!(*place, "window" | "undo") {
                continue;
            }
            for code in codes.iter().filter(|c| **c != "panic") {
                let shown = crate::message::text(&format!("{place}.{code}"), false);
                assert!(shown.is_some(), "{place}.{code} has no text");
                if !common.contains(place) {
                    assert_ne!(
                        shown,
                        crate::message::text(code, false),
                        "{place}.{code} is worded as for a host"
                    );
                }
            }
        }
    }

    #[test]
    fn a_strip_leaves_the_line_somebody_follows_and_then_stays() {
        // Ten rows of 20 below a margin of 10, in a pane of 220. The strip
        // reaches 50 pixels, over the first two rows or the last two.
        let rows = Rows {
            height: 220,
            top: 10,
            cell: 20,
        };
        let at = |cursor, last, was| below(Watched { cursor, last }, rows, 50, was, false);
        // A prompt somewhere below, a full screen, and nothing at all.
        for (cursor, last) in [
            (Some(5), Some(5)),
            (Some(9), Some(9)),
            (None, Some(9)),
            (None, None),
        ] {
            assert!(!at(cursor, last, None), "{cursor:?} {last:?}");
        }
        // The first two rows are under it, the third is not.
        assert!(at(Some(0), Some(0), None) && at(Some(1), Some(1), None));
        assert!(!at(Some(2), Some(2), None));
        // The cursor in the first line of an editor, and output without one.
        assert!(at(Some(0), Some(9), None) && at(None, Some(1), None));
        // Output elsewhere does not move it, only the cursor under it.
        assert!(!at(Some(5), Some(1), Some(false)));
        assert!(at(Some(1), Some(9), Some(false)));
        // It stays below when the cursor leaves the top, up to the last rows.
        assert!(at(Some(1), Some(9), Some(true)) && at(Some(5), Some(9), Some(true)));
        assert!(!at(Some(8), Some(9), Some(true)));
    }

    #[test]
    fn an_ended_session_uses_the_free_space_below_the_visible_output() {
        let rows = Rows {
            height: 220,
            top: 10,
            cell: 20,
        };
        let place = |cursor, last, rows, was| below(Watched { cursor, last }, rows, 50, was, true);
        assert!(place(None, None, rows, None));
        assert!(place(Some(4), Some(4), rows, Some(false)));
        assert!(place(None, Some(7), rows, None)); // touches the strip without overlap
        assert!(!place(Some(0), Some(9), rows, None));
        assert!(!place(Some(9), Some(4), rows, Some(true)));
        assert!(!place(None, Some(9), rows, Some(true)));
        assert!(!place(None, None, Rows { height: 42, ..rows }, None));
        // A resize, a larger font and a return to the original geometry.
        assert!(!place(
            None,
            Some(7),
            Rows {
                height: 219,
                ..rows
            },
            Some(true)
        ));
        assert!(!place(None, Some(7), Rows { cell: 21, ..rows }, Some(true)));
        assert!(place(None, Some(7), rows, Some(false)));
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn followed_rows_come_from_the_shown_picture() {
        let size = moke_vt::Size {
            cols: 20,
            rows: 10,
            cell_width: 8,
            cell_height: 20,
        };
        let watched = |text: &str, first| {
            let mut t = moke_vt::Terminal::new(size, 100).unwrap();
            t.feed(text.as_bytes()).unwrap();
            let w = Watched::new(&t.read_rows(t.version(), first, 10).unwrap(), false);
            (w.cursor, w.last)
        };
        assert_eq!(watched("one\r\ntwo\r\n$ ", 0), (Some(2), Some(2)));
        assert_eq!(watched("", 0), (Some(0), None));
        // An editor with the cursor in its first line.
        assert_eq!(watched("\x1b[10;1Hstatus\x1b[H", 0), (Some(0), Some(9)));
        // A row can be painted without any text, and the cursor hidden.
        assert_eq!(
            watched("\x1b[?25l\x1b[4;1H\x1b[44m\x1b[K", 0),
            (None, Some(3))
        );
        // Scrolled back, the cursor is out of the picture.
        let full = "line\r\n".repeat(30) + "last";
        assert_eq!(watched(&full, 0), (Some(9), Some(9)));
        assert_eq!(watched(&full, -3), (None, Some(9)));
        let mut t = moke_vt::Terminal::new(size, 100).unwrap();
        t.feed(b"first\r\n\x1b[10;1H\r\nlast").unwrap();
        let history = t.read_rows(t.version(), -1, 11).unwrap();
        let aligned = Watched::new(&history, false);
        let partial = Watched::new(&history, true);
        assert_eq!(
            aligned,
            Watched {
                cursor: None,
                last: Some(0)
            }
        );
        assert_eq!(
            partial,
            Watched {
                cursor: Some(10),
                last: Some(10)
            }
        );
        let rows = Rows {
            height: 220,
            top: 10,
            cell: 20,
        };
        assert!(below(aligned, rows, 50, Some(false), true));
        assert!(!below(
            partial,
            Rows { top: 3, ..rows },
            50,
            Some(true),
            true
        ));
    }
}
