// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! A sidebar row is derived from the session, never from its position on screen.
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Titles(HashMap<String, usize>);
pub struct Title<'a> {
    pub custom: &'a str,
    pub remote_session: &'a str,
    pub program_title: &'a str,
    pub directory: &'a str,
    pub home: &'a str,
    pub fallback: &'a str,
    pub ungrouped_host: &'a str,
}
impl Titles {
    pub fn next_title(&mut self, source: Title<'_>) -> String {
        let dir = source.directory.trim_end_matches(['\\', '/']);
        let home = source.home.trim_end_matches(['\\', '/']);
        let leaf = if source.directory == "/" {
            "/"
        } else if dir == home || dir.eq_ignore_ascii_case(home) && dir.contains('\\') {
            ""
        } else {
            dir.rsplit(['\\', '/']).next().unwrap_or("")
        };
        let mut name = [
            source.custom,
            source.remote_session,
            source.program_title,
            leaf,
            source.fallback,
        ]
        .into_iter()
        .map(str::trim)
        .find(|v| !v.is_empty())
        .unwrap_or("")
        .to_owned();
        if !source.ungrouped_host.is_empty() && name != source.ungrouped_host {
            name.push_str(" · ");
            name.push_str(source.ungrouped_host);
        }
        let count = self.0.entry(name.clone()).or_default();
        *count += 1;
        if *count > 1 {
            format!("{name} · {count}")
        } else {
            name
        }
    }
}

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
    fn root_and_host_fallback_do_not_repeat() {
        let title = |directory| {
            Titles::default().next_title(Title {
                custom: "",
                remote_session: "",
                program_title: "",
                directory,
                home: "/home",
                fallback: "server",
                ungrouped_host: "server",
            })
        };
        assert_eq!(title("/home"), "server");
        assert_eq!(title("/"), "/ · server");
        assert_eq!(
            Titles::default().next_title(Title {
                custom: "",
                remote_session: "",
                program_title: "",
                directory: "/",
                home: "/home",
                fallback: "bash",
                ungrouped_host: ""
            }),
            "/"
        );
    }
    #[test]
    fn local_and_remote_title_order() {
        let mut titles = Titles::default();
        for (custom, remote, reported, path, host, want) in [
            ("", "", "", r"C:\Home", "", "pwsh"),
            ("", "", "", r"C:\Home\api", "", "api"),
            ("", "", "api", "other", "", "api · 2"),
            ("", "work", "app", "dir", "", "work"),
            ("mine", "work", "app", "dir", "", "mine"),
            ("", "work", "app", "dir", "server", "work · server"),
        ] {
            assert_eq!(
                titles.next_title(Title {
                    custom,
                    remote_session: remote,
                    program_title: reported,
                    directory: path,
                    home: r"C:\Home",
                    fallback: "pwsh",
                    ungrouped_host: host
                }),
                want
            )
        }
    }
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
