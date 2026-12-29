// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::shell::Foreground;
use moke_domain::desktop_session::{self, Activity, Signal};
use moke_domain::{SessionRowInput, SessionRowText, session_row};
use moke_kernel::session::{ProgramStatus, display_label};
use moke_vt::{
    engine::EngineEffect,
    status::{ProgramNeed, ProgramState},
};
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct Status {
    pub due: Option<Instant>,
    pub probe: Option<probe::Task<(u64, Foreground)>>,
    pub epoch: u64,
    pub reported: Option<String>,
    foreground: Foreground,
    since: Option<Instant>,
    alternate: bool,
    version: Option<i64>,
    alert: Option<String>,
    output: bool,
    completed: bool,
    report: Option<ProgramStatus>,
    percent: Option<u8>,
    pub changed: bool,
    shell_title: String,
    mosh_wait: Option<(&'static str, u64)>,
    remote_directory: String,
}
impl Status {
    pub fn invalidate(&mut self) {
        self.epoch += 1;
        self.probe = None;
        self.due = None;
    }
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
// WSL hides its foreground program, but its prompt names this computer.
// Programs that reached another machine report that machine's name instead.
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
fn displayed(bound: bool, visible: bool, keyboard: bool, foreground: bool) -> bool {
    bound && visible && (keyboard || foreground)
}

impl View {
    // A menu, title editor or confirmation button may own the keyboard
    // while the terminal is still the active window's visible surface.
    pub(super) async fn sync_visibility(&mut self) -> Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        self.sync_window(|| unsafe { GetForegroundWindow() }).await
    }
    // A bound pane can show the server's first question before XAML
    // gives it keyboard focus. This does not mark the pane as read or
    // authorize input. Those still require their own current bindings.
    pub(super) fn shows_terminal(&self) -> bool {
        self.on_show
            || (self.login.is_some()
                && self.phase == "starting"
                && self.window != 0
                && self.size.visible()
                && self.expires.is_none())
    }
    async fn sync_window(
        &mut self,
        front: impl FnOnce() -> windows::Win32::Foundation::HWND,
    ) -> Result<()> {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsIconic};
        let foreground = self.window != 0
            && !self.focus
            && unsafe {
                let hwnd = HWND(self.window as _);
                front() == hwnd && !IsIconic(hwnd).as_bool()
            };
        let lease = self.shared.window_lease();
        let shown = !lease.load(Ordering::Acquire)
            && displayed(
                self.window != 0,
                self.size.visible(),
                self.focus,
                foreground,
            );
        if self.on_show != shown {
            self.on_show = shown;
            if shown {
                self.seen()
            }
        }
        let visible = self.shows_terminal();
        if let Some(shell) = &mut self.shell {
            if Arc::ptr_eq(&lease, &self.window_lease) {
                shell.visibility(visible).await?;
            } else {
                shell.renew_visibility(visible).await?;
            }
        }
        self.window_lease = lease;
        Ok(())
    }

    pub(super) fn visible_directory(&self) -> &str {
        self.status
            .foreground
            .directory
            .as_deref()
            .unwrap_or(&self.directory)
    }
    pub(super) fn changed_io(&mut self) {
        if self.login.is_none() && self.item["kind"] != "wsl" && self.status.due.is_none() {
            self.status.due = Some(Instant::now() + std::time::Duration::from_millis(180));
        }
    }
    pub(super) fn seen(&mut self) {
        let s = &mut self.status;
        s.output = false;
        s.completed = false;
        s.alert = None;
        s.changed = true;
    }
    pub(super) fn apply_sample(&mut self, current: Foreground) -> (&'static str, String) {
        let s = &mut self.status;
        if current.unknown {
            if let Some(path) = &current.directory {
                self.directory = path.clone();
                s.shell_title.clone_from(&self.title);
                s.changed |= current != s.foreground;
                s.foreground = current;
            }
            return ("unknown", String::new());
        }
        if s.foreground.program != current.program {
            if current.program.is_empty() {
                s.completed = !self.on_show && !s.alternate && s.report.is_none();
                s.shell_title = self.title.clone();
                if s.report
                    .as_ref()
                    .is_some_and(|p| !matches!(p.state, ProgramState::Done | ProgramState::Failed))
                {
                    s.report = None;
                }
            } else {
                s.completed = false;
            }
            s.since = Some(Instant::now());
        }
        if current.program.is_empty() {
            s.shell_title = self.title.clone();
        }
        if current.program.is_empty()
            && let Some(dir) = &current.directory
        {
            self.directory = dir.clone();
        }
        s.changed |= current != s.foreground;
        s.foreground = current;
        let program = s.foreground.program.clone();
        (
            if program.is_empty() {
                "idle"
            } else {
                "running"
            },
            program,
        )
    }
    pub(super) fn observe(&mut self, snapshot: &Snapshot) {
        let update = &snapshot.update;
        let has_output = self
            .status
            .version
            .replace(update.text_version)
            .is_some_and(|v| v != update.text_version);
        if has_output || !update.events.is_empty() {
            self.changed_io();
        }
        let s = &mut self.status;
        let wait = moke_desktop::remote::mosh_wait(snapshot.mosh);
        if s.mosh_wait != wait {
            s.mosh_wait = wait;
            s.changed = true;
        }
        if s.report != snapshot.program || s.percent != snapshot.percent {
            if s.report.as_ref().map(|p| p.since) != snapshot.program.as_ref().map(|p| p.since) {
                s.since = Some(Instant::now())
            }
            s.report = snapshot.program.clone();
            s.percent = snapshot.percent;
            s.changed = true;
            if s.report.is_some() {
                s.completed = false;
                s.alert = None;
                s.output = false;
            }
        }
        if s.alternate != update.alternate {
            s.alternate = update.alternate;
            s.changed = true;
        }
        if s.report.is_none() && !self.on_show {
            if has_output && !s.alternate && !s.output {
                s.output = true;
                s.changed = true
            }
            for e in &update.events {
                match &e.effect {
                    EngineEffect::Bell => s.alert = Some(String::new()),
                    EngineEffect::Notification(title, body) => {
                        s.alert = Some(display_label(if body.is_empty() {
                            title.as_deref().unwrap_or_default()
                        } else {
                            body
                        }))
                    }
                    _ => continue,
                }
                s.changed = true;
            }
        }
        if self.login.is_some()
            && let Some(path) = update.events.iter().rev().find_map(|event| {
                if let EngineEffect::Directory { uri, .. } = &event.effect {
                    moke_domain::session_row_directory(uri)
                } else {
                    None
                }
            })
        {
            s.changed |= s.remote_directory != path;
            s.remote_directory = path;
        }
        if snapshot.title != self.title {
            let title = display_label(&snapshot.title);
            if self.title != title {
                self.title = title;
                s.changed = true;
            }
        }
    }
    pub(super) fn row_text(&self, pane: Option<&moke_domain::TmuxWirePane>) -> SessionRowText {
        let s = &self.status;
        let host = self.login.as_ref().map(|l| &l.host.target.host);
        let wsl = host.is_none() && self.item["kind"] == "wsl";
        let computer = if wsl {
            std::env::var("COMPUTERNAME").unwrap_or_default()
        } else {
            String::new()
        };
        let user = host.map_or_else(
            || prompt_user(&self.title, &computer),
            |h| &h.endpoint.username,
        );
        let program_title = if !self.remote_name.is_empty() {
            pane.map_or("", |p| p.title.as_str())
        } else if let Some(report) = s.report.as_ref().filter(|r| !r.title.is_empty()) {
            &report.title
        } else if host.is_some() {
            &self.title
        } else {
            let leaf = self.title.rsplit(['\\', '/']).next().unwrap_or("");
            // At its prompt a shell describes itself. The row has better words.
            if !wsl && s.foreground.program.is_empty()
                || self.title == s.shell_title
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
        session_row(SessionRowInput {
            custom: &self.custom,
            remote_session: &self.remote_name,
            program_title,
            directory: if host.is_none() {
                // Only the launch directory of a WSL shell is known.
                if user.is_empty() {
                    self.visible_directory()
                } else {
                    ""
                }
            } else if self.remote_name.is_empty() {
                &s.remote_directory
            } else {
                pane.and_then(|p| p.path.as_deref()).unwrap_or_default()
            },
            home: &self.home,
            // A restored tab without a host name shows the address before it connects, too.
            label: self.item["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .or_else(|| self.item["address"].as_str())
                .unwrap_or("Shell"),
            user,
            address: host.map_or("", |h| &h.endpoint.address),
            mosh: self.login.as_ref().is_some_and(|l| l.host.uses_mosh()),
            telnet: host.is_some_and(|h| h.telnet),
            ungrouped: false,
        })
    }

    pub(super) fn publish(&mut self, text: SessionRowText) {
        let s = &self.status;
        let ended = matches!(self.phase, "ended" | "failed");
        let name = self.item["name"].as_str().unwrap_or("Shell");
        let directory = self.visible_directory();
        let report = s.report.as_ref();
        let program = report
            .map(|r| r.app.as_str())
            .filter(|a| !a.is_empty())
            .unwrap_or(&s.foreground.program);
        let foreground = !s.foreground.program.is_empty();
        let row = desktop_session::decorate(Activity {
            report: report.map(signal),
            ended,
            disconnected: ended && self.login.is_some(),
            seen: self.on_show,
            foreground,
            alternate: s.alternate,
            alert: s.alert.is_some(),
            notification: s.alert.as_ref().is_some_and(|a| !a.is_empty()),
            output: s.output,
            completed: s.completed,
            ..Default::default()
        });
        let message = if ended {
            ""
        } else if let Some(p) = report {
            p.message.as_str()
        } else {
            s.alert.as_deref().unwrap_or("")
        };
        let seconds = s.since.map(|t| t.elapsed().as_secs()).unwrap_or_default();
        let mut value = json!({"title":text.title,"idle":text.idle,"detailBefore":text.before,"detailAfter":text.after,"userTitle":self.custom,"automaticTitle":text.automatic_title,"shell":self.item["id"].as_str().unwrap_or(""),"name":name,"icon":self.item["icon"].as_str().unwrap_or(""),"clean":self.item["clean"]==true,"phase":if self.phase=="attaching"{"starting"}else{self.phase},"reason":self.reason,"detailCode":self.detail_code,"mark":row.mark,"bold":row.bold,"detail":row.detail,"directory":directory,"program":program,"message":message,"percent":s.percent,"exitCode":null});
        if self.item.get("default").is_some() && self.login.is_some() {
            value["card"] = self.item.clone();
            if let Some(card) = value["card"].as_object_mut() {
                card.remove("startupCommand");
            }
        }
        if self.restore.is_some() {
            value["restored"] = true.into();
            if self.login.is_some() {
                value["card"] = self.item.clone();
            }
        }
        if let Some(login) = &self.login {
            let e = &login.host.target.host.endpoint;
            value["source"] = login.host.card["source"].clone();
            if self.link.as_ref().is_some_and(|l| l.enabled) {
                value["tmux"] = true.into();
                value["paneSample"] = self.pane_sample().into();
                value["destination"] = self.destination.into();
                value["remoteName"] = self.remote_name.clone().into();
                value["remoteList"] = self.remote_list.clone();
            }

            if login.host.config.is_some() {
                value["route"] = login.host.card["route"].clone();
            }
            value["host"] = login.host.target.host.id.clone().into();
            value["attempt"] = login.attempt.into();
            if let Some(from) = self.rollback_from {
                value["rollbackFrom"] = from.into();
            }
            value["address"] = e.address.clone().into();
            value["port"] = e.port.into();
            value["user"] = e.username.clone().into();
            value["stage"] = self.stage.into();
            if login.host.target.host.telnet {
                value["protocol"] = "telnet".into();
                value["telnetCharset"] = self.item["telnetCharset"].clone();
                value["telnetBackspace"] = self.item["telnetBackspace"].clone();
            } else if login.host.uses_mosh() {
                value["protocol"] = "mosh".into();
                if let Some((code, age)) = s.mosh_wait {
                    value["moshWait"] = code.into();
                    value["moshSeconds"] = age.into();
                }
            }
            value["jump"] = login.on_jump().into();
            value["question"] = self.shell.as_ref().map_or(0, |s| s.question).into();
            if ended && let Some(detail) = login.detail() {
                value["failureDetail"] = detail.into();
            }
            if let Some((old, new)) = login.change() {
                value["oldFingerprint"] = old.into();
                value["newFingerprint"] = new.into();
            }
        }
        if value != self.last {
            // The UI advances elapsed time locally. A clock tick alone
            // must not rebuild the header or invalidate sidebar layout.
            self.last = value.clone();
            value["seconds"] = seconds.into();
            self.shared.events.notify(self.id, "session", value);
        }
    }
}

#[test]
fn window_visibility_survives_focus_moving_to_a_dialog() {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    let kernel = Kernel::new();
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            windows_core::w!("STATIC"),
            windows_core::w!("visibility"),
            Default::default(),
            0,
            0,
            10,
            10,
            None,
            None,
            None,
            None,
        )
    }
    .unwrap();
    let (draw, _) = watch::channel(None);
    let mut view = View::new(Shared::new(Wake(0)), draw, Default::default());
    view.id = 1;
    view.phase = "ready";
    view.window = hwnd.0 as usize;
    view.size = Size {
        width: 600,
        height: 300,
        dpi: 96,
        ..Default::default()
    };
    let mark = |v: &mut View| {
        v.publish(v.row_text(None));
        v.last["mark"].as_str().unwrap().to_owned()
    };
    kernel.handle().block_on(async {
        view.status.output = true;
        assert_eq!(mark(&mut view), "unread");
        // The test never activates its window. Supply the foreground
        // handle only, leaving IsIconic and the status transition real.
        view.sync_window(|| hwnd).await.unwrap();
        assert!(view.on_show && !view.focus && !view.status.output);
        assert_eq!(mark(&mut view), "none");
        view.sync_window(HWND::default).await.unwrap();
        assert_eq!(mark(&mut view), "none");
        view.status.alert = Some("notice".into());
        assert_eq!(mark(&mut view), "attention");
        view.focus = true;
        view.sync_visibility().await.unwrap();
        assert!(view.status.alert.is_none());
        view.window = 0;
        view.sync_visibility().await.unwrap();
        assert!(!view.on_show);
        view.status.output = true;
        assert_eq!(mark(&mut view), "unread");
    });
    unsafe {
        DestroyWindow(hwnd).unwrap();
    }
}

