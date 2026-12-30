// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! What goes on in a session, as its row in the sidebar tells it. Every desktop app feeds this
//! with what it observes and shows what comes out.

use moke_domain::{
    RouteHost, SessionRowInput, SessionRowText, TmuxWirePane,
    desktop_session::{Activity, Signal, decorate},
    session_row, session_row_directory, session_row_field,
};
use moke_kernel::session::{ProgramStatus, Snapshot, display_label};
use moke_vt::{
    engine::EngineEffect,
    status::{ProgramNeed, ProgramState},
};
use serde_json::{Value, json};
use tokio::time::Instant;

/// What runs in a session of this computer.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Foreground {
    /// Empty while the shell itself waits for a command.
    pub program: String,
    pub directory: Option<String>,
    /// It can't be told whether something runs.
    pub unknown: bool,
}

impl Foreground {
    pub fn unknown() -> Self {
        Self {
            unknown: true,
            ..Self::default()
        }
    }
}

/// What names a row apart from what goes on in the session.
#[derive(Default)]
pub struct Names<'a> {
    pub custom: &'a str,
    /// The name of the host, or that of the shell.
    pub label: &'a str,
    /// None for a session of this computer.
    pub host: Option<&'a RouteHost>,
    pub mosh: bool,
    pub remote_session: &'a str,
    pub pane: Option<&'a TmuxWirePane>,
    pub home: &'a str,
    /// The name of this computer, for a shell in a system of its own that hides its programs.
    pub computer: Option<&'a str>,
}

#[derive(Default)]
pub struct Status {
    /// What the terminal is titled, without what can't be seen.
    pub title: String,
    /// Where the shell of this computer was at its last prompt.
    pub directory: String,
    pub changed: bool,
    foreground: Foreground,
    since: Option<Instant>,
    alternate: bool,
    version: Option<i64>,
    alert: Option<String>,
    output: bool,
    completed: bool,
    /// The user has seen it. Until then a shell of this computer only starts up: what it runs and
    /// prints on the way to its prompt is no news, unless a program stays in front.
    met: bool,
    report: Option<ProgramStatus>,
    /// The last report of a program that has gone. The terminal keeps it until a key is pressed.
    over: Option<ProgramStatus>,
    percent: Option<u8>,
    shell_title: String,
    waiting: Option<(&'static str, u64)>,
    remote_directory: String,
}

fn signal(p: &ProgramStatus) -> Signal {
    match p.state {
        ProgramState::Idle => Signal::Idle,
        ProgramState::Working => Signal::Working,
        ProgramState::Blocked => match p.need {
            Some(ProgramNeed::Permission) => Signal::Permission,
            Some(ProgramNeed::Answer) => Signal::Answer,
            Some(ProgramNeed::Login) => Signal::Login,
            None => Signal::Blocked,
        },
        ProgramState::Done => Signal::Done,
        ProgramState::Failed => Signal::Failed,
    }
}

/// The user in the title that a prompt sets, if it names this computer. A program that reached
/// another one reports the name of that.
fn prompt_user<'a>(title: &'a str, computer: &str) -> &'a str {
    title
        .split_once('@')
        .filter(|(_, rest)| {
            !computer.is_empty()
                && rest
                    .split_once(':')
                    .is_some_and(|(host, _)| host.eq_ignore_ascii_case(computer))
        })
        .map_or("", |(user, _)| user)
}

impl Status {
    /// Hands over what was observed. The title and the place stay until another session has its own.
    pub fn take(&mut self) -> Self {
        let next = Self {
            title: self.title.clone(),
            directory: self.directory.clone(),
            ..Self::default()
        };
        std::mem::replace(self, next)
    }

    /// Another session begins where this one was.
    pub fn restart(&mut self) {
        *self = Self {
            directory: std::mem::take(&mut self.directory),
            ..Self::default()
        };
    }

    /// The user sees it now. What is news is none any more.
    pub fn seen(&mut self) {
        self.met = true;
        self.output = false;
        self.completed = false;
        self.alert = None;
        self.changed = true;
    }

    /// What runs in front, empty while the shell waits for a command.
    pub fn program(&self) -> &str {
        &self.foreground.program
    }

