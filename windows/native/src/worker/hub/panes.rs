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
        to(route, Message::Text(format!("echo ^{text}").into(), hub.shared.input_epoch.stamp())),
    )
    .await;
    let key = Key {
        message: 256,
        vk: 13,
        scan_flags: 28 << 16 | 1,
        modifiers: 0,
    };
    let enter = input::Keys::default().claim(key, false).unwrap();
    hub.message(kernel, to(route, Message::Key(enter, hub.shared.input_epoch.stamp()))).await;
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
                hub.views.push(v);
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
            assert!(!right.confirm(&shared, serial, &scene));
            assert!(left.waiting() && right.waiting());
            right.show(&shared);
            assert!(left.waiting() && !right.waiting());
            assert!(left.confirm(&shared, serial, &scene));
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
                to(a, Message::Text("echo ^UNSENT\n".to_owned().into(), hub.shared.input_epoch.stamp())),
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
            assert!(!left.confirm(&shared, serial, &scene));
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
