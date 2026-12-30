// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_kernel::{
    control::{Admission, OperationId},
    files::LocalRefusal,
    session::{Local, Seed, Text},
};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

struct Folder(std::path::PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("moke-upload-{}", crate::new_id().unwrap()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().into()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn uploads(kernel: &Kernel) -> (Uploads, UnboundedReceiver<Report>) {
    let (tell, told) = unbounded_channel();
    let tell: Tell = Arc::new(move |report| drop(tell.send(report)));
    (Uploads::new(kernel, tell), told)
}

async fn state(told: &mut UnboundedReceiver<Report>) -> Value {
    match told.recv().await.unwrap() {
        Report::State(state) => state,
        Report::Refused(code) => panic!("refused: {code}"),
    }
}

/// A terminal without a connection that could carry files.
async fn terminal(kernel: &Kernel) -> Session {
    let endpoint = moke_domain::RouteEndpoint {
        address: String::new(),
        port: 0,
        username: String::new(),
    };
    let host = moke_domain::RouteHost {
        id: "local".into(),
        telnet: false,
        use_mosh: false,
        auth: moke_domain::RouteAuth::Password,
        network_id: String::new(),
        jump_id: String::new(),
        endpoint,
    };
    let seed = Seed {
        id: "local".into(),
        target: moke_domain::EffectiveTarget {
            host,
            jump: None,
            network: None,
        },
        epoch: 0,
        text: Text {
            connecting: String::new(),
            failed: String::new(),
            errors: Default::default(),
            disconnected: String::new(),
            normal: String::new(),
            interrupted: String::new(),
            command_exit: String::new(),
        },
        size: moke_vt::Size {
            cols: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        },
        cursor: 0,
        palette: None,
        history: 100,
        forwards: Vec::new(),
    };
    let op = OperationId {
        instance: kernel.port.instance(),
        serial: 1,
    };
    let (member, connector) = Local::preview(b"ready".to_vec()).unwrap().link();
    let admission = kernel.port.open_session(op, seed, member, connector).await;
    assert_eq!(admission.unwrap(), Admission::Accepted);
    kernel.port.session(op).await.unwrap().unwrap()
}

fn run(test: impl AsyncFnOnce(&Kernel)) {
    let kernel = Kernel::new();
    kernel.handle().block_on(async {
        let bounded = tokio::time::timeout(Duration::from_secs(20), test(&kernel));
        bounded.await.unwrap();
    });
}

#[test]
fn files_are_shown_before_anything_is_sent() {
    run(async |kernel| {
        let folder = Folder::new();
        let paths = [folder.file("a b.txt", b"abc"), folder.file("图.png", b"")];
        let (uploads, mut told) = uploads(kernel);
        let list = paths.to_vec();
        uploads.ask(move |_| Batch::of(&list)).unwrap();
        let shown = state(&mut told).await;
        assert_eq!(shown["state"], "asking");
        assert_eq!(shown["total"], 3);
        let files = json!([{"name": "a b.txt", "size": 3}, {"name": "图.png", "size": 0}]);
        assert_eq!(shown["files"], files);
        // Another paste does not replace a question that is still open.
        assert_eq!(uploads.ask(|_| Ok(Batch::default())), Err("uploading"));
        uploads.close(shown["token"].as_u64().unwrap() + 1);
        assert!(told.try_recv().is_err());
        uploads.close(shown["token"].as_u64().unwrap());
        assert_eq!(state(&mut told).await["state"], "closed");

        // A name cannot pass for one with another extension.
        let turned = Batch {
            items: vec![Item {
                path: paths[0].clone(),
                name: "photo\u{202e}gnp.exe".into(),
                size: 1,
            }],
            keep: None,
        };
        uploads.ask(move |_| Ok(turned)).unwrap();
        let shown = state(&mut told).await;
        assert_eq!(shown["files"][0]["name"], "photognp.exe");
        uploads.stop();
        assert_eq!(state(&mut told).await["state"], "closed");

        // One folder refuses the whole selection, and so does a lost file.
        let folders = vec![paths[0].clone(), folder.0.to_str().unwrap().to_owned()];
        let lost = vec![paths[0].clone(), format!("{}x", paths[0])];
        for (list, code) in [(folders, "folder"), (lost, "source")] {
            uploads.ask(move |_| Batch::of(&list)).unwrap();
            assert_eq!(state(&mut told).await["state"], "closed");
            let Some(Report::Refused(why)) = told.recv().await else {
                panic!("{code}");
            };
            assert_eq!(why, code);
        }
    });
}

#[test]
fn a_failed_batch_waits_to_be_sent_again_and_keeps_its_picture() {
    run(async |kernel| {
        let folder = Folder::new();
        let path = folder.file("a.png", b"abc");
        let (uploads, mut told) = uploads(kernel);
        let session = terminal(kernel).await;
        let goal = || Goal {
            session: session.clone(),
            user: "u".into(),
            place: None,
        };
        let picture = Arc::new(());
        let kept = Arc::downgrade(&picture);
        let read = move |_: &dyn Fn() -> bool| {
            Ok(Batch {
                keep: Some(picture),
                ..Batch::of(&[path])?
            })
        };
        uploads.send(read, goal()).unwrap();
        let failed = state(&mut told).await;
        assert_eq!(
            (&failed["state"], &failed["code"]),
            (&json!("failed"), &json!("disconnected"))
        );
        let token = failed["token"].as_u64().unwrap();
        // It stays as it is until the user decides.
        assert!(kept.upgrade().is_some());
        assert_eq!(uploads.insert(token, &session).await, Err("stale"));
        assert_eq!(uploads.confirm(token + 1, goal()), Err("stale"));
        uploads.confirm(token, goal()).unwrap();
        assert_eq!(state(&mut told).await["state"], "failed");
        // The next paste takes its place.
        uploads.ask(|_| Err("clipboard")).unwrap();
        for _ in ["the old one", "the new one"] {
            assert_eq!(state(&mut told).await["state"], "closed");
        }
        assert!(matches!(
            told.recv().await,
            Some(Report::Refused("clipboard"))
        ));
        assert!(kept.upgrade().is_none());
        Uploads::finish(std::slice::from_ref(&uploads)).await;
    });
}

#[test]
fn a_picture_nobody_waits_for_is_given_up() {
    run(async |kernel| {
        let (uploads, mut told) = uploads(kernel);
        let session = terminal(kernel).await;
        let goal = Goal {
            session,
            user: "u".into(),
            place: None,
        };
        let (at, mut seen) = unbounded_channel();
        let read = move |wanted: &dyn Fn() -> bool| {
            at.send(wanted()).unwrap();
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while wanted() && std::time::Instant::now() < end {
                std::thread::yield_now();
            }
            at.send(wanted()).unwrap();
            Err("cancelled")
        };
        uploads.send(read, goal).unwrap();
        assert_eq!(seen.recv().await, Some(true));
        // It can be cancelled, so it has to be on the screen.
        assert_eq!(state(&mut told).await["state"], "reading");
        Uploads::finish(std::slice::from_ref(&uploads)).await;
        assert_eq!(seen.recv().await, Some(false));
        assert_eq!(state(&mut told).await["state"], "closed");
        // Nothing is told of its end, and the next one can start.
        uploads.ask(|_| Err("source")).unwrap();
        assert_eq!(state(&mut told).await["state"], "closed");
        assert!(matches!(told.recv().await, Some(Report::Refused("source"))));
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
        assert_eq!(reason(error), code);
        for chinese in [false, true] {
            let own = crate::message::text(&format!("upload.{code}"), chinese);
            assert!(own.is_some());
            assert!(code == "failed" || own != crate::message::text(code, chinese));
        }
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