    /// Where the session of this computer is: the directory of the program in it, if that is known.
    pub fn place(&self) -> &str {
        let directory = self.foreground.directory.as_deref();
        directory.unwrap_or(&self.directory)
    }

    pub fn sample(&mut self, current: Foreground, seen: bool) {
        self.met |= seen;
        if current.unknown {
            if let Some(path) = &current.directory {
                self.directory.clone_from(path);
                self.shell_title.clone_from(&self.title);
                self.changed |= current != self.foreground;
                self.foreground = current;
            }
            return;
        }
        if self.foreground.program != current.program {
            if current.program.is_empty() {
                self.completed = self.met && !seen && !self.alternate && self.report.is_none();
                let over = |p: &ProgramStatus| {
                    !matches!(p.state, ProgramState::Done | ProgramState::Failed)
                };
                if self.report.as_ref().is_some_and(over) {
                    self.over = self.report.take();
                }
            } else {
                self.completed = false;
            }
            self.since = Some(Instant::now());
        }
        if current.program.is_empty() {
            self.changed |= !self.met && self.output;
            self.output &= self.met;
            self.shell_title.clone_from(&self.title);
            if let Some(path) = &current.directory {
                self.directory.clone_from(path);
            }
        }
        self.changed |= current != self.foreground;
        self.foreground = current;
    }

    /// Something came while nobody looked.
    fn printed(&mut self) {
        let news = self.met || !self.foreground.program.is_empty();
        if news && !self.alternate && !self.output {
            self.output = true;
            self.changed = true;
        }
    }

    /// Takes in what the terminal shows by now. Says whether another program may run in it.
    pub fn observe(&mut self, snapshot: &Snapshot, remote: bool, seen: bool) -> bool {
        let update = &snapshot.update;
        self.met |= remote || seen;
        let before = self.version.replace(update.text_version);
        let has_output = before.is_some_and(|v| v != update.text_version);
        let waiting = crate::remote::mosh_wait(snapshot.mosh);
        if self.waiting != waiting {
            self.waiting = waiting;
            self.changed = true;
        }
        if self.over != snapshot.program {
            self.over = None;
        }
        let program = snapshot.program.as_ref().filter(|_| self.over.is_none());
        if self.report.as_ref() != program || self.percent != snapshot.percent {
            let since = |p: Option<&ProgramStatus>| p.map(|p| p.since);
            if since(self.report.as_ref()) != since(program) {
                self.since = Some(Instant::now());
            }
            self.report = program.cloned();
            self.percent = snapshot.percent;
            self.changed = true;
            // One that reports its state is the only one listened to.
            if self.report.is_some() {
                self.completed = false;
                self.alert = None;
                self.output = false;
            }
        }
        if self.alternate != update.alternate {
            self.alternate = update.alternate;
            self.changed = true;
        }
        if self.report.is_none() && !seen {
            if has_output {
                self.printed();
            }
            for event in &update.events {
                self.alert = match &event.effect {
                    EngineEffect::Bell => Some(String::new()),
                    EngineEffect::Notification(title, body) => Some(display_label(match &**body {
                        "" => title.as_deref().unwrap_or_default(),
                        body => body,
                    })),
                    _ => continue,
                };
                self.changed = true;
            }
        }
        if remote {
            let paths = update.events.iter().rev();
            let path = paths.into_iter().find_map(|event| match &event.effect {
                EngineEffect::Directory { uri, .. } => session_row_directory(uri),
                _ => None,
            });
            if let Some(path) = path {
                self.changed |= self.remote_directory != path;
                self.remote_directory = path;
            }
        }
        if snapshot.title != self.title {
            let title = display_label(&snapshot.title);
            self.changed |= self.title != title;
            self.title = title;
        }
        has_output || !update.events.is_empty()
    }

