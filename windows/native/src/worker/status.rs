// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_desktop::session::status::{End, Foreground, Names};
use moke_domain::SessionRowText;
use tokio::time::Instant;

/// When the processes of a local session are looked at, and what came of it.
#[derive(Default)]
pub(super) struct Look {
    pub due: Option<Instant>,
    pub probe: Option<probe::Task<(u64, Foreground)>>,
    pub epoch: u64,
    pub reported: Option<String>,
}
impl Look {
    pub fn invalidate(&mut self) {
        self.epoch += 1;
        self.probe = None;
        self.due = None;
    }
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
        // Beside another window it is still in sight, so what the host reports is worth asking for.
        self.in_sight = self.window != 0
            && self.size.visible()
            && unsafe { !IsIconic(HWND(self.window as _)).as_bool() };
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
                self.status.seen()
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

    pub(super) fn changed_io(&mut self) {
        if self.login.is_none() && self.item["kind"] != "wsl" && self.look.due.is_none() {
            self.look.due = Some(Instant::now() + std::time::Duration::from_millis(180));
        }
    }
    pub(super) fn observe(&mut self, snapshot: &Snapshot) {
        let remote = self.login.is_some();
        if self.status.observe(snapshot, remote, self.on_show) {
            self.changed_io();
        }
    }
    pub(super) fn row_text(&self, pane: Option<&moke_domain::TmuxWirePane>) -> SessionRowText {
        let host = self.login.as_ref().map(|l| &l.host.target.host);
        // WSL hides its foreground program, but its prompt names this computer.
        let wsl = host.is_none() && self.item["kind"] == "wsl";
        let computer = wsl.then(|| std::env::var("COMPUTERNAME").unwrap_or_default());
        self.status.text(&Names {
            custom: &self.custom,
            // A restored tab without a host name shows the address before it connects, too.
            label: self.item["name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .or_else(|| self.item["address"].as_str())
                .unwrap_or("Shell"),
            host,
            mosh: self.login.as_ref().is_some_and(|l| l.host.uses_mosh()),
            remote_session: &self.remote_name,
            pane,
            home: &self.home,
            computer: computer.as_deref(),
        })
    }

    pub(super) fn publish(&mut self, text: SessionRowText) {
        let ended = matches!(self.phase, "ended" | "failed");
        let end = ended.then_some(match self.login {
            Some(_) => End::Disconnected,
            None => End::Ended,
        });
        let mut value = self.status.row(&text, &self.custom, end, self.on_show);
        value["shell"] = self.item["id"].as_str().unwrap_or("").into();
        value["name"] = self.item["name"].as_str().unwrap_or("Shell").into();
        value["icon"] = self.item["icon"].as_str().unwrap_or("").into();
        value["clean"] = (self.item["clean"] == true).into();
        value["phase"] = match self.phase {
            "attaching" => "starting",
            phase => phase,
        }
        .into();
        value["reason"] = self.reason.into();
        value["detailCode"] = self.detail_code.into();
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
                login.describe_telnet(&mut value);
            } else if login.host.uses_mosh() {
                value["protocol"] = "mosh".into();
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
            value["seconds"] = self.status.seconds().into();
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
    // A program ran and has ended.
    let news = |v: &mut View| {
        for program in ["build", ""] {
            let found = Foreground {
                program: program.into(),
                ..Default::default()
            };
            v.status.sample(found, v.on_show);
        }
    };
    kernel.handle().block_on(async {
        news(&mut view);
        assert_eq!(mark(&mut view), "unread");
        // The test never activates its window. Supply the foreground
        // handle only, leaving IsIconic and the status transition real.
        view.sync_window(|| hwnd).await.unwrap();
        assert!(view.on_show && !view.focus);
        assert_eq!(mark(&mut view), "none");
        view.sync_window(HWND::default).await.unwrap();
        // Behind another window it is still in sight.
        assert!(view.in_sight && !view.on_show);
        assert_eq!(mark(&mut view), "none");
        news(&mut view);
        assert_eq!(mark(&mut view), "unread");
        view.focus = true;
        view.sync_visibility().await.unwrap();
        assert_eq!(mark(&mut view), "none");
        view.window = 0;
        view.sync_visibility().await.unwrap();
        assert!(!view.on_show && !view.in_sight);
        news(&mut view);
        assert_eq!(mark(&mut view), "unread");
    });
    unsafe {
        DestroyWindow(hwnd).unwrap();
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
