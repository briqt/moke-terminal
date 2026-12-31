// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A sidebar row is derived from the session, never from its position on screen.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Working,
    Blocked,
    Permission,
    Answer,
    Login,
    Done,
    Failed,
    Idle,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Activity {
    pub disconnected: bool,
    pub ended: bool,
    pub report: Option<Signal>,
    pub seen: bool,
    pub alert: bool,
    pub notification: bool,
    pub completed: bool,
    pub exit_code: Option<i32>,
    pub foreground: bool,
    pub alternate: bool,
    pub output: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mark {
    None,
    Disconnected,
    Ended,
    Progress,
    Attention,
    Unread,
    Failed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Detail {
    Directory,
    Working,
    Blocked,
    Permission,
    Answer,
    Login,
    Done,
    Failed,
    Notification,
    Bell,
    Finished,
    FullScreen,
    Running,
    Output,
    Disconnected,
    Ended,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Decoration {
    pub mark: Mark,
    pub detail: Detail,
    pub bold: bool,
}
pub fn decorate(a: Activity) -> Decoration {
    use Detail as D;
    use Mark as M;
    use Signal::*;
    let (mark, detail, bold) = if a.disconnected {
        (M::Disconnected, D::Disconnected, false)
    } else if a.ended {
        (M::Ended, D::Ended, false)
    } else if let Some(report) = a.report {
        match report {
            Working => (M::Progress, D::Working, false),
            Blocked => (M::Attention, D::Blocked, true),
            Permission => (M::Attention, D::Permission, true),
            Answer => (M::Attention, D::Answer, true),
            Login => (M::Attention, D::Login, true),
            Done if !a.seen => (M::Unread, D::Done, true),
            Failed if !a.seen => (M::Failed, D::Failed, true),
            Done | Failed | Idle => (M::None, D::Directory, false),
        }
    } else if !a.seen && a.alert {
        (
            M::Attention,
            if a.notification {
                D::Notification
            } else {
                D::Bell
            },
            true,
        )
    } else if !a.seen && a.completed && !a.foreground {
        match a.exit_code {
            Some(0) => (M::Unread, D::Done, true),
            Some(_) => (M::Failed, D::Failed, true),
            None => (M::Unread, D::Finished, true),
        }
    } else if a.alternate {
        (
            M::None,
            if a.foreground {
                D::FullScreen
            } else {
                D::Directory
            },
            false,
        )
    } else {
        let unread = !a.seen && a.output;
        (
            if unread { M::Unread } else { M::None },
            if a.foreground {
                D::Running
            } else if unread {
                D::Output
            } else {
                D::Directory
            },
            false,
        )
    };
    Decoration { mark, detail, bold }
}

/// A normal exit is deliberate after user input, regardless of exit status.
pub fn keep_after_exit(typed: bool, crashed: bool) -> bool {
    !typed || crashed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn foreground_and_unseen_rows() {
        let base = Activity::default();
        for (a, mark, detail, bold) in [
            (base, "none", "directory", false),
            (
                Activity {
                    foreground: true,
                    ..base
                },
                "none",
                "running",
                false,
            ),
            (
                Activity {
                    alternate: true,
                    foreground: true,
                    output: true,
                    ..base
                },
                "none",
                "fullScreen",
                false,
            ),
            (
                Activity {
                    foreground: true,
                    output: true,
                    ..base
                },
                "unread",
                "running",
                false,
            ),
            (
                Activity {
                    foreground: true,
                    completed: true,
                    exit_code: Some(1),
                    ..base
                },
                "none",
                "running",
                false,
            ),
            (
                Activity {
                    alert: true,
                    alternate: true,
                    ..base
                },
                "attention",
                "bell",
                true,
            ),
            (
                Activity {
                    alert: true,
                    notification: true,
                    ..base
                },
                "attention",
                "notification",
                true,
            ),
            (
                Activity {
                    completed: true,
                    ..base
                },
                "unread",
                "finished",
                true,
            ),
            (
                Activity {
                    completed: true,
                    exit_code: Some(0),
                    ..base
                },
                "unread",
                "done",
                true,
            ),
            (
                Activity {
                    completed: true,
                    exit_code: Some(1),
                    ..base
                },
                "failed",
                "failed",
                true,
            ),
            (
                Activity {
                    output: true,
                    ..base
                },
                "unread",
                "output",
                false,
            ),
            (
                Activity {
                    seen: true,
                    completed: true,
                    output: true,
                    alert: true,
                    ..base
                },
                "none",
                "directory",
                false,
            ),
            (
                Activity {
                    disconnected: true,
                    report: Some(Signal::Working),
                    ..base
                },
                "disconnected",
                "disconnected",
                false,
            ),
            (
                Activity {
                    ended: true,
                    alert: true,
                    ..base
                },
                "ended",
                "ended",
                false,
            ),
        ] {
            let row = decorate(a);
            assert_eq!(
                serde_json::json!([row.mark, row.detail, row.bold]),
                serde_json::json!([mark, detail, bold]),
                "{a:?}"
            );
        }
    }
    #[test]
    fn explicit_state_replaces_inference() {
        use Signal::*;
        for (state, seen, mark, detail) in [
            (Working, false, "progress", "working"),
            (Blocked, true, "attention", "blocked"),
            (Permission, true, "attention", "permission"),
            (Answer, false, "attention", "answer"),
            (Login, false, "attention", "login"),
            (Done, false, "unread", "done"),
            (Failed, false, "failed", "failed"),
            (Idle, false, "none", "directory"),
            (Failed, true, "none", "directory"),
            (Done, true, "none", "directory"),
        ] {
            let row = decorate(Activity {
                report: Some(state),
                seen,
                alert: true,
                output: true,
                foreground: true,
                ..Default::default()
            });
            assert_eq!(
                serde_json::json!([row.mark, row.detail]),
                serde_json::json!([mark, detail])
            );
        }
    }
    #[test]
    fn exit_classification() {
        assert!(keep_after_exit(false, false));
        assert!(!keep_after_exit(true, false));
        assert!(keep_after_exit(true, true));
    }
}
