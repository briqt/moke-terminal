// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Run with a disposable loopback SSH fixture. Pass port, username and
//! independently obtained SHA256 host fingerprint. Pipe one password line
//! on standard input. No SSH configuration or persistent profile is used.

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() {
    demo::run()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod demo {
    use moke_desktop::{
        control::{Desktop, Inbox},
        remote::{Catalog, Login, Prompt},
        session::seed,
        unix::{Launch, storage::Storage},
    };
    use moke_kernel::{
        control::{Admission, Notice, OperationId},
        rules::{Context, InputResult, Source, Stage},
        session::{Input, Session},
    };
    use moke_vt::{Size, engine::Mutation};
    use serde_json::json;
    use std::{
        fs,
        io::{self, IsTerminal},
        os::unix::fs::DirBuilderExt,
        path::PathBuf,
        sync::{Arc, atomic::AtomicBool},
        time::Duration,
    };
    use zeroize::Zeroizing;

    const START: Size = Size {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };

    fn palette() -> moke_vt::Palette {
        moke_desktop::colors::palette("default", "").table()
    }

    struct Profile(PathBuf);
    impl Drop for Profile {
        fn drop(&mut self) {
            if let Err(e) = fs::remove_dir_all(&self.0) {
                eprintln!("Profile cleanup failed: {e}")
            }
        }
    }

    pub fn run() {
        let mut args = std::env::args().skip(1);
        let port: u16 = args.next().expect("port").parse().unwrap();
        let user = args.next().expect("user");
        let fingerprint = args.next().expect("expected host fingerprint");
        assert!(
            !io::stdin().is_terminal(),
            "pipe the password through stdin"
        );
        let mut password = Zeroizing::new(String::new());
        io::stdin().read_line(&mut password).unwrap();
        while password.ends_with(['\n', '\r']) {
            password.pop();
        }
        let mut key = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(&mut *key).unwrap();
        let mut id = [0; 16];
        getrandom::getrandom(&mut id).unwrap();
        let root = std::env::temp_dir().join(format!("terminal-{:032x}", u128::from_ne_bytes(id)));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let profile = Profile(root.clone());
        let desktop = Desktop::new(Catalog::open, move || {
            Storage::open_directory(&root.join("profile"), key.clone())
                .ok()
                .map(Storage::into_store)
        });
        desktop.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(40), async {
                desktop.port.tmux_start().await.unwrap();
                #[cfg(target_os="macos")]
                let (shell,args) = ("/bin/zsh",vec!["-f".into()]);
                #[cfg(target_os="linux")]
                let (shell,args) = ("/bin/bash",vec!["--noprofile".into(),"--norc".into()]);
                let dir = profile.0.join("工作 目录");
                fs::create_dir(&dir).unwrap();
                let launch = Launch::isolated(&profile.0,&dir,shell.as_ref(),args,"demo").unwrap();
                let (membership,connector,started) = launch.link_observed();
                let inbox = subscribe(&desktop,1);
                let op = inbox.owner();
                assert_eq!(desktop.port.open_session(op,seed("local".into(),START,palette()),membership,connector).await.unwrap(),Admission::Accepted);
                let process = started.await.unwrap().unwrap();
                let local = desktop.port.session(op).await.unwrap().unwrap();
                visible(&local,true,1).await;
                ready(&local).await;
                input(&local,r#"stty -echo; case "$0" in -*) printf 'login %s\n' "$(stty size)";; esac"#).await;
                expect(&local,"login 24 80").await;
                input(&local,r#"test "$PWD" = "$HOME/工作 目录" && printf 'cwd %s\n' ok"#).await;
                expect(&local,"cwd ok").await;
                #[cfg(target_os="macos")]
                {
                    input(&local,r#"test "$(logname)" = "$(id -un)" && printf 'account %s\n' ok"#).await;
                    expect(&local,"account ok").await;
                }
                local.turn(|d| d.control(Mutation::Resize {size:Size{rows:32,cols:97,..START},anchor:None})).await.unwrap().unwrap();
                input(&local,r#"token=中文; printf 'local %s %s\n' "$token" "$(stty size)""#).await;
                expect(&local,"local 中文 32 97").await;
                println!("Login shell, working directory, UTF-8 and resize passed");
                visible(&local,false,2).await;
                let cancel = Arc::new(AtomicBool::new(false));
                let reference = desktop.catalog.save(&json!({
                    "address":std::net::Ipv4Addr::LOCALHOST.to_string(),"port":port,"user":user,"tmux":false
                }),&cancel).await.unwrap();
                let host = desktop.catalog.resolve(&reference).await.unwrap();
                let link = desktop.sessions.first(host.clone()).await.unwrap();
                desktop.sessions.adopt(&link);
                let remote_inbox = subscribe(&desktop,2);
                let remote_op = remote_inbox.owner();
                let (tx,mut rx) = tokio::sync::mpsc::unbounded_channel();
                let login = Login::new(desktop.port.clone(),host,remote_op.serial,desktop.catalog.clone(),cancel,move |event,fields| {
                    if event=="ask" { let _ = tx.send(fields); }
                });
                let port = login.port().unwrap();
                desktop.register(login.clone());
                let mut seed = seed(link.scope.connection_id.clone(),START,palette());
                seed.target = login.host.target.clone();
                let (membership,connector) = link.options().unwrap().link(desktop.ssh.clone());
                assert_eq!(port.open_session(remote_op,seed,membership,connector).await.unwrap(),Admission::Accepted);
                let remote = port.session(remote_op).await.unwrap().unwrap();
                visible(&remote,true,1).await;
                let prompts = async {
                    let key = rx.recv().await.unwrap();
                    assert_eq!(key["kind"],"trust");
                    assert_eq!(key["fingerprint"],fingerprint);
                    login.answer(login.attempt,key["ask"].as_u64().unwrap(),Prompt::Trust(true)).unwrap();
                    let auth = rx.recv().await.unwrap();
                    assert_eq!(auth["kind"],"password");
                    login.answer(login.attempt,auth["ask"].as_u64().unwrap(),Prompt::Password(password)).unwrap();
                };
                tokio::join!(prompts,ready(&remote));
                input(&remote,r#"printf 'remote %s\n' connected"#).await;
                expect(&remote,"remote connected").await;
                visible(&remote,false,2).await;
                visible(&local,true,3).await;
                input(&local,r#"printf 'back %s\n' "$token""#).await;
                expect(&local,"back 中文").await;
                assert!(!screen(&local).await.contains("remote connected"));
                assert!(!screen(&remote).await.contains("back 中文"));
                println!("SSH host key, password and return to original session passed");
                close(&desktop,remote_inbox,remote).await;
                desktop.sessions.close(&link).await;
                close(&desktop,inbox,local).await;
                process.reaped().await.unwrap();
                assert!(desktop.sessions.finish().await);
                desktop.catalog.finish().await;
                println!("Both sessions closed and local child reaped");
            }).await.expect("session deadline");
        });
    }

    fn subscribe(desktop: &Desktop, serial: u64) -> Inbox {
        desktop
            .listen(OperationId {
                instance: desktop.port.instance(),
                serial,
            })
            .unwrap()
    }

    async fn visible(session: &Session, visible: bool, epoch: i64) {
        session
            .turn(move |d| {
                d.context(
                    Context {
                        visible,
                        epoch,
                        ..Context::default()
                    },
                    epoch as u64,
                )
            })
            .await
            .unwrap()
            .unwrap();
    }

    async fn ready(session: &Session) {
        let mut after = 0;
        loop {
            let view = session.next(after).await.unwrap();
            if view.stage == Stage::Ready {
                break;
            }
            assert!(!view.stage.terminal(), "session failed to open");
            after = view.through;
        }
    }

    async fn input(session: &Session, text: &str) {
        let bytes = format!("{text}\r").into_bytes();
        assert_eq!(
            session
                .turn(move |d| d.input(Input::Bytes(bytes), Source::User))
                .await
                .unwrap(),
            InputResult::Accepted
        );
    }

    async fn screen(session: &Session) -> String {
        session
            .turn(|d| d.terminal().transcript_text().unwrap())
            .await
            .unwrap()
    }

    async fn expect(session: &Session, text: &str) {
        let mut after = 0;
        loop {
            let view = session.next(after).await.unwrap();
            if screen(session).await.contains(text) {
                break;
            }
            assert!(!view.stage.terminal(), "session ended before {text}");
            after = view.through;
        }
    }

    async fn close(desktop: &Desktop, inbox: Inbox, session: Session) {
        let owner = inbox.owner();
        desktop.unregister(owner.serial);
        session.stop();
        loop {
            let item = inbox.next().await.unwrap();
            if matches!(item,Notice::Terminal {op,..} if op==owner) {
                break;
            }
        }
        assert!(desktop.port.dispose(owner).await.unwrap());
    }
}