#[test]
fn a_local_row_follows_programs_but_not_the_title_of_an_idle_shell() {
    let computer = std::env::var("COMPUTERNAME").unwrap();
    let own = |path: &str| format!("dev@{}: {path}", computer.to_lowercase());
    let (draw, _) = watch::channel(None);
    let mut v = View::new(Shared::new(Wake(0)), draw, Default::default());
    v.home = r"C:\Users\dev".into();
    v.directory = v.home.clone();
    for (kind, program, title, want, idle) in [
        (
            "powerShell",
            "",
            "Administrator: PowerShell",
            "Shell",
            r"C:\Users\dev",
        ),
        (
            "powerShell",
            "agent",
            "Fix the parser",
            "Fix the parser",
            r"C:\Users\dev",
        ),
        (
            "gitBash",
            "",
            "MINGW64:/c/Users/dev",
            "Shell",
            r"C:\Users\dev",
        ),
        (
            "wsl",
            "",
            r"C:\Windows\System32\wsl.exe",
            "Shell",
            r"C:\Users\dev",
        ),
        ("wsl", "", &own("~"), "Shell", "~"),
        ("wsl", "", &own("/srv/api"), "api", "/srv/api"),
        (
            "wsl",
            "",
            "Fix the parser",
            "Fix the parser",
            r"C:\Users\dev",
        ),
        (
            "wsl",
            "",
            "dev@elsewhere: ~",
            "dev@elsewhere: ~",
            r"C:\Users\dev",
        ),
    ] {
        v.item = json!({"name":"Shell","kind":kind});
        v.status.foreground.program = program.into();
        v.title = title.into();
        let row = v.row_text(None);
        assert_eq!(
            (row.title.as_str(), row.idle.as_str()),
            (want, idle),
            "{kind} {title}"
        );
    }
    // The prompt left its title behind when this program started.
    v.item = json!({"name":"Shell","kind":"gitBash"});
    v.title = "MINGW64:/c/work".into();
    let sample = |program: &str| Foreground {
        program: program.into(),
        directory: Some(r"C:\work".into()),
        unknown: program.is_empty(),
    };
    v.apply_sample(sample(""));
    v.apply_sample(sample("vim"));
    assert_eq!(v.row_text(None).title, "work");
}

