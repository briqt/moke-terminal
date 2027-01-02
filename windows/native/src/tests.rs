// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use serde_json::{Value, json};

pub(crate) fn drain(events: &Events) -> Vec<Value> {
    let (mut all, mut buffer) = (Vec::new(), Vec::new());
    loop {
        let mut len = 0;
        match events.poll(&mut buffer, &mut len) {
            EMPTY => return all,
            // Another event can be the next one by the time it is asked again.
            MORE => {
                assert!(len > buffer.len());
                buffer.resize(len, 0);
            }
            OK => all.push(serde_json::from_slice(&buffer[..len]).unwrap()),
            s => panic!("Unexpected status {s}"),
        }
    }
}

#[test]
fn every_accepted_request_finishes_once_even_if_cancel_and_shutdown_race() {
    let events = Events::new(Wake(0));
    assert_eq!(events.accept(0).unwrap_err(), INVALID);
    let cancel = events.accept(1).unwrap();
    events.accept(2).unwrap();
    events.accept(3).unwrap();
    assert_eq!(events.accept(2).unwrap_err(), INVALID);
    assert_eq!(events.cancel(1), OK);
    assert!(cancel.load(Ordering::Acquire));
    events.finish(1, Err("cancelled"));
    assert_eq!(events.cancel(1), INVALID);
    assert_eq!(events.cancel(2), OK);
    events.finish(2, Ok(()));
    events.finish(2, Err("cancelled"));
    events.stop(false);
    assert_eq!(events.accept(4).unwrap_err(), CLOSED);
    assert!(!events.drained());
    assert_eq!(
        drain(&events),
        vec![
            json!({"id":1,"status":"cancelled"}),
            json!({"id":2,"status":"ok"}),
            json!({"id":3,"status":"closed"}),
            json!({"event":"stopped"})
        ]
    );
    assert!(events.drained());
}

#[test]
fn only_state_can_be_superseded() {
    let events = Events::new(Wake(0));
    events.accept(1).unwrap();
    events.notify(1, "title", json!("a"));
    events.notify(2, "title", json!("b"));
    events.notify(1, "selection", json!(false));
    events.finish(1, Ok(()));
    events.notify(1, "exit", json!(4));
    events.notify(1, "title", json!("c"));
    events.notify(1, "selection", json!(true));
    assert_eq!(
        drain(&events),
        vec![
            json!({"event":"title","view":2,"value":"b"}),
            json!({"id":1,"status":"ok"}),
            json!({"event":"exit","view":1,"code":4}),
            json!({"event":"title","view":1,"value":"c"}),
            json!({"event":"selection","view":1,"value":true})
        ]
    );
}

#[test]
fn version_checked_before_start_and_unwind_is_contained() {
    let mut handle = ptr::dangling_mut();
    assert_eq!(
        unsafe { moke_create(ABI + 1, ptr::null_mut(), &mut handle) },
        VERSION
    );
    assert!(handle.is_null());
    assert_eq!(guard(|| panic!("contained")), PANIC);
    let events = Events::new(Wake(0));
    events.accept(1).unwrap();
    events.stop(true);
    assert_eq!(
        drain(&events)[0],
        json!({"id":1,"status":"error","code":"panic"})
    );
}

#[test]
fn pretranslation_respects_composition_and_releases() {
    let mut keys = input::Keys::default();
    let key = |vk, modifiers| Key {
        message: 256,
        vk,
        scan_flags: 1,
        modifiers,
    };
    let up = |k: Key| Key { message: 257, ..k };
    for k in [key(0x73, 16), key(32, 16), key(65, 0), key(0xe5, 0)] {
        assert!(keys.claim(k, false).is_none());
        assert!(keys.claim(up(k), false).is_none());
    }
    for k in [key(37, 0), key(13, 0), key(8, 0), key(49, 0)] {
        assert!(keys.claim(k, true).is_none());
        assert!(keys.claim(up(k), false).is_none());
        assert!(keys.claim(key(9, 0), false).is_some());
        assert!(keys.claim(up(key(9, 0)), false).is_some());
    }
    for k in [key(18, 16), key(121, 0), key(9, 8), key(8, 8), key(13, 4)] {
        assert!(keys.claim(k, false).is_some());
        assert!(keys.claim(up(k), false).is_some());
        assert!(keys.claim(up(k), false).is_none());
    }
}

#[test]
fn only_local_absolute_directory_reports_are_displayed() {
    assert_eq!(
        shell::reported_directory("nonce;C%3A%5Ca%20b", "nonce"),
        Some(r"C:\a b".into())
    );
    for bad in [
        "file:///tmp",
        "nonce;relative",
        "wrong;C%3A%5Cok",
        "nonce;%5C%5Cserver%5Cshare",
        "nonce;%5C%5C%3F%5CC%3A%5C",
        "nonce;C%3A%5C%E2%80%AEa",
        "nonce;C%3A%5C%00",
        "nonce;C%3A%5C%",
    ] {
        assert!(shell::reported_directory(bad, "nonce").is_none());
    }
}