    pub fn text(&self, names: &Names<'_>) -> SessionRowText {
        let user = match (names.host, names.computer) {
            (Some(host), _) => &host.endpoint.username,
            (None, Some(computer)) => prompt_user(&self.title, computer),
            (None, None) => "",
        };
        let program_title = if !names.remote_session.is_empty() {
            names.pane.map_or("", |p| p.title.as_str())
        } else if let Some(report) = self.report.as_ref().filter(|r| !r.title.is_empty()) {
            &report.title
        } else if names.host.is_some() {
            &self.title
        } else {
            // At its prompt a shell describes itself. The row has better words.
            let leaf = self.title.rsplit(['\\', '/']).next().unwrap_or("");
            let idle = names.computer.is_none() && self.foreground.program.is_empty();
            if idle
                || self.title == self.shell_title
                || matches!(
                    leaf.to_ascii_lowercase().as_str(),
                    "cmd.exe"
                        | "pwsh.exe"
                        | "powershell.exe"
                        | "bash.exe"
                        | "wsl.exe"
                        | "powershell"
                        | "windows powershell"
                )
            {
                ""
            } else {
                &self.title
            }
        };
        let directory = match names.host {
            // Of a shell in a system of its own, only where it began is known.
            None if user.is_empty() => self.place(),
            None => "",
            Some(_) if names.remote_session.is_empty() => &self.remote_directory,
            Some(_) => names.pane.and_then(|p| p.path.as_deref()).unwrap_or(""),
        };
        session_row(SessionRowInput {
            custom: names.custom,
            remote_session: names.remote_session,
            program_title,
            directory,
            // The home of another computer is only known from its prompt.
            home: if names.host.is_none() { names.home } else { "" },
            label: names.label,
            user,
            address: names.host.map_or("", |h| &h.endpoint.address),
            mosh: names.mosh,
            telnet: names.host.is_some_and(|h| h.telnet),
            ungrouped: false,
        })
    }

    /// What an app gets of a row. How long something has gone on is told apart from it, as that
    /// changes nothing else.
    pub fn row(&self, text: &SessionRowText, custom: &str, end: Option<End>, seen: bool) -> Value {
        let report = self.report.as_ref();
        let named = report.map(|r| r.app.as_str()).filter(|a| !a.is_empty());
        let row = decorate(Activity {
            report: report.map(signal),
            ended: end.is_some(),
            disconnected: end == Some(End::Disconnected),
            seen,
            foreground: !self.foreground.program.is_empty(),
            alternate: self.alternate,
            alert: self.alert.is_some(),
            notification: self.alert.as_ref().is_some_and(|a| !a.is_empty()),
            output: self.output,
            completed: self.completed,
            ..Default::default()
        });
        let message = match report {
            _ if end.is_some() => "",
            Some(p) => &p.message,
            None => self.alert.as_deref().unwrap_or(""),
        };
        let mut value = json!({
            "title": text.title, "idle": text.idle,
            "detailBefore": text.before, "detailAfter": text.after,
            "userTitle": custom, "automaticTitle": text.automatic_title,
            "mark": row.mark, "bold": row.bold, "detail": row.detail,
            "directory": self.place(),
            "program": named.unwrap_or(&self.foreground.program),
            "message": message, "percent": self.percent,
        });
        if let Some((code, seconds)) = self.waiting.filter(|_| end.is_none()) {
            value["moshWait"] = code.into();
            value["moshSeconds"] = seconds.into();
        }
        value
    }

