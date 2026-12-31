// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::files::LocalRefusal;

fn run(test: impl AsyncFnOnce(&Kernel)) {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        let bounded = tokio::time::timeout(Duration::from_secs(20), test(&kernel));
        bounded.await.unwrap();
    });
}

#[test]
fn every_failure_has_a_reason_somebody_can_read() {
    let connect = |error| attach::Error::File(FileError::Connect { error, dial: None });
    let write = |error| attach::Error::File(FileError::Operation { error });
    let kind = LocalRefusal::Missing;
    for (error, code) in [
        (attach::Error::Unsafe("/tmp/x".into()), "unsafe"),
        (attach::Error::File(FileError::Local { kind }), "source"),
        (write(SshError::Sftp { status: 4 }), "write"),
        (connect(SshError::NoSftp), "noSftp"),
        (connect(SshError::AuthInput), "login"),
        (write(SshError::Cancelled), "disconnected"),
        (attach::Error::File(FileError::Cancelled), "disconnected"),
        (attach::Error::NoName, "failed"),
    ] {
        assert_eq!(reason(error).code(), code);
    }
}

#[test]
fn only_the_preview_is_limited_to_five_files() {
    for count in [1, 5, 6, 1000] {
        let items = (0..count)
            .map(|i| Item {
                path: String::new(),
                name: format!("{i}.txt"),
                size: 3,
            })
            .collect();
        let current = Current {
            token: 1,
            batch: Batch { items, keep: None },
            stage: Stage::Asking,
        };
        let Report::State(state) = report(&current, 0) else {
            panic!("missing preview")
        };
        let preview = state["files"].as_array().unwrap();
        assert_eq!(preview.len(), count.min(5));
        assert_eq!(
            preview.last().unwrap()["name"],
            format!("{}.txt", count.min(5) - 1)
        );
        assert_eq!(state["count"], count);
        assert_eq!(state["total"], 3 * count);
    }
}

#[test]
fn the_upload_destination_has_one_pair_of_brackets_for_ipv6() {
    for (address, expected) in [
        ("example.org", "dev@example.org:22"),
        ("2001:db8::1", "dev@[2001:db8::1]:22"),
        ("[2001:db8::1]", "dev@[2001:db8::1]:22"),
    ] {
        let endpoint = moke_domain::RouteEndpoint {
            username: "dev".into(),
            address: address.into(),
            port: 22,
        };
        assert_eq!(destination(&endpoint), expected);
    }
}

#[test]
fn retiring_one_network_stops_only_its_uploads_and_blocks_new_batches() {
    run(async |kernel| {
        let groups = ByNetwork::default();
        let view = |id| Uploads::create(kernel, Arc::new(|_| {}), Some(groups.group(id)));
        let first = view("first");
        let second = view("second");
        let owner = Owner::default();
        let token = first.reserve().unwrap();
        current(&mut first.0.state.lock().unwrap().1, token)
            .unwrap()
            .stage = Stage::Sending(owner.clone());
        let pause = groups.pause("first").await.unwrap();
        assert!(pause.interrupted);
        assert_ne!(owner.phase(), moke_kernel::executor::Phase::Open);
        let late = view("first");
        assert_eq!(late.reserve(), Err("cancelled"));
        assert!(second.reserve().is_ok());
        drop(pause);
        assert!(late.reserve().is_ok());
        assert_eq!(second.reserve(), Err("uploading"));
    });
}

#[test]
fn shutdown_waits_for_the_cancelled_reader_to_release_its_file() {
    run(async |kernel| {
        let uploads = Uploads::new(kernel, Arc::new(|_| {}));
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let file = Arc::new(());
        let kept = Arc::downgrade(&file);
        uploads
            .ask(move |current| {
                entered.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(!current());
                Ok(Batch {
                    keep: Some(file),
                    ..Batch::default()
                })
            })
            .unwrap();
        ready.await.unwrap();
        let mut finish = std::pin::pin!(Uploads::finish(std::slice::from_ref(&uploads)));
        std::future::poll_fn(|cx| {
            assert!(finish.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        release.send(()).unwrap();
        finish.await;
        assert!(kept.upgrade().is_none());
    });
}