#[test]
fn a_terminal_without_a_panel_can_start_and_stop() {
    use std::time::Duration;
    let kernel = crate::control::Desktop::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(18), async {
            let root = std::env::var_os("SystemRoot").unwrap();
            let program = moke_pty::Program {
                program: std::path::PathBuf::from(root)
                    .join("System32")
                    .join("cmd.exe"),
                args: ["/d", "/q"].map(Into::into).into(),
                ..Default::default()
            };
            let mut shell = session::Shell::open(
                &kernel,
                1,
                Size {
                    width: 900,
                    height: 640,
                    dpi: 96,
                    ..Default::default()
                }
                .grid(),
                program,
                "shell".into(),
            )
            .await
            .unwrap();
            loop {
                let snapshot = session::next(Some(&shell)).await.unwrap();
                shell.through = snapshot.through;
                assert!(
                    !snapshot.stage.terminal(),
                    "stage={:?} code={} exit={:?} failure={:?}",
                    snapshot.stage,
                    snapshot.display_code,
                    snapshot.exit,
                    snapshot.failure
                );
                if session::ready(&snapshot) {
                    break;
                }
            }
            let size = moke_vt::Size {
                cols: 400,
                rows: 200,
                cell_width: 8,
                cell_height: 18,
            };
            shell.resize(size).await.unwrap();
            shell
                .write(
                    moke_kernel::session::Input::Bytes(b"echo MOKE-^O^K\r".to_vec()),
                    true,
                )
                .await
                .unwrap();
            loop {
                let snapshot = session::next(Some(&shell)).await.unwrap();
                shell.through = snapshot.through;
                assert!(
                    !snapshot.stage.terminal(),
                    "stage={:?} code={} exit={:?} failure={:?}",
                    snapshot.stage,
                    snapshot.display_code,
                    snapshot.exit,
                    snapshot.failure
                );
                let (frame, _) = shell.frame(None).await.unwrap();
                assert_eq!(frame.rows.len(), 200);
                let text = shell
                    .session
                    .turn(|d| d.terminal().transcript_text().unwrap())
                    .await
                    .unwrap();
                if text.contains("MOKE-OK") {
                    break;
                }
            }
            shell.close(&kernel).await;
        })
        .await
        .unwrap()
    });
}

#[test]
fn shift_enter_uses_console_virtual_keys() {
    for (vk, scan, unit) in [(16, 42, 0), (13, 28, 13)] {
        let k = Key {
            message: 256,
            vk,
            scan_flags: 1 | (scan << 16),
            modifiers: 5,
        };
        let moke_kernel::session::Input::Keys(keys, _) =
            input::encode(input::Keys::default().claim(k, false).unwrap())
        else {
            panic!()
        };
        assert_eq!(
            keys,
            vec![moke_vt::engine::ConsoleKey {
                virtual_key: vk as u16,
                scan_code: scan as u16,
                unit,
                down: true,
                state: 16,
                repeat: 1
            }]
        );
    }
}

#[test]
fn metrics_and_abi_match_the_host() {
    assert_eq!((size_of::<Size>(), size_of::<Pointer>()), (24, 28));
    for (dpi, font) in [(96, 0), (120, 12), (144, 21), (192, 72)] {
        let mut size = Size::default();
        assert_eq!(unsafe { moke_measure(dpi, 120, 30, font, &mut size) }, OK);
        assert_eq!((size.grid().cols, size.grid().rows), (120, 30));
    }
}

