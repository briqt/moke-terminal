// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::worker::tests::{command_view_for, prompt, wait_for_line};

fn to(route: Route, action: Message) -> Message {
    Message::To(route, Box::new(action))
}

async fn select(hub: &mut Hub, kernel: &Kernel, route: Route) {
    hub.message(kernel, to(route, Message::Current(Default::default())))
        .await;
    hub.message(kernel, to(route, Message::Focus(Some(Default::default()))))
        .await;
}

async fn echo(hub: &mut Hub, kernel: &Kernel, route: Route, text: &str) {
    hub.message(
        kernel,
        to(
            route,
            Message::Text(
                format!("echo ^{text}").into(),
                hub.shared.input_epoch.stamp(),
            ),
        ),
    )
    .await;
    let key = Key {
        message: 256,
        vk: 13,
        scan_flags: 28 << 16 | 1,
        modifiers: 0,
    };
    let enter = input::Keys::default().claim(key, false).unwrap();
    hub.message(
        kernel,
        to(route, Message::Key(enter, hub.shared.input_epoch.stamp())),
    )
    .await;
    let i = hub.index(route.view).unwrap();
    wait_for_line(&mut hub.views[i], text).await;
}

#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME and staged runtime"]
fn visible_terminals_have_independent_frames_input_and_sizes() {
    assert!(std::env::var_os("MOKE_TEST_HOME").is_some());
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(25), async {
            let shared = Shared::new(Wake(0));
            let mut hub = Hub::new(shared.clone());
            let a = Route {
                view: 1,
                binding: 11,
                destination: None,
            };
            let b = Route {
                view: 2,
                binding: 12,
                destination: None,
            };
            let size = Size {
                width: 960,
                height: 580,
                dpi: 96,
                ..Default::default()
            };
            for route in [a, b] {
                let mut v = command_view_for(&kernel, route.view).await;
                v.shared = shared.clone();
                v.window = 0;
                v.focus = false;
                v.departed = Arc::new(AtomicBool::new(true));
                hub.add_fixture(v);
                hub.message(
                    &kernel,
                    Message::Surface {
                        view: route.view,
                        window: 1,
                        surface: Surface::new(route.binding),
                    },
                )
                .await;
                hub.message(&kernel, to(route, Message::Size(size, route.binding)))
                    .await;
                if route.view == 1 {
                    select(&mut hub, &kernel, a).await;
                    echo(&mut hub, &kernel, a, "LEFT").await;
                }
            }

            assert_eq!(hub.current, 1);
            assert_eq!(hub.views[0].shell.as_ref().unwrap().binding(), Some(11));
            assert_eq!(hub.views[1].shell.as_ref().unwrap().binding(), Some(12));
            assert_eq!(hub.views.iter().filter(|v| v.visible()).count(), 2);
            let left = hub.views[0].surface.clone();
            let right = hub.views[1].surface.clone();
            let (serial, scene) = left.latest(0).unwrap();
            let crate::surface::Picture::Content(scene) = scene else {
                panic!("missing scene")
            };
            assert_eq!((scene.view, right.scene().view), (1, 2));
            assert!(!right.confirm(&shared, serial, &scene, Default::default()));
            assert!(left.waiting() && right.waiting());
            right.show(&shared);
            assert!(left.waiting() && !right.waiting());
            let ready = Arc::new(AtomicBool::new(false));
            assert!(left.confirm(&shared, serial, &scene, Arc::downgrade(&ready)));
            assert!(left.waiting() && !right.waiting());
            ready.store(true, Ordering::Release);
            assert!(!left.waiting());
            assert_eq!(
                (left.presented().generation, right.presented().generation),
                (11, 12)
            );

            let wider = Size {
                width: 1040,
                ..size
            };
            hub.message(&kernel, to(b, Message::Size(wider, b.binding)))
                .await;
            assert_eq!(hub.views[0].shell.as_ref().unwrap().resizes, 0);
            assert_eq!(hub.views[1].shell.as_ref().unwrap().resizes, 1);
            assert_eq!(left.scene().frame.size, size.grid());
            assert_eq!(right.scene().frame.size, wider.grid());
            right.show(&shared);

            // A pointer over the other terminal leaves text services alone.
            let hover = Pointer {
                action: 5,
                modifiers: 8,
                x: 30,
                y: 20,
                button: 0,
                delta: 0,
                clicks: 0,
            };
            hub.message(
                &kernel,
                to(b, Message::Pointer(hover, 0, Default::default())),
            )
            .await;
            assert_eq!(hub.views[1].hover.point, Some((30, 20)));
            assert_eq!(hub.views[0].hover.point, None);
            assert_eq!(hub.current, 1);

            hub.message(&kernel, to(a, Message::Compose("ni".into())))
                .await;
            assert_eq!(left.scene().preedit, "ni");
            hub.message(
                &kernel,
                to(
                    a,
                    Message::Text(
                        "echo ^UNSENT\n".to_owned().into(),
                        hub.shared.input_epoch.stamp(),
                    ),
                ),
            )
            .await;
            let token = prompt(&mut hub.views[0]).await["token"].as_u64().unwrap();
            let old = hub.views[0].departed.clone();
            select(&mut hub, &kernel, b).await;
            assert!(old.load(Ordering::Acquire));
            assert!(left.scene().preedit.is_empty() && !left.scene().focus);
            assert!(!hub.views[0].pasting());
            assert_eq!(hub.views[0].decide_paste(token, true).await, Err("stale"));
            assert_eq!(hub.current, b.view);
            assert!(!left.confirm(&shared, serial, &scene, Default::default()));
            let stamp = hub.shared.input_epoch.stamp();
            let late = || Message::Text("wrong".to_owned().into(), stamp);
            let before = hub.views[0].place().await.unwrap();
            hub.message(&kernel, to(a, late())).await;
            assert_eq!(hub.views[0].place().await, Some(before));
            hub.message(&kernel, to(Route { binding: 1, ..b }, late()))
                .await;
            hub.message(&kernel, to(b, Message::Compose("hao".into())))
                .await;
            assert_eq!(right.scene().preedit, "hao");
            hub.message(&kernel, to(b, Message::Compose(String::new())))
                .await;
            echo(&mut hub, &kernel, b, "RIGHT").await;

            hub.message(&kernel, Message::Detach(1)).await;
            assert_eq!(hub.views.iter().filter(|v| v.visible()).count(), 1);
            assert!(hub.views[0].shell.as_ref().unwrap().binding().is_none());
            assert_eq!(hub.current, 2);
            assert!(left.retired.load(Ordering::Acquire));
            assert!(matches!(
                left.latest(0).unwrap().1,
                crate::surface::Picture::Hidden
            ));
            left.captures.store(0, Ordering::Relaxed);
            left.submissions.store(0, Ordering::Relaxed);
            let hidden = &mut hub.views[0];
            hidden
                .shell
                .as_ref()
                .unwrap()
                .write(Input::Bytes(b"echo ^HIDDEN\r".to_vec()), true)
                .await
                .unwrap();
            let snapshot = session::next(hidden.shell.as_ref()).await.unwrap();
            hidden.update(&kernel, snapshot).await;
            hidden.refresh().await.unwrap();
            hidden.paint();
            hub.message(&kernel, to(a, Message::Size(wider, a.binding)))
                .await;
            hub.settle(&kernel, false).await;
            assert_eq!(left.captures.load(Ordering::Relaxed), 0);
            assert_eq!(left.submissions.load(Ordering::Relaxed), 0);
            assert_eq!(hub.views[0].shell.as_ref().unwrap().resizes, 0);
            assert_eq!(right.scene().view, 2);
            hub.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

async fn two_terminals(kernel: &Kernel) -> Hub {
    let shared = Shared::new(Wake(0));
    let mut hub = Hub::new(shared.clone());
    for id in [1, 2] {
        let mut v = command_view_for(kernel, id).await;
        v.shared = shared.clone();
        v.surface = Surface::new(id);
        v.generation = id;
        hub.add_fixture(v);
    }
    hub.current = 1;
    select(
        &mut hub,
        kernel,
        Route {
            view: 2,
            binding: 2,
            destination: None,
        },
    )
    .await;
    hub
}

#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME and staged runtime"]
fn find_stays_with_the_visible_terminal() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut hub = two_terminals(&kernel).await;
            let run = |view, id, op, args| Job {
                view,
                id,
                op,
                args,
                cancel: Default::default(),
            };
            let query = json!({"text":"go","attempt":0,"paneSample":0});
            hub.command(&kernel, run(1, 10, Op::Find, query.clone()))
                .await
                .unwrap();
            hub.command(
                &kernel,
                run(1, 11, Op::FindStep, json!({"query":10,"newer":false})),
            )
            .await
            .unwrap();
            hub.command(&kernel, run(1, 12, Op::FindClose, json!({"query":10})))
                .await
                .unwrap();
            hub.views[1].size = Size::default();
            assert_eq!(
                hub.command(&kernel, run(2, 13, Op::Find, query)).await,
                Err("stale")
            );
            hub.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME and staged runtime"]
fn control_click_uses_the_drawn_link_without_keyboard_focus() {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut hub = two_terminals(&kernel).await;
            let v = &mut hub.views[0];
            let url = "https://example.org/a";
            v.write(Input::Bytes(format!("echo go {url}\r").into_bytes()))
                .await
                .unwrap();
            let row = wait_for_line(v, &format!("go {url}")).await;
            v.surface.show(&v.shared);
            let p = Pointer {
                x: v.size.padding() + 6 * i32::from(v.size.grid().cell_width),
                y: 11 + row * i32::from(v.size.grid().cell_height),
                action: 1,
                modifiers: 8,
                button: 1,
                clicks: 1,
                delta: 0,
            };
            let picture = v.surface.presented();
            assert!(v.revoked.load(Ordering::Acquire));
            assert!(v.drawn_link((p.x, p.y), picture.clone()).await.is_some());
            let route = Route {
                view: 1,
                binding: 1,
                destination: None,
            };
            hub.message(&kernel, to(route, Message::Pointer(p, 0, picture)))
                .await;
            let events = crate::tests::drain(&hub.shared.events);
            assert!(
                events.contains(&json!({"event":"openLink","view":1,"value":url})),
                "missing link: {events:?}"
            );
            assert!(!hub.views[0].motion.dragging());
            assert_eq!(hub.current, 2);
            hub.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME"]
fn only_the_current_visible_terminal_can_offer_program_clipboard_writes() {
    use crate::worker::tests::{COPIED, shown};
    use moke_vt::engine::Mutation;
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let shared = Shared::new(Wake(0));
            let mut hub = Hub::new(shared.clone());
            for id in [1, 2] {
                let mut v =
                    shown(async |size| Shell::sample(&kernel, id, size, b"ready".to_vec()).await)
                        .await;
                let shell = v.shell.as_mut().unwrap();
                while !shell
                    .session
                    .turn(|d| d.terminal().transcript_text().unwrap().contains("ready"))
                    .await
                    .unwrap()
                {
                    let snapshot = session::next(Some(shell)).await.unwrap();
                    assert!(!snapshot.stage.terminal());
                    shell.through = snapshot.through;
                }
                v.id = id;
                v.shared = shared.clone();
                v.surface = Surface::new(id);
                v.generation = id;
                v.departed.store(true, Ordering::Release);
                v.focus = false;
                hub.add_fixture(v);
            }
            for view in [1, 2] {
                select(
                    &mut hub,
                    &kernel,
                    Route {
                        view,
                        binding: view,
                        destination: None,
                    },
                )
                .await;
                for v in &mut hub.views {
                    // Both panels are in front, even the one without the keyboard.
                    v.on_show = true;
                    assert!(v.visible());
                    let session = &v.shell.as_ref().unwrap().session;
                    let name = format!("local-{}", v.id);
                    let events = session
                        .turn(move |d| {
                            d.terminal().apply_mutation(
                                name,
                                Mutation::Feed {
                                    bytes: b"\x1b]52;c;bmV3\x07".to_vec(),
                                    visible: true,
                                    visibility_epoch: 100 + view as i64,
                                },
                            )
                        })
                        .await
                        .unwrap()
                        .unwrap()
                        .events;
                    assert!(
                        osc52::sample(&events)
                            .unwrap()
                            .current(session)
                            .await
                            .is_some()
                    );
                    COPIED.set("old".into());
                    v.program_copy(osc52::sample(&events)).await;
                    assert_eq!(COPIED.take(), if v.id == view { "new" } else { "old" });
                    // The UI has left, but the worker has not received Current.
                    v.departed.store(true, Ordering::Release);
                    v.program_copy(osc52::sample(&events)).await;
                    assert!(COPIED.take().is_empty());
                }
            }
            hub.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

// Keep the foreground result pending until the keyboard moves to the other
// terminal. The ordinary prefix belongs to the original session.
#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME and staged runtime"]
fn changing_current_keeps_the_prefix_but_not_a_deferred_paste_or_return() {
    use crate::worker::tests::{RETURNS, TYPED};
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut hub = two_terminals(&kernel).await;
            let left = Route {
                view: 1,
                binding: 1,
                destination: None,
            };
            let right = Route {
                view: 2,
                binding: 2,
                destination: None,
            };
            let clock = hub.shared.input_epoch.clone();
            let text = |s: &str| Message::Text(s.to_owned().into(), clock.stamp());
            let key = |vk, scan: u32, modifiers| {
                let raw = Key {
                    message: 256,
                    vk,
                    scan_flags: scan << 16 | 1,
                    modifiers,
                };
                Message::Key(
                    input::Keys::default().claim(raw, false).unwrap(),
                    clock.stamp(),
                )
            };
            RETURNS.set(0);
            TYPED.take();
            for message in [
                key(13, 28, input::SHIFT),
                text("prefix"),
                key(86, 47, 9),
                key(13, 28, 0),
            ] {
                hub.message(&kernel, to(right, message)).await;
            }
            assert_eq!(hub.views[1].early.len(), 3);
            select(&mut hub, &kernel, left).await;
            assert!(hub.views.iter().all(View::visible));
            let old = &mut hub.views[1];
            assert!(old.shift_enter.is_some());
            assert_eq!(old.early.len(), 1);
            old.sampled(&kernel, old.look.epoch, Default::default())
                .await;
            assert!(!old.pasting() && old.early.is_empty());
            assert_eq!(TYPED.take(), "prefix");
            assert_eq!(RETURNS.get(), 1);
            hub.message(&kernel, to(right, key(13, 28, 0))).await;
            hub.message(&kernel, to(left, text("echo next"))).await;
            hub.message(&kernel, to(left, key(13, 28, 0))).await;
            assert_eq!(TYPED.take(), "echo next");
            assert_eq!(RETURNS.get(), 2);
            hub.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}

#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME"]
fn detaching_one_terminal_keeps_its_copy_and_only_cancels_its_own_paste() {
    use crate::worker::tests::{RETURNS, begin_copy, finish_copy, shown};
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            let mut hub = Hub::new(Shared::new(Wake(0)));
            for id in [1, 2] {
                let mut v =
                    shown(async |size| Shell::sample(&kernel, id, size, b"ready".to_vec()).await)
                        .await;
                v.shared = hub.shared.clone();
                v.id = id;
                v.surface = Surface::new(id);
                v.generation = id;
                v.focus = false;
                v.departed.store(true, Ordering::Release);
                hub.add_fixture(v);
            }
            let right = Route {
                view: 2,
                binding: 2,
                destination: None,
            };
            select(&mut hub, &kernel, right).await;
            begin_copy(&mut hub.views[0]).await;
            // Keep both clipboard tasks off the executor until the first detach.
            let flag = hub.shared.events.accept(41).unwrap();
            hub.message(
                &kernel,
                Message::Command(2, 41, Op::Paste, flag.clone(), json!({"sequence":1})),
            )
            .await;
            let key = Key {
                message: 256,
                vk: 13,
                scan_flags: 28 << 16 | 1,
                modifiers: 0,
            };
            let clock = hub.shared.input_epoch.clone();
            let enter = || {
                Message::Key(
                    input::Keys::default().claim(key, false).unwrap(),
                    clock.stamp(),
                )
            };
            RETURNS.set(0);
            hub.message(&kernel, to(right, enter())).await;
            assert!(hub.views[1].pasting());
            assert_eq!(hub.views[1].early.len(), 1);
            hub.message(&kernel, Message::Detach(1)).await;
            assert_eq!(hub.current, 2);
            assert!(!flag.load(Ordering::Acquire));
            finish_copy(&mut hub.views[0]).await;
            assert!(hub.views[1].pasting());
            hub.message(&kernel, Message::Detach(2)).await;
            assert!(flag.load(Ordering::Acquire));
            assert!(!hub.views[1].pasting() && hub.views[1].early.is_empty());
            hub.message(&kernel, to(right, enter())).await;
            assert_eq!(RETURNS.get(), 0);
            let events = crate::tests::drain(&hub.shared.events);
            let replies: Vec<_> = events.iter().filter(|e| e["id"] == 41).collect();
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0]["status"], "cancelled");
            hub.close(&kernel).await;
        })
        .await
        .unwrap();
    });
}