#[test]
fn a_title_edit_keeps_the_remote_session_in_front() {
    let (draw, _) = watch::channel(None);
    let mut v = View::new(Shared::new(Wake(0)), draw, Default::default());
    v.item = json!({"name":"Cedar"});
    v.remote_name = "tools".into();
    let pane = moke_domain::TmuxWirePane {
        id: "%1".into(),
        title: "Index tests".into(),
        path: None,
        command: None,
        in_mode: false,
        window_panes: 1,
        wants_mouse: None,
        full_screen: None,
    };
    // Each edit starts from what the editor was given, never from the whole title.
    for (own, title) in [
        ("", "tools · Index tests"),
        ("Debug", "tools · Debug"),
        ("Debug 2", "tools · Debug 2"),
        ("", "tools · Index tests"),
    ] {
        v.custom = own.into();
        let mut row = v.row_text(Some(&pane));
        row.title.push_str(" (2)");
        v.publish(row);
        assert_eq!(v.last["title"], format!("{title} (2)"));
        assert_eq!(v.last["userTitle"], own);
        assert_eq!(v.last["automaticTitle"], "Index tests");
    }
}

#[test]
fn activation_round_trip_retires_background_clipboard_even_with_sidebar_focus() {
    use moke_vt::engine::Mutation;
    use windows::Win32::Foundation::HWND;
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            let mut view = super::tests::command_view(&kernel).await;
            for keyboard in [false, true] {
                view.focus = keyboard;
                let foreground = || HWND(1 as _);
                view.sync_window(foreground).await.unwrap();
                assert!(view.on_show);
                let shell = view.shell.as_ref().unwrap();
                let session = shell.session.clone();
                let epoch = shell.visibility_epoch();
                let owner = Arc::downgrade(&shell.visibility_owner);
                let permit = view.window_lease.clone();
                // The worker hasn't handled either activation message yet.
                view.shared.renew_window(Some(false));
                let events = session
                    .turn(move |d| {
                        d.terminal().apply_mutation(
                            "local-1".into(),
                            Mutation::Feed {
                                bytes: b"\x1b]52;c;YmFk\x07".to_vec(),
                                visible: true,
                                visibility_epoch: epoch,
                            },
                        )
                    })
                    .await
                    .unwrap()
                    .unwrap()
                    .events;
                assert!(!events.is_empty());
                view.shared.renew_window(Some(true));
                assert!(permit.load(Ordering::Acquire));
                view.sync_window(foreground).await.unwrap();
                assert!(view.on_show && owner.upgrade().is_none());
                super::tests::COPIED.with(|t| t.replace("unchanged".into()));
                view.program_copy(osc52::sample(&events)).await;
                super::tests::COPIED.with(|t| assert_eq!(t.borrow().as_str(), "unchanged"));
            }
            view.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}