#[cfg(debug_assertions)]
#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME and the staged console runtime"]
fn isolated_session_lifecycle() {
    use std::time::{Duration, Instant};
    let home = std::path::PathBuf::from(std::env::var_os("MOKE_TEST_HOME").unwrap());
    assert!(home.is_absolute() && home.is_dir());
    let scenario = |first: bool| {
        let mut host = Host::start(Wake(0)).unwrap();
        assert_eq!(host.post(Message::Appearance(Look::Dark)), OK);
        let mut id = 0;
        let mut send = |args: Value| {
            id += 1;
            assert_eq!(host.command(id, args.to_string().as_bytes()), OK);
            let start = Instant::now();
            loop {
                assert!(start.elapsed() < Duration::from_secs(20), "timeout {args}");
                for result in drain(&host.shared.events) {
                    if result["id"] == id {
                        if args["requireUndo"] == true {
                            assert_eq!(result["code"], "last");
                        } else if args["shell"] == "absent" || args["op"] == "restart" {
                            assert_eq!(result["code"], "missing");
                        } else {
                            assert_eq!(result["status"], "ok", "{args} {result}");
                        }
                        return result["data"].clone();
                    }
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        };
        let initial = send(json!({"op":"settings","language":"zh"}));
        if first {
            let list = send(json!({"op":"shells","refresh":true}));
            assert!(
                list["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["id"] == "cmd")
            );
            send(
                json!({"op":"set","patch":{"font":25,"sidebarWidth":327,"defaultShell":"cmd","window":{"x":-100,"y":25,"width":901,"height":500,"maximized":false}}}),
            );
            send(json!({"op":"set","patch":{"theme":"dark","collapsed":true,"copyOnSelect":true}}));
            for view in 1..=10 {
                send(json!({"op":"open","view":view,"after":view-1}));
            }
            send(json!({"op":"rename","view":1,"title":"试验"}));
            assert_eq!(send(json!({"op":"close","view":3}))["undo"], true);
            send(json!({"op":"undo","view":3}));
            send(json!({"op":"open","view":11,"after":10,"duplicate":3}));
            let fg = send(json!({"op":"foreground"}));
            if fg["running"] != 0 {
                for view in 1..=11 {
                    println!(
                        "foreground {view}: {}",
                        send(json!({"op":"foreground","view":view}))
                    );
                }
            }
            assert_eq!(fg["running"], 0);
            send(json!({"op":"open","view":12,"shell":"absent"}));
            send(json!({"op":"restart","view":12}));
        } else {
            assert_eq!(initial["font"], 25);
            assert_eq!(initial["newTabAtHome"], true);
            assert_eq!(initial["defaultShell"], "cmd");
            assert_eq!(initial["theme"], "dark");
            assert_eq!(initial["collapsed"], true);
            assert_eq!(initial["window"]["x"], -100);
            assert_eq!(initial["sidebarWidth"], 327);
            let list = send(json!({"op":"shells"}));
            assert_eq!(list["items"][0]["id"], "cmd");
            send(json!({"op":"open","view":1}));
            send(json!({"op":"close","view":1,"requireUndo":true}));
            assert_eq!(send(json!({"op":"close","view":1}))["undo"], false);
        }
        if first {
            id += 1;
            assert_eq!(
                host.command(id, br#"{"op":"set","patch":{"newTabAtHome":true}}"#),
                OK
            );
        }
        assert_eq!(host.shutdown(), OK);
        let start = Instant::now();
        while !host.shared.events.drained() {
            assert!(start.elapsed() < Duration::from_secs(6));
            drain(&host.shared.events);
            std::thread::sleep(Duration::from_millis(5));
        }
        host.worker.take().unwrap().join().unwrap();
        println!(
            "first={first}, commands={id}, shutdown={:?}",
            start.elapsed()
        );
    };
    scenario(true);
    scenario(false);
}

#[cfg(debug_assertions)]
#[test]
#[ignore = "requires both PowerShell versions and an isolated MOKE_TEST_HOME"]
fn empty_prompt_and_process_directory() {
    use moke_desktop::local_shell::{Preferences, ShellId, Start};
    use moke_kernel::session::Input;
    use std::time::Duration;
    let home = std::path::PathBuf::from(std::env::var_os("MOKE_TEST_HOME").unwrap());
    assert!(home.is_absolute() && home.is_dir());
    let folder = home.join("child folder");
    std::fs::create_dir_all(&folder).unwrap();
    let mut prefs = Preferences::default();
    let catalog = moke_desktop::windows::probe(&prefs)
        .unwrap()
        .merge(&mut prefs);
    let kernel = crate::control::Desktop::new();
    for (n, id) in [ShellId::PowerShell, ShellId::WindowsPowerShell]
        .into_iter()
        .enumerate()
    {
        let profile = catalog.available(&id).unwrap();
        let mut launch = moke_desktop::windows::prepare(
            profile,
            Start::Window,
            false,
            "test".into(),
            "console".into(),
        )
        .unwrap();
        let options = &mut launch.options.program;
        options.directory = Some(home.clone());
        let init = options.args.last().unwrap().to_string_lossy();
        // Isolate command discovery from the runner's installed modules.
        let init = format!(
            r#"$env:PSModulePath="$PSHOME\Modules"; Set-StrictMode -Version Latest; function global:prompt {{}}; {init}"#
        );
        options.args = ["-NoLogo", "-NoProfile", "-NoExit", "-Command", &init]
            .map(Into::into)
            .into();
        for key in [
            "USERPROFILE",
            "HOME",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
        ] {
            options
                .environment
                .push((key.into(), home.clone().into_os_string()));
        }
        kernel.handle().block_on(async {
            let started = std::time::Instant::now();
            let mut waiting_for = "session launch";
            let mut last_update = Duration::ZERO;
            let mut echoed = false;
            let mut control = None;
            let mut foreground = None;
            let scenario = async {
                let size = moke_vt::Size {
                    cols: 160,
                    rows: 30,
                    cell_width: 8,
                    cell_height: 18,
                };
                let mut shell = session::Shell::launch(&kernel, n as u64 + 1, size, &[[0; 3]; 259], launch)
                    .await
                    .unwrap();
                waiting_for = "empty prompt";
                // Change the runspace directory directly. Resolving the cd alias
                // can trigger module discovery before the child even starts.
                let command = concat!(
                    "[void]$ExecutionContext.SessionState.Path.SetLocation('child folder'); ",
                    "& $env:ComSpec /d /q /k echo PROCESS-^READY"
                );
                let mut sent = false;
                loop {
                    let snapshot = session::next(Some(&shell)).await.unwrap();
                    shell.through = snapshot.through;
                    assert!(!snapshot.stage.terminal());
                    if !session::ready(&snapshot) {
                        continue;
                    }
                    if control.is_none() {
                        control = Some(
                            shell
                                .session
                                .extension()
                                .await
                                .unwrap()
                                .downcast::<moke_pty::Control>()
                                .unwrap(),
                        );
                    }
                    let text = shell
                        .session
                        .turn(|d| d.terminal().transcript_text().unwrap())
                        .await
                        .unwrap();
                    last_update = started.elapsed();
                    assert!(text.lines().count() < 120);
                    if !sent && text.lines().any(|line| line.trim() == "PS>") {
                        assert!(text.lines().filter(|line| !line.trim().is_empty()).count() <= 2);
                        println!("{id:?} prompt after {last_update:?}");
                        waiting_for = "command write";
                        shell
                            .write(Input::Bytes(command.as_bytes().to_vec()), true)
                            .await
                            .unwrap();
                        sent = true;
                        waiting_for = "line editor echo";
                    } else if sent && !echoed && text.contains(command) {
                        // Submit only after the line editor has received the complete command.
                        echoed = true;
                        waiting_for = "child output";
                        shell.write(Input::Bytes(vec![b'\r']), true).await.unwrap();
                    }
                    if text.lines().any(|line| line.trim() == "PROCESS-READY") {
                        waiting_for = "foreground process";
                        let control = control.as_deref().unwrap();
                        // A transient second child makes the sample inconclusive.
                        // Its exit need not produce any more terminal output.
                        let mut poll = tokio::time::interval(Duration::from_millis(50));
                        let current = loop {
                            poll.tick().await;
                            let sample = shell::inspect(control, "powerShell", true);
                            if !sample.unknown {
                                break sample;
                            }
                            foreground = Some(sample);
                        };
                        assert_eq!(current.program.to_lowercase(), "cmd");
                        assert_eq!(
                            current.directory.as_deref().map(std::path::PathBuf::from),
                            Some(folder.clone())
                        );
                        println!("{id:?} child and directory verified after {last_update:?}");
                        break;
                    }
                }
                waiting_for = "session shutdown";
                shell.close(&kernel).await;
            };
            if tokio::time::timeout(Duration::from_secs(15), scenario)
                .await
                .is_err()
            {
                let children = control.as_deref().map(shell::child_names);
                let current = control
                    .as_deref()
                    .map(|c| shell::inspect(c, "powerShell", true));
                panic!(
                    "{id:?} timed out waiting for {waiting_for}, last update at {last_update:?}, \
                     last uncertain sample={foreground:?}, current={current:?}, children={children:?}"
                );
            }
        });
    }
}

#[cfg(debug_assertions)]
mod surface {
    use super::*;
    use std::{
        cell::Cell,
        rc::Rc,
        time::{Duration, Instant},
    };
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows_core::{HRESULT, IUnknown_Vtbl, implement, interface};

    #[interface("63aad0b8-7c24-40ff-85a8-640d944cc325")]
    unsafe trait IPanel: IUnknown {
        fn set_swap_chain(&self, chain: *mut c_void) -> HRESULT;
    }
    #[implement(IPanel)]
    struct Panel(Rc<Cell<bool>>, Rc<Cell<bool>>, Rc<Cell<u32>>);
    impl IPanel_Impl for Panel_Impl {
        unsafe fn set_swap_chain(&self, chain: *mut c_void) -> HRESULT {
            self.2.set(self.2.get() + 1);
            if !chain.is_null() && self.1.replace(false) {
                return HRESULT(0x80004005u32 as i32);
            }
            self.0.set(!chain.is_null());
            HRESULT(0)
        }
    }

    #[interface("2d6355c2-ad57-4eae-92e4-4c3eff65d578")]
    unsafe trait ITestSurface: IUnknown {}
    #[implement(ITestSurface)]
    struct Paint;
    impl ITestSurface_Impl for Paint_Impl {}

    // Hold the worker and renderer at the two mailboxes. The drawing
    // double accepts a reference, but never receives a drawing call.
    fn with_panel(check: impl FnOnce(*mut Host, &IPanel, &Shared)) {
        let shared = Shared::new(Wake(0));
        let (tx, _rx) = mpsc::unbounded_channel();
        let (outputs, _roster) = tokio::sync::watch::channel(Vec::new());
        let mut host = Host {
            shared: shared.clone(),
            worker: None,
            tx,
            outputs,
            panels: Default::default(),
            generation: 0,
            material_high: 0,
            current: 0,
            text: None,
            input_window: None,
            revoked: Default::default(),
            departed: Default::default(),
            keys: Default::default(),
            ime: None,
            registration: None,
        };
        let panel: IPanel =
            Panel(Default::default(), Default::default(), Default::default()).into();
        let h = ptr::from_mut(&mut host);
        UI_HOST.set(h);
        check(h, &panel, &shared);
        UI_HOST.set(ptr::null_mut());
    }

    #[test]
    fn a_retired_view_cannot_release_the_panels_material() {
        with_panel(|h, panel, shared| unsafe {
            let size = Size {
                width: 480,
                height: 390,
                dpi: 96,
                ..Default::default()
            };
            let surface: ITestSurface = Paint.into();
            let show = |view| {
                assert_eq!(moke_surface(h, view, 1 as _, panel.as_raw()), OK);
                assert_eq!(
                    moke_material_resize(h, view, &size, surface.as_raw(), 80, 1),
                    OK
                );
            };
            show(1);
            let other: IPanel =
                Panel(Default::default(), Default::default(), Default::default()).into();
            assert_eq!(moke_surface(h, 99, 1 as _, other.as_raw()), OK);
            assert_eq!(
                moke_material_resize(h, 99, &size, surface.as_raw(), 80, 1),
                INVALID
            );
            assert_eq!(moke_surface(h, 99, ptr::null_mut(), ptr::null_mut()), OK);
            let in_flight = (&*h).panels[&1].surface.drawing().unwrap();
            // A cancelled open retires the view before its exit reaches the UI.
            shared.retired().push(1);
            shared.events.notify(1, "exit", Value::Null);
            let mut data = [0; 512];
            let mut bytes = 0;
            assert_eq!(moke_poll(h, data.as_mut_ptr(), data.len(), &mut bytes), OK);
            assert_eq!(
                serde_json::from_slice::<Value>(&data[..bytes]).unwrap()["event"],
                "exit"
            );
            show(2);
            drop(in_flight);
            let early = drain(&shared.events);
            assert!(early.is_empty(), "released a live material: {early:?}");
            // Closing a not-yet-ready view can deliver a result instead
            // of exit. Its replacement must retain the same lease too.
            let _ = shared.events.accept(1).unwrap();
            shared.retired().push(2);
            shared.events.complete(1, Ok(Some(json!({"undo":false}))));
            assert_eq!(moke_poll(h, data.as_mut_ptr(), data.len(), &mut bytes), OK);
            assert_eq!(
                serde_json::from_slice::<Value>(&data[..bytes]).unwrap()["id"],
                1
            );
            show(3);
            assert!(drain(&shared.events).is_empty());

            // Reopen a deferred close. A frame still owns the old material
            // across a simultaneous change of view and surface.
            let old = (&*h).panels[&3].surface.clone();
            old.retire();
            show(4);
            show(3);
            let drawing = (&*h).panels[&3].surface.drawing().unwrap();
            let new_surface: ITestSurface = Paint.into();
            assert_eq!(moke_surface(h, 4, 1 as _, panel.as_raw()), OK);
            assert_eq!(
                moke_material_resize(h, 4, &size, new_surface.as_raw(), 40, 2),
                OK
            );
            assert_eq!(
                moke_material_resize(h, 4, &size, new_surface.as_raw(), 60, 2),
                OK
            );
            assert_eq!(
                moke_material_resize(h, 4, &size, surface.as_raw(), 80, 1),
                INVALID
            );
            assert!(drain(&shared.events).is_empty());
            drop(drawing);
            let release = |token| json!({"event":"surfaceReleased","value":token,"view":0});
            assert_eq!(drain(&shared.events), [release(1)]);
            assert_eq!(moke_surface(h, 4, ptr::null_mut(), ptr::null_mut()), OK);
            assert_eq!(drain(&shared.events), [release(2)]);
            assert_eq!(moke_surface(h, 5, 1 as _, panel.as_raw()), OK);
            assert_eq!(
                moke_material_resize(h, 5, &size, new_surface.as_raw(), 60, 2),
                INVALID
            );
            assert!(drain(&shared.events).is_empty());
        });
    }

    #[test]
    fn an_empty_panel_passes_local_pointer_actions_to_the_window() {
        with_panel(|h, panel, _| unsafe {
            let point = |button, action, modifiers| {
                let p = Pointer {
                    x: 30,
                    y: 16,
                    button,
                    action,
                    modifiers,
                    clicks: 1,
                    delta: 0,
                };
                moke_pointer(h, 1, &p)
            };
            assert_eq!(moke_surface(h, 1, 1 as _, panel.as_raw()), OK);
            let shared = (&*h).shared.clone();
            for phase in ["before first frame", "failed start", "reassigned panel"] {
                if phase == "failed start" {
                    let p = &(&*h).panels[&1];
                    p.surface.clear(
                        &shared,
                        1,
                        p.generation,
                        Size {
                            width: 600,
                            height: 400,
                            dpi: 96,
                            ..Default::default()
                        },
                        [0; 3],
                    );
                } else if phase == "reassigned panel" {
                    assert_eq!(moke_surface(h, 2, 1 as _, panel.as_raw()), OK);
                    assert_eq!(moke_surface(h, 1, 1 as _, panel.as_raw()), OK);
                }
                for direct in [false, true] {
                    shared.direct.store(direct, Ordering::Release);
                    assert_eq!(point(3, 1, 0), if direct { EMPTY } else { PASS }, "{phase}");
                    assert_eq!(point(3, 1, 4), PASS);
                    assert_eq!(point(2, 1, 0), PASS);
                    assert_eq!(point(0, 0, 0), PASS);
                    assert_eq!(point(1, 1, 0), EMPTY);
                    for (button, action) in [(1, 0), (1, 2), (0, 3), (1, 4), (0, 5)] {
                        assert_eq!(point(button, action, 0), OK, "{phase}");
                    }
                }
            }
        });
    }

    #[test]
    #[ignore = "requires an isolated MOKE_TEST_HOME, staged runtime and DXGI"]
    fn poll_before_resize_keeps_rebound_and_undone_surfaces() {
        assert!(
            std::path::PathBuf::from(std::env::var_os("MOKE_TEST_HOME").unwrap()).is_absolute()
        );
        let mut host = Host::start(Wake(0)).unwrap();
        let h = std::ptr::from_mut(&mut host);
        UI_HOST.set(h);
        let attached = Rc::new(Cell::new(false));
        let reject = Rc::new(Cell::new(false));
        let sets = Rc::new(Cell::new(0));
        let panel: IPanel = Panel(attached.clone(), reject.clone(), sets.clone()).into();
        let size = Size {
            width: 640,
            height: 390,
            dpi: 96,
            ..Default::default()
        };
        unsafe {
            let hwnd = CreateWindowExW(
                Default::default(),
                windows_core::w!("STATIC"),
                windows_core::w!("panel"),
                Default::default(),
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let poll = || {
                let mut bytes = [0; 8192];
                let mut n = 0;
                match moke_poll(h, bytes.as_mut_ptr(), bytes.len(), &mut n) {
                    OK => serde_json::from_slice::<Value>(&bytes[..n]).unwrap(),
                    EMPTY => Value::Null,
                    code => panic!("poll {code}"),
                }
            };
            let wait = |check: &dyn Fn(&Value) -> bool| {
                let start = Instant::now();
                while !check(&poll()) {
                    assert!(start.elapsed() < Duration::from_secs(8));
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            let send = |id, cmd: Value| {
                let bytes = cmd.to_string();
                assert_eq!(moke_command(h, id, bytes.as_ptr(), bytes.len()), OK);
                wait(&|v| v["id"] == id && v["status"] == "ok");
            };
            let previous = Cell::new(0);
            let bind = |view| {
                let old = previous.replace(view);
                if old != 0 {
                    assert_eq!(moke_surface(h, old, ptr::null_mut(), ptr::null_mut()), OK);
                }
                assert_eq!(moke_surface(h, view, hwnd.0, panel.as_raw()), OK);
                let until = Instant::now() + Duration::from_millis(75);
                while Instant::now() < until {
                    let value = poll();
                    // The previous view attaches its chain before its own
                    // device event is queued, so that event can arrive here.
                    assert!(
                        value["event"] != "device" || value["view"] != view,
                        "published before first visible size"
                    );
                    assert!(!attached.get());
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            assert_eq!(moke_appearance(h, 0), OK);
            for view in 1..=2 {
                bind(view);
                assert_eq!(moke_resize(h, view, &size), OK);
                send(view, json!({"op":"open","shell":"cmd","view":view}));
                wait(&|_| attached.get());
            }
            // Keep the physical panel for the next view. Neither a detach
            // nor an extra SetSwapChain may occur, even with a poll between
            // the surface and size reports.
            wait(&|_| moke_strip(h, 2, 48, -1, 0) >= 0);
            let calls = sets.get();
            for (old, view) in [(2, 1), (1, 2)] {
                let previous_surface = (&*h).panels[&old].surface.clone();
                let old_picture = previous_surface.scene();
                assert_eq!(moke_surface(h, view, hwnd.0, panel.as_raw()), OK);
                poll();
                let next = (&*h).panels[&view].surface.clone();
                assert_eq!(previous_surface.panel, next.panel);
                assert_ne!(previous_surface.binding, next.binding);
                assert!(previous_surface.retired.load(Ordering::Acquire));
                assert_eq!(moke_strip(h, view, 48, -1, 1), BUSY);
                assert_eq!(moke_menu_point(h, view, &mut 0, &mut 0), EMPTY);
                assert!(!next.has_picture(next.binding));
                let down = Pointer {
                    x: 20,
                    y: 13,
                    action: 1,
                    button: 1,
                    clicks: 2,
                    delta: 0,
                    modifiers: 0,
                };
                assert_eq!(moke_pointer(h, old, &down), INVALID);
                assert_eq!(moke_pointer(h, view, &down), EMPTY);
                let middle = Pointer { button: 2, ..down };
                assert_eq!(moke_pointer(h, view, &middle), PASS);
                assert!(attached.get());
                assert_eq!(moke_resize(h, view, &size), OK);
                wait(&|_| moke_strip(h, view, 48, -1, 0) >= 0);
                assert!(next.has_picture(next.binding));
                assert_eq!(moke_pointer(h, view, &middle), PASS);
                assert!(!next.selected.load(Ordering::Acquire));
                let (serial, _) = next.latest(0).unwrap();
                assert!(!next.confirm(&host.shared, serial, &old_picture, Default::default()));
                assert!(!next.presented().matches(
                    &old_picture.frame,
                    old_picture.crop,
                    size,
                    next.binding
                ));
                assert_eq!(sets.get(), calls);
                assert!(attached.get());
            }
            // A genuinely empty view has no old grid to hit or to search.
            assert_eq!(moke_surface(h, 3, hwnd.0, panel.as_raw()), OK);
            assert_eq!(moke_resize(h, 3, &size), OK);
            wait(&|_| moke_strip(h, 3, 48, -1, 1) == 1);
            assert_eq!(moke_strip(h, 3, 48, -1, 0), BUSY);
            assert_eq!(moke_menu_point(h, 3, &mut 0, &mut 0), EMPTY);
            assert_eq!(sets.get(), calls);
            assert_eq!(moke_surface(h, 2, hwnd.0, panel.as_raw()), OK);
            assert_eq!(
                moke_resize(
                    h,
                    2,
                    &Size {
                        width: 0,
                        height: 0,
                        ..size
                    }
                ),
                OK
            );
            assert!(!attached.get());
            previous.set(2);
            bind(1);
            reject.set(true);
            assert_eq!(moke_resize(h, 1, &size), OK);
            wait(&|_| attached.get());
            assert!(!reject.get());
            send(3, json!({"op":"close","view":2}));
            send(4, json!({"op":"undo","view":2}));
            bind(2);
            assert_eq!(moke_resize(h, 2, &size), OK);
            wait(&|_| attached.get());
            let empty = Size {
                width: 0,
                height: 0,
                ..size
            };
            assert_eq!(moke_resize(h, 2, &empty), OK);
            bind(1);
            assert_eq!(moke_resize(h, 1, &empty), OK);
            poll();
            assert_eq!(moke_resize(h, 1, &size), OK);
            wait(&|_| attached.get());

            // Both panels must receive a live chain and retain it across
            // current-view changes. No keyboard window is needed for this.
            let second = Rc::new(Cell::new(false));
            let other: IPanel =
                Panel(second.clone(), Default::default(), Default::default()).into();
            assert_eq!(moke_focus(h, 1, ptr::null_mut()), OK);
            assert_eq!(moke_surface(h, 2, hwnd.0, other.as_raw()), OK);
            let smaller = Size { width: 480, ..size };
            assert_eq!(moke_resize(h, 2, &smaller), OK);
            assert_eq!(moke_focus(h, 2, ptr::null_mut()), OK);
            wait(&|_| {
                second.get() && moke_strip(h, 1, 48, -1, 0) >= 0 && moke_strip(h, 2, 48, -1, 0) >= 0
            });
            assert!(attached.get());
            assert_eq!(moke_surface(h, 1, ptr::null_mut(), ptr::null_mut()), OK);
            assert!(!attached.get() && second.get());
            assert_eq!(moke_resize(h, 1, &size), INVALID);
            assert_eq!(moke_strip(h, 1, 48, -1, 1), INVALID);
            assert_eq!(moke_shutdown(h), OK);
            assert!(!second.get());
            wait(&|v| v["event"] == "stopped");
            UI_HOST.set(ptr::null_mut());
            DestroyWindow(hwnd).unwrap();
        }
        host.worker.take().unwrap().join().unwrap();
    }
}

#[cfg(debug_assertions)]
#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME and Git Bash"]
fn interactive_launcher_and_inner_bash_script_are_distinct() {
    use moke_desktop::local_shell::{Preferences, ShellId, Start};
    use moke_kernel::session::Input;
    let home = std::path::PathBuf::from(std::env::var_os("MOKE_TEST_HOME").unwrap());
    assert!(home.is_absolute() && home.is_dir());
    let mut prefs = Preferences::default();
    let catalog = moke_desktop::windows::probe(&prefs)
        .unwrap()
        .merge(&mut prefs);
    let mut launch = moke_desktop::windows::prepare(
        catalog.available(&ShellId::GitBash).unwrap(),
        Start::Window,
        true,
        "test".into(),
        "bash".into(),
    )
    .unwrap();
    let program = &mut launch.options.program;
    program.directory = Some(home.clone());
    for key in [
        "USERPROFILE",
        "HOME",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
    ] {
        program
            .environment
            .push((key.into(), home.clone().into_os_string()));
    }
    program
        .environment
        .push(("HISTFILE".into(), "/dev/null".into()));
    program
        .environment
        .push(("PS1".into(), "APP-READY>".into()));
    let kernel = crate::control::Desktop::new();
    kernel.handle().block_on(async{
        let run=async{
            let mut shell=session::Shell::launch(&kernel,1,moke_vt::Size{cols:100,rows:30,cell_width:8,cell_height:18},&[[0; 3]; 259],launch).await.unwrap();
            let mut sent=false;
            loop{
                let snap=session::next(Some(&shell)).await.unwrap();
                shell.through=snap.through;
                assert!(!snap.stage.terminal());
                if !session::ready(&snap){continue}
                let text=shell.session.turn(|d|d.terminal().transcript_text().unwrap()).await.unwrap();
                if !text.contains("APP-READY>"){continue;}
                let c=shell.session.extension().await.unwrap().downcast::<moke_pty::Control>().unwrap();
                if !sent{
                    let initial=shell::inspect(&c,"gitBash",true);
                    assert!(initial.unknown && initial.program.is_empty() && initial.directory.is_some());
                    shell.write(Input::Bytes(b"/usr/bin/bash --noprofile --norc -c 'echo SCRIPT-READY; for i in 1 2 3 4 5; do read -t 1 line; done'\r".to_vec()),true).await.unwrap();
                    sent=true;
                }else if text.lines().any(|s|s.trim()=="SCRIPT-READY"){
                    let fg=shell::inspect(&c,"gitBash",true);
                    assert!(fg.unknown || fg.program.eq_ignore_ascii_case("bash"));
                    break
                }
            }
            shell.close(&kernel).await;
        };
        tokio::time::timeout(std::time::Duration::from_secs(16),run).await.unwrap();
    });
}

#[test]
fn remote_open_completion_preserves_the_new_attempt_before_the_result() {
    for (result, stage, status) in [
        (Err("connect"), "disconnected", "error"),
        (Ok(Some(json!({"view":4}))), "ready", "ok"),
    ] {
        let events = Events::new(Wake(0));
        events.accept(7).unwrap();
        let snapshot = |view, stage| {
            events.notify(
                view,
                "session",
                json!({"source":"saved","attempt":11,"stage":stage}),
            )
        };
        snapshot(5, "connecting");
        snapshot(4, "connecting");
        events.complete_open(4, 7, result);
        snapshot(4, stage);
        snapshot(5, "ready");
        let shown = drain(&events);
        assert_eq!(shown[0]["value"]["attempt"], 11);
        assert_eq!(shown[0]["value"]["stage"], "connecting");
        assert_eq!(shown[0]["view"], 4);
        assert_eq!(shown[1]["status"], status);
        assert_eq!(shown[2]["value"]["stage"], stage);
        assert_eq!(shown[3]["view"], 5);
        assert_eq!(shown.len(), 4);
    }
}

#[test]
fn only_delivered_sessions_authorize_input_for_the_current_question() {
    let events = Events::new(Wake(0));
    let pending = json!({"source":"saved","stage":"login","attempt":9,"question":0});
    events.notify(2, "session", pending);
    events.notify(2, "ask", json!({"attempt":9,"ask":8,"kind":"password"}));
    let question = |id| json!({"source":"config","stage":"asking","attempt":9,"question":id});
    events.notify(2, "session", question(1));
    assert!(events.destination(2).is_none());
    let shown = drain(&events);
    assert_eq!(shown[0]["event"], "session");
    assert_eq!(shown[1]["event"], "ask");
    let first = events.destination(2).unwrap();
    assert_eq!(first.question, 1);
    events.notify(2, "session", question(2));
    assert!(events.destination(2) == Some(first));
    drain(&events);
    assert!(events.destination(2) != Some(first));
    events.notify(2, "session", question(3));
    events.forget(2);
    drain(&events);
    assert!(events.destination(2).is_none());
}

#[test]
fn remote_commands_do_not_fall_back_to_a_default_shell() {
    for conflict in ["duplicate", "clean", "shell", "directory"] {
        let mut request = json!({"op":"open","view":2,"host":{"source":"saved"}});
        request[conflict] = true.into();
        assert!(Op::parse(&serde_json::to_vec(&request).unwrap()).is_none());
    }
    assert!(Op::parse(br#"{"op":"open","view":2,"host":null}"#).is_none());
}

#[test]
fn a_picker_and_a_rebound_pane_do_not_inherit_a_paste() {
    let events = Events::new(Wake(0));
    let show = |stage: &str, sample: u64| {
        events.notify(
            4,
            "session",
            json!({
                "source":"saved", "attempt":9, "stage":stage, "question":0, "paneSample":sample
            }),
        );
        drain(&events);
        events.destination(4).unwrap()
    };
    let old = json!({"attempt":9,"question":0,"paneSample":3});
    assert!(!show("selecting", 3).permits_paste(&old));
    let first = show("ready", 3);
    assert!(first.permits_paste(&old));
    let next = show("ready", 4);
    assert!(first != next);
    assert!(!next.permits_paste(&old));
    assert!(!next.permits_paste(&json!({"attempt":9,"question":0})));
    assert!(next.permits_paste(&json!({"attempt":9,"question":0,"paneSample":4})));
}

#[test]
fn host_access_requires_the_owning_thread_and_survives_retirement_poison() {
    let mut host = Host::start(Wake(0)).unwrap();
    let h = ptr::from_mut(&mut host);
    UI_HOST.set(h);
    let flag = host.shared.events.accept(1).unwrap();
    let addr = h as usize;
    let result = std::thread::spawn(move || unsafe { moke_cancel(addr as *mut Host, 1) })
        .join()
        .unwrap();
    assert_eq!(result, INVALID);
    assert!(!flag.load(Ordering::Acquire));
    assert_eq!(unsafe { moke_cancel(h, 1) }, OK);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _guard = host.shared.retired.lock().unwrap();
        panic!("interrupted retirement");
    }));
    assert_eq!(unsafe { moke_poll(h, ptr::null_mut(), 0, &mut 0) }, EMPTY);
    host.shutdown();
    host.worker.take().unwrap().join().unwrap();
    UI_HOST.set(ptr::null_mut());
}