    /// For how long what the row tells has gone on.
    pub fn seconds(&self) -> u64 {
        self.since.map_or(0, |at| at.elapsed().as_secs())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Ended,
    /// The host is out of reach. What runs there may go on.
    Disconnected,
}

/// The second line of a row in words, so long after an app was given the row.
pub fn detail(row: &Value, elapsed: u64, chinese: bool) -> String {
    let word = |zh: &str, en: &str| if chinese { zh } else { en }.to_owned();
    let field = |key: &str| row[key].as_str().unwrap_or_default();
    if !field("message").is_empty() {
        return field("message").into();
    }
    let seconds = row["seconds"].as_u64().unwrap_or_default() + elapsed;
    let duration = match (seconds, chinese) {
        (..60, true) => format!("{seconds} 秒"),
        (..60, false) => format!("{seconds} s"),
        (..3600, true) => format!("{} 分钟", seconds / 60),
        (..3600, false) => format!("{} min", seconds / 60),
        (_, true) => format!("{} 小时", seconds / 3600),
        (_, false) => format!("{} h", seconds / 3600),
    };
    let program = field("program");
    let text = match field("detail") {
        "running" => format!("{program} · {duration}"),
        "working" if row["percent"].is_u64() => format!("{}%", row["percent"]),
        "working" | "fullScreen" => program.into(),
        "blocked" => word("需要处理", "Needs attention"),
        "permission" => word("等待授权", "Waiting for permission"),
        "answer" => word("等待回答", "Waiting for an answer"),
        "login" => word("等待登录", "Waiting for login"),
        "bell" => word("响铃", "Bell"),
        "notification" => word("通知", "Notification"),
        "done" if chinese => format!("已完成 · {duration}前"),
        "done" => format!("Done · {duration} ago"),
        "finished" => word("命令已结束", "Command finished"),
        "failed" => word("失败", "Failed"),
        "disconnected" => word("已断开", "Disconnected"),
        "ended" => word("已结束", "Ended"),
        _ => String::new(),
    };
    match &*text {
        "" if field("idle").is_empty() => session_row_field(field("directory")).into(),
        "" => field("idle").into(),
        _ => text,
    }
}

/// The same for an app that has the row as JSON and wants UTF-16. Returns how many units that
/// takes, and copies them if there is room for all. Zero if there is no such row.
#[cfg(any(windows, target_os = "macos"))]
pub fn copy_detail(row: &[u8], elapsed: u64, chinese: bool, out: &mut [u16]) -> usize {
    let Ok(row) = serde_json::from_slice(row) else {
        return 0;
    };
    let text: Vec<_> = detail(&row, elapsed, chinese).encode_utf16().collect();
    if let Some(out) = out.get_mut(..text.len()) {
        out.copy_from_slice(&text);
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(program: &str, directory: &str) -> Foreground {
        Foreground {
            program: program.into(),
            directory: Some(directory.into()),
            unknown: false,
        }
    }

    #[test]
    fn a_local_row_follows_programs_but_not_the_title_of_an_idle_shell() {
        const HOME: &str = r"C:\Users\dev";
        let wsl = Some("STUDIO");
        for (computer, program, title, want, idle) in [
            (None, "", "Administrator: PowerShell", "Shell", HOME),
            (None, "agent", "Fix the parser", "Fix the parser", HOME),
            (None, "", "MINGW64:/c/Users/dev", "Shell", HOME),
            (None, "less", "powershell", "Shell", HOME),
            // Nothing is known of the programs in there.
            (wsl, "", r"C:\Windows\System32\wsl.exe", "Shell", HOME),
            (wsl, "", "dev@studio: ~", "Shell", "~"),
            (wsl, "", "dev@studio: /srv/api", "api", "/srv/api"),
            (wsl, "", "Fix the parser", "Fix the parser", HOME),
            (wsl, "", "dev@elsewhere: ~", "dev@elsewhere: ~", HOME),
        ] {
            let mut status = Status {
                title: title.into(),
                directory: HOME.into(),
                ..Default::default()
            };
            status.foreground.program = program.into();
            let names = Names {
                label: "Shell",
                home: HOME,
                computer,
                ..Default::default()
            };
            let row = status.text(&names);
            let shown = (row.title.as_str(), row.idle.as_str());
            assert_eq!(shown, (want, idle), "{title}");
        }
        // The prompt left its title behind when this program started.
        let mut status = Status {
            title: "MINGW64:/c/work".into(),
            ..Default::default()
        };
        status.sample(runs("", r"C:\work"), true);
        status.sample(runs("vim", r"C:\work"), true);
        assert_eq!(status.text(&Names::default()).title, "work");
    }

    #[test]
    fn a_title_edit_keeps_the_remote_session_in_front() {
        let pane = TmuxWirePane {
            id: "%1".into(),
            title: "Index tests".into(),
            path: None,
            command: None,
            in_mode: false,
            window_panes: 1,
            wants_mouse: None,
            full_screen: None,
        };
        let status = Status::default();
        // Each edit starts from what the editor was given, never from the whole title.
        for (custom, title) in [
            ("", "tools · Index tests"),
            ("Debug", "tools · Debug"),
            ("Debug 2", "tools · Debug 2"),
        ] {
            let mut text = status.text(&Names {
                custom,
                label: "Cedar",
                remote_session: "tools",
                pane: Some(&pane),
                ..Default::default()
            });
            text.title.push_str(" (2)");
            let row = status.row(&text, custom, None, true);
            assert_eq!(row["title"], format!("{title} (2)"));
            assert_eq!(row["userTitle"], custom);
            assert_eq!(row["automaticTitle"], "Index tests");
        }
    }

    #[test]
    fn a_program_that_ended_is_news_only_where_nobody_looks() {
        let mark = |status: &Status, seen| {
            let row = status.row(&Default::default(), "", None, seen);
            (row["mark"].clone(), row["detail"].clone())
        };
        for (seen, alternate, news) in [
            (false, false, ("unread", "finished")),
            (true, false, ("none", "directory")),
            // Whoever leaves an editor was there.
            (false, true, ("none", "directory")),
        ] {
            let mut status = Status {
                alternate,
                met: true,
                ..Default::default()
            };
            status.sample(runs("make", "/srv"), seen);
            // Nobody could tell for a moment.
            status.sample(Foreground::unknown(), seen);
            assert_eq!(status.foreground.program, "make");
            status.sample(runs("", "/srv/api"), seen);
            assert_eq!(status.place(), "/srv/api");
            assert_eq!(mark(&status, seen), (news.0.into(), news.1.into()));
            status.seen();
            assert_eq!(mark(&status, false), ("none".into(), "directory".into()));
            let end = status.row(&Default::default(), "", Some(End::Disconnected), seen);
            assert_eq!(end["mark"], "disconnected");
        }
    }

    #[test]
    fn a_shell_that_only_started_has_no_news() {
        let mark =
            |status: &Status| status.row(&Default::default(), "", None, false)["mark"].clone();
        // A restored shell nobody looked at prints its prompt, before or after it was looked into.
        let mut status = Status::default();
        status.printed();
        assert_eq!(mark(&status), "none");
        status.sample(runs("", "/srv"), false);
        status.printed();
        assert_eq!(mark(&status), "none");
        // What its profile runs on the way there is part of that.
        let mut status = Status::default();
        status.sample(runs("init", "/srv"), false);
        status.printed();
        status.changed = false;
        status.sample(runs("", "/srv"), false);
        assert!(status.changed);
        assert_eq!(mark(&status), "none");
        // A program that stays has something to say.
        status.sample(runs("tail", "/srv"), false);
        status.printed();
        assert_eq!(mark(&status), "unread");

        // From then on everything counts, down to a job in the background.
        let mut status = Status::default();
        status.sample(runs("", "/srv"), true);
        status.printed();
        assert_eq!(mark(&status), "unread");
        status.seen();
        assert_eq!(mark(&status), "none");
        status.printed();
        assert_eq!(mark(&status), "unread");
        // Another shell in its place starts up again.
        status.restart();
        status.printed();
        assert_eq!(mark(&status), "none");
    }

    #[test]
    fn the_second_line_says_what_the_program_says_first() {
        let path = "/".repeat(900);
        let row = json!({"detail":"output","directory":path});
        assert_eq!(detail(&row, 0, false).len(), path.len());
        for (row, zh, en) in [
            (
                json!({"detail":"blocked","message":"Continue?"}),
                "Continue?",
                "Continue?",
            ),
            (
                json!({"detail":"working","program":"build","percent":0}),
                "0%",
                "0%",
            ),
            (
                json!({"detail":"working","program":"build","percent":null}),
                "build",
                "build",
            ),
            (
                json!({"detail":"directory","idle":"","directory":"oops\nnext"}),
                "",
                "",
            ),
            (
                json!({"detail":"directory","idle":"","directory":"   "}),
                "",
                "",
            ),
            (
                json!({"detail":"output","idle":"","directory":"D:/src"}),
                "D:/src",
                "D:/src",
            ),
            (
                json!({"detail":"output","idle":"~","directory":"D:/src"}),
                "~",
                "~",
            ),
            (
                json!({"detail":"running","program":"make","seconds":30}),
                "make · 40 秒",
                "make · 40 s",
            ),
            (
                json!({"detail":"running","program":"make","seconds":170}),
                "make · 3 分钟",
                "make · 3 min",
            ),
            (
                json!({"detail":"done","seconds":7190}),
                "已完成 · 2 小时前",
                "Done · 2 h ago",
            ),
            (
                json!({"detail":"permission"}),
                "等待授权",
                "Waiting for permission",
            ),
        ] {
            assert_eq!(
                (detail(&row, 10, true), detail(&row, 10, false)),
                (zh.into(), en.into())
            );
        }
    }
}
