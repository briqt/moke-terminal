// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::shell::{Foreground, inspect};
use moke_domain::desktop_session::{self, Activity, Signal, Title, Titles};
use moke_kernel::session::ProgramStatus;
use moke_vt::{
    engine::EngineEffect,
    status::{ProgramNeed, ProgramState},
};
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct Status {
    pub due: Option<Instant>,
    pub probe: Option<tokio::task::JoinHandle<Foreground>>,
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
fn displayed(bound: bool, visible: bool, keyboard: bool, foreground: bool) -> bool {
    bound && visible && (keyboard || foreground)
}

impl View {
    // A menu, title editor or confirmation button may own the keyboard
    // while the terminal is still the active window's visible surface.
    pub(super) async fn sync_visibility(&mut self) -> Result<()> {
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic},
        };
        let foreground = self.window != 0
            && !self.focus
            && unsafe {
                let hwnd = HWND(self.window as _);
                GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool()
            };
        let shown = displayed(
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
            if let Some(shell) = &mut self.shell {
                shell.visibility(shown).await?;
            }
        }
        Ok(())
    }

    fn visible_directory(&self) -> &str {
        self.status
            .foreground
            .directory
            .as_deref()
            .unwrap_or(&self.directory)
    }
    pub(super) fn current_directory(&mut self) -> String {
        self.sample();
        self.visible_directory().to_owned()
    }
    pub(super) fn changed_io(&mut self) {
        if self.item["kind"] != "wsl" && self.status.due.is_none() {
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
    pub(super) fn start_probe(&mut self) {
        self.status.due = None;
        if self.status.probe.is_some() {
            self.changed_io();
            return;
        }
        let Some(control) = self.shell.as_ref().and_then(|s| s.control.clone()) else {
            return;
        };
        let kind = self.item["kind"].as_str().unwrap_or("").to_owned();
        // Process enumeration can cost an entire refresh interval. Never
        // hold the session pump while sampling activity after I/O.
        self.status.probe = Some(tokio::task::spawn_blocking(move || {
            timing::mark("sample.begin");
            let sample = inspect(&control, &kind, true);
            timing::mark("sample.end");
            sample
        }));
    }
    pub(super) fn sample(&mut self) -> (&'static str, String) {
        // A close or launch needs a current answer. Retire the older
        // observation so a late result cannot overwrite this one.
        self.status.probe = None;
        self.status.due = None;
        let Some(c) = self.shell.as_ref().and_then(|s| s.control.as_ref()) else {
            return (
                if self.phase == "starting" {
                    "unknown"
                } else {
                    "idle"
                },
                String::new(),
            );
        };
        timing::mark("sample.begin");
        let current = inspect(c, self.item["kind"].as_str().unwrap_or(""), true);
        timing::mark("sample.end");
        self.apply_sample(current)
    }
    pub(super) fn apply_sample(&mut self, current: Foreground) -> (&'static str, String) {
        let s = &mut self.status;
        if current.unknown {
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
                        s.alert = Some(if body.is_empty() {
                            title.clone().unwrap_or_default()
                        } else {
                            body.clone()
                        })
                    }
                    _ => continue,
                }
                s.changed = true;
            }
        }
        if snapshot.title != self.title {
            self.title = snapshot
                .title
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect();
            s.changed = true;
        }
    }
    pub(super) fn publish(&mut self, titles: &mut Titles) {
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
        let program_title = report
            .map(|p| p.title.as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| {
                let leaf = self.title.rsplit(['\\', '/']).next().unwrap_or("");
                if !foreground
                    || self.title == s.shell_title
                    || matches!(
                        leaf.to_ascii_lowercase().as_str(),
                        "cmd.exe"
                            | "pwsh.exe"
                            | "powershell.exe"
                            | "bash.exe"
                            | "powershell"
                            | "windows powershell"
                    )
                {
                    ""
                } else {
                    &self.title
                }
            });
        let title = titles.next_title(Title {
            custom: &self.custom,
            remote_session: "",
            program_title,
            directory,
            home: &self.home,
            fallback: name,
            ungrouped_host: "",
        });
        let row = desktop_session::decorate(Activity {
            report: report.map(signal),
            ended,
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
        let mut value = json!({"title":title,"userTitle":self.custom,"shell":self.item["id"].as_str().unwrap_or(""),"name":name,"icon":self.item["icon"].as_str().unwrap_or(""),"clean":self.item["clean"]==true,"phase":self.phase,"reason":self.reason,"detailCode":self.detail_code,"mark":row.mark,"bold":row.bold,"detail":row.detail,"directory":directory,"program":program,"message":message,"percent":s.percent,"exitCode":null});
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
    assert!(displayed(true, true, true, false));
    assert!(displayed(true, true, false, true));
    assert!(!displayed(true, true, false, false));
    assert!(!displayed(false, true, true, true));
    assert!(!displayed(true, false, false, true));
}
