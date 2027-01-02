// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A shell with no native UI. All grants, moves and data belong to a
//! freshly created temporary home.
use super::*;
use crate::file_panel::{
    self as panel,
    host::{TestDisk, copies},
};
use crate::{
    protocol::{EMPTY, MORE, OK},
    unix::host::{Focus, Host},
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    sync::mpsc as sync,
    time::Instant,
};
use std::{
    sync::{Mutex, atomic::Ordering},
    time::Duration,
};
use tokio::sync::oneshot;

struct Bell(sync::SyncSender<()>);
impl Wake for Bell {
    fn signal(&self) {
        let _ = self.0.try_send(());
    }
}
struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("moke-files-host-{}", crate::new_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::create_dir(path.join("Downloads")).unwrap();
        Self(path)
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        assert_eq!(
            self.0.parent(),
            Some(std::env::temp_dir().canonicalize().unwrap().as_path())
        );
        fs::remove_dir_all(&self.0).unwrap();
    }
}

struct Shell {
    host: Host<Bell>,
    rx: sync::Receiver<()>,
    events: VecDeque<Value>,
    id: u64,
    view: u64,
    revision: u64,
    focus: Option<Focus>,
    screen: String,
}
const WAIT: Duration = Duration::from_secs(15);
impl Shell {
    fn start(home: &Home) -> Self {
        let (tx, rx) = sync::sync_channel(1);
        let host = Host::new(Bell(tx), "en".into(), Some(home.0.clone())).unwrap();
        assert_eq!(host.appearance(true, false), OK);
        Self {
            host,
            rx,
            events: VecDeque::new(),
            id: 0,
            view: 1,
            revision: 0,
            focus: None,
            screen: String::new(),
        }
    }
    fn disk(&self) -> &TestDisk {
        &self.host.shared.files.get().unwrap().disk
    }
    fn send(&mut self, body: Value) -> u64 {
        self.id += 1;
        let message = serde_json::to_vec(&body).unwrap();
        assert_eq!(self.host.command(self.id, &message), OK);
        self.id
    }
    fn read(&mut self, until: Instant) {
        let mut bytes = vec![0; 8192];
        self.rx
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|_| {
                panic!(
                    "pending {:?}",
                    self.events
                        .iter()
                        .map(|v| (&v["event"], &v["value"]["kind"], &v["value"]["reason"]))
                        .take(20)
                        .collect::<Vec<_>>()
                )
            });
        while let Some(image) = self.host.take_frame() {
            self.screen = image
                .frame
                .rows
                .iter()
                .flat_map(|r| &r.cells)
                .map(|c| c.text.as_str())
                .collect();
            self.host.presented(image.binding, image.serial);
        }
        loop {
            assert!(Instant::now() < until);
            let mut n = 0;
            match self.host.poll(&mut bytes, &mut n) {
                EMPTY => break,
                MORE => {
                    bytes.resize(n, 0);
                    continue;
                }
                OK => (),
                rc => panic!("{rc}"),
            }
            let v: Value = serde_json::from_slice(&bytes[..n]).unwrap();
            if v["event"] == "ask" {
                let q = &v["value"];
                let mut answer =
                    json!({"op":"answer","view":v["view"],"attempt":q["attempt"],"ask":q["ask"]});
                match q["kind"].as_str() {
                    Some("trust") => answer["accept"] = true.into(),
                    Some("password") => {
                        answer["password"] = std::env::var("MOKE_SSH_IT_PASS").unwrap().into()
                    }
                    _ => panic!("unexpected prompt"),
                }
                self.send(answer);
            } else if !matches!(
                v["event"].as_str(),
                Some("tabs" | "sections" | "title" | "recentChanged")
            ) {
                self.events.push_back(v);
            }
        }
    }
    fn wait(&mut self, mut matches: impl FnMut(&Value) -> bool) -> Value {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(i) = self.events.iter().position(&mut matches) {
                return self.events.remove(i).unwrap();
            }
            self.read(end);
        }
    }
    fn echo(&mut self, i: u64) -> Duration {
        let now = Instant::now();
        let focus = self.focus.unwrap();
        assert_eq!(
            self.host.text(focus, &format!("echo 'file-'{i}"), false),
            OK
        );
        assert_eq!(
            self.host.key(
                focus,
                moke_vt::engine::VtInput::Physical {
                    key: "ENTER".into(),
                    modifiers: 0
                }
            ),
            OK
        );
        while !self.screen.contains(&format!("file-{i}")) {
            self.read(now + Duration::from_secs(6));
        }
        now.elapsed()
    }
    fn call(&mut self, body: Value) -> Value {
        let id = self.send(body);
        let result = self.wait(|v| v["id"] == id);
        assert_eq!(result["status"], "ok", "{result}");
        result["data"].clone()
    }
    fn event(&mut self, kind: &str) -> Value {
        let view = self.view;
        let value =
            self.wait(|v| v["event"] == "files" && v["view"] == view && v["value"]["kind"] == kind);
        value["value"].clone()
    }
    fn show(&mut self, view: u64, attempt: u64) {
        self.id += 1;
        let focus = Focus {
            view,
            attempt,
            binding: self.id,
            question: 0,
        };
        if let Some(old) = self.focus.replace(focus) {
            assert_eq!(self.host.withdraw(old), OK);
        }
        self.view = view;
        assert_eq!(
            self.host.surface(
                focus,
                moke_vt::Size {
                    cols: 80,
                    rows: 24,
                    cell_width: 8,
                    cell_height: 18
                }
            ),
            OK
        );
        assert_eq!(self.host.current(focus), OK);
    }
    fn open(&mut self, view: u64, host: Option<Value>) {
        let mut body = json!({"op":"open","view":view});
        if let Some(card) = host {
            body["host"] = card;
        }
        self.call(body);
        let event = self.wait(|v| {
            v["event"] == "session" && v["view"] == view && v["value"]["stage"] == "ready"
        });
        if std::env::var_os("MOKE_MOSH_IT").is_some() {
            assert_eq!(event["value"]["protocol"], "mosh");
        }
        self.show(view, event["value"]["attempt"].as_u64().unwrap());
    }
    fn panel(&mut self, mut body: Value) -> Value {
        body["op"] = "files".into();
        body["view"] = self.view.into();
        if !matches!(body["action"].as_str(), Some("nativeReply" | "visible")) {
            body["revision"] = self.revision.into();
        }
        self.call(body)
    }
    fn listed(&mut self) {
        let v = self.event("end");
        self.revision = v["revision"].as_u64().unwrap();
    }
    fn native(&mut self, operation: &str, result: Value) {
        let job = self.event("native");
        assert_eq!(job["operation"], operation);
        self.panel(json!({"action":"nativeReply","request":job["request"],"result":result}));
    }
    fn show_panel(&mut self) {
        assert_eq!(self.call(json!({"op":"info"}))["files"], true);
        self.panel(json!({"action":"visible","visible":true}));
        self.listed();
    }
    fn finish(mut self) {
        self.host.shutdown();
        let end = Instant::now() + WAIT;
        while !self.host.drained() {
            self.read(end);
        }
    }
}

#[test]
fn gated_panel_runs_in_an_isolated_shell() {
    if !panel::enabled() {
        assert!(std::env::var_os("MOKE_TEST_FILE_CHILD").is_none());
        let home = Home::new();
        let mut off = Shell::start(&home);
        assert_eq!(off.call(json!({"op":"info"}))["files"], false);
        assert!(off.host.shared.files.get().is_none());
        assert_eq!(
            off.host.command(
                2,
                br#"{"op":"files","view":1,"action":"visible","visible":true}"#
            ),
            crate::protocol::INVALID
        );
        off.finish();
        let mut process = std::process::Command::new(std::env::current_exe().unwrap())
            .env("MOKE_FILES", "1")
            .env("MOKE_TEST_FILE_CHILD", "1")
            .args([
                "--exact",
                "unix::host::files::tests::gated_panel_runs_in_an_isolated_shell",
                "--nocapture",
            ])
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(65);
        loop {
            if let Some(status) = process.try_wait().unwrap() {
                assert!(status.success());
                return;
            }
            if Instant::now() >= end {
                let _ = process.kill();
                let _ = process.wait();
                panic!("test shell timed out")
            }
            std::thread::park_timeout(Duration::from_millis(20));
        }
    }
    let home = Home::new();
    let path = home.0.join("log");
    fs::write(&path, b"start").unwrap();
    fs::create_dir(home.0.join("folder")).unwrap();
    symlink("folder", home.0.join("link")).unwrap();
    let mut shell = Shell::start(&home);
    shell.open(1, None);
    shell.echo(100);
    let before = shell.echo(101);
    assert_eq!(shell.disk().reads.load(Ordering::SeqCst), 0);
    let (entered, ready) = sync::channel();
    let (release, wait) = oneshot::channel();
    *shell.disk().hold.lock().unwrap() = Some((entered, wait));
    shell.panel(json!({"action":"visible","visible":true}));
    ready.recv_timeout(WAIT).unwrap();
    let held = shell.echo(102);
    println!("PTY echo with panel closed {before:?}, waiting for disk {held:?}");
    let _ = release.send(());
    shell.listed();
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b" end")
        .unwrap();
    shell.panel(json!({"action":"preview","key":"log"}));
    let preview = shell.wait(|v| v["event"] == "files" && v["value"]["content"].is_u64());
    let id = preview["value"]["content"].as_u64().unwrap();
    assert!(
        matches!(shell.host.file_content(1,id),Some(Content::Text{bytes,..}) if bytes.as_ref()==b"start end")
    );
    shell.panel(json!({"action":"back"}));
    assert!(shell.host.file_content(1, id).is_none());
    shell.panel(json!({"action":"delete","keys":["log"]}));
    let action = shell.event("native");
    assert_eq!(action["operation"], "trash");
    assert_eq!(action["path"], path.to_str().unwrap());
    fs::rename(&path, home.0.join("recycled")).unwrap();
    shell.panel(
        json!({"action":"nativeReply","request":action["request"],"result":{"status":"moved"}}),
    );
    assert_eq!(shell.event("result")["recycled"], 1);
    shell.listed();
    shell.panel(json!({"action":"enter","key":"link"}));
    // A replay and a completed refresh may both have ended the parent.
    // Only the new path and its matching end can enable a child action.
    let path = home.0.join("link");
    let entered = shell.wait(|v| {
        v["event"] == "files"
            && v["view"] == 1
            && v["value"]["kind"] == "location"
            && v["value"]["location"]["path"] == path.to_str().unwrap()
    });
    shell.revision = entered["value"]["revision"].as_u64().unwrap();
    let revision = shell.revision;
    shell.wait(|v| {
        v["event"] == "files"
            && v["view"] == 1
            && v["value"]["kind"] == "end"
            && v["value"]["revision"] == revision
    });
    shell.events.retain(|v| {
        v["value"]["kind"] != "end"
            || v["value"]["revision"]
                .as_u64()
                .is_some_and(|r| r > revision)
    });
    shell.panel(json!({"action":"import"}));
    shell.native(
        "chooseSources",
        json!({"status":"sources","paths":[home.0.join("recycled")]}),
    );
    assert_eq!(shell.event("result")["completed"], 1);
    assert_eq!(
        fs::read(home.0.join("folder/recycled")).unwrap(),
        b"start end"
    );
    shell.listed();
    shell.panel(json!({"action":"interaction","reason":"drag","active":true}));
    shell
        .panel(json!({"action":"drop","paths":[home.0.join("Downloads"),home.0.join("link"),home.0.join("absent"),home.0.join("recycled")]}));
    shell.wait(|v| v["value"]["reason"]["code"] == "files.skippedSources");
    let ask = shell.event("ask");
    shell.panel(json!({"action":"answer","request":ask["request"],"choice":"keepBoth"}));
    assert_eq!(shell.event("result")["completed"], 1);
    assert_eq!(fs::read_dir(home.0.join("folder")).unwrap().count(), 2);
    shell.panel(json!({"action":"visible","visible":false}));
    shell.finish();
    shell_trash_reports_are_not_the_result();
    hidden_panes_leave_the_keyboard_and_disk_alone();
    opening_a_panel_is_independent_of_surface_delivery();
    a_locked_record_store_leaves_time_for_shell_exit();
    unfinished_downloads_go_with_their_records();
}

/// Without a server: what the records and the files say decides alone.
fn unfinished_downloads_go_with_their_records() {
    use crate::disk::grant::Grant;
    use moke_kernel::files::queue::{Row, Version};
    use std::io::Write;
    let home = Home::new();
    let dir = home.0.join("Downloads");
    let mut shell = Shell::start(&home);
    shell.open(1, None);
    shell.show_panel();
    let begin = |shell: &mut Shell, name: &str| {
        let (file, mut output) = Grant::download(&dir, name, None).unwrap();
        output.write_all(b"part").unwrap();
        drop(output);
        let (length, modified) = file.measure().unwrap();
        shell.host.shared.files.get().unwrap().enqueue(Row {
            id: name.into(),
            host: "host".into(),
            label: "host".into(),
            upload: false,
            path: format!("/{name}"),
            name: name.into(),
            uri: file.encode().unwrap(),
            tree: String::new(),
            actual_tree: Some(String::new()),
            total: Some(8),
            done: 4,
            state: moke_domain::CheckpointState::Queued,
            error: None,
            size: Some(8),
            modified: None,
            verified: Some(true),
            uid: None,
            gid: None,
            append: true,
            created: 0,
            destination: None,
            server: None,
            folder: None,
            restart: None,
            saved_as: None,
            left: Some(Version { length, modified }),
        });
        // There is no connection to go on with.
        shell.wait(|v| v["value"]["task"] == name && v["value"]["state"] == "failed");
    };
    let notice = |v: &Value| v["value"]["reason"]["code"] == "files.partialKept";
    begin(&mut shell, "removed");
    shell.panel(json!({"action":"transfer","task":"removed","operation":"remove"}));
    shell.wait(|v| v["value"]["kind"] == "removeTransfer");
    assert!(!dir.join("removed").exists());

    begin(&mut shell, "cleared");
    begin(&mut shell, "changed");
    let changed = dir.join("changed");
    let mut other = fs::OpenOptions::new().append(true).open(&changed).unwrap();
    other.write_all(b"mine").unwrap();
    assert!(!shell.events.iter().any(notice));
    shell.panel(json!({"action":"clearRecords"}));
    let said = shell.wait(notice);
    let text = said["value"]["reason"]["text"].as_str().unwrap();
    assert!(text.contains(changed.to_str().unwrap()), "{text}");
    for _ in 0..2 {
        shell.wait(|v| v["value"]["kind"] == "removeTransfer");
    }
    assert!(!dir.join("cleared").exists());
    assert_eq!(fs::read(&changed).unwrap(), b"partmine");
    shell.finish();
}

impl Shell {
    fn ssh(&mut self, view: u64) -> Value {
        let addr = std::env::var("MOKE_SSH_IT").unwrap();
        let addr = addr.parse::<std::net::SocketAddr>().unwrap();
        assert!(addr.ip().is_loopback());
        let user = std::env::var("MOKE_SSH_IT_USER").unwrap();
        let protocol = if std::env::var_os("MOKE_MOSH_IT").is_some() {
            "mosh"
        } else {
            "ssh"
        };
        let card=self.call(json!({"op":"saveHost","user":user,"address":addr.ip().to_string(),"port":addr.port(),"protocol":protocol,"tmux":false}));
        self.open(view, Some(card.clone()));
        card
    }
    fn transfer(&mut self, upload: bool) -> Value {
        let event = self.wait(|v| {
            v["event"] == "files"
                && v["value"]["kind"] == "transfer"
                && v["value"]["upload"] == upload
                // Draining can produce another update for this same task.
                // Do not consume that update as the next transfer's result.
                && v["value"]["draining"] == false
                && matches!(
                    v["value"]["state"].as_str(),
                    Some("done" | "failed" | "cancelled")
                )
        });
        assert_eq!(event["value"]["state"], "done", "{event}");
        event["value"].clone()
    }
    fn refresh(&mut self) {
        self.panel(json!({"action":"refresh"}));
        self.listed();
    }
}

#[test]
#[ignore = "requires an isolated loopback SSH server"]
fn the_test_shell_borrows_the_terminal_for_listing_changes_and_transfers() {
    let home = Home::new();
    let mut shell = Shell::start(&home);
    shell.ssh(1);
    shell.show_panel();
    let name = crate::new_id().unwrap();
    let path = home.0.join(&name);
    fs::write(&path, b"from the test shell").unwrap();
    shell.panel(json!({"action":"import"}));
    shell.native("chooseSources", json!({"status":"sources","paths":[path]}));
    let uploaded = shell.transfer(true);
    assert_eq!(uploaded["name"], name);
    shell.refresh();
    shell.panel(json!({"action":"preview","key":name}));
    let preview = shell.wait(|v| {
        v["event"] == "files" && v["value"]["kind"] == "preview" && v["value"]["content"].is_u64()
    });
    let id = preview["value"]["content"].as_u64().unwrap();
    let (bytes, is_path) = shell.host.file_bytes(1, id, false).unwrap();
    assert!(!is_path);
    assert_eq!(&*bytes, b"from the test shell");
    shell.panel(json!({"action":"open","key":name}));
    let launch = shell.event("native");
    assert_eq!(launch["operation"], "launch");
    let copy = shell
        .host
        .file_copy(1, launch["token"].as_u64().unwrap())
        .unwrap();
    assert_eq!(fs::read(&copy).unwrap(), b"from the test shell");
    assert_eq!(
        fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
        0o400
    );
    shell.panel(
        json!({"action":"nativeReply","request":launch["request"],"result":{"status":"ok"}}),
    );
    shell.panel(json!({"action":"back"}));
    shell.panel(json!({"action":"download","keys":[name],"choose":false}));
    shell.transfer(false);
    assert_eq!(
        fs::read(home.0.join("Downloads").join(&name)).unwrap(),
        b"from the test shell"
    );
    let save = home.0.join("renamed");
    fs::write(&save, b"before").unwrap();
    shell.panel(json!({"action":"download","keys":[name],"choose":true}));
    shell.native("saveAs", json!({"status":"destination","path":save}));
    assert_eq!(shell.transfer(false)["path"], save.to_str().unwrap());
    assert_eq!(fs::read(save).unwrap(), b"from the test shell");
    let mut old = name;
    for i in 0..17 {
        let new = format!("{}-{i}", crate::new_id().unwrap());
        shell.panel(json!({"action":"rename","key":old}));
        shell.panel(json!({"action":"submit","text":new}));
        let result = shell.event("result");
        assert_eq!(result["completed"], 1, "{result}");
        shell.refresh();
        old = new;
    }
    shell.panel(json!({"action":"delete","keys":[old]}));
    let ask = shell.event("ask");
    shell.panel(json!({"action":"answer","request":ask["request"],"choice":"delete"}));
    assert_eq!(shell.event("result")["removed"], 1);
    shell.finish();
    assert!(!copy.exists());
}

impl Shell {
    fn persisted(home: &Home) -> Self {
        let (tx, rx) = sync::sync_channel(1);
        let dir = home.0.join("profile");
        let host = Host::with_data(
            Bell(tx),
            "en".into(),
            Some(home.0.clone()),
            None,
            move || {
                crate::unix::storage::Storage::open_directory(
                    &dir,
                    zeroize::Zeroizing::new([4; 32]),
                )
                .ok()
                .map(|s| crate::unix::storage::ProfileData::Saved(std::sync::Arc::new(s)))
            },
        )
        .unwrap();
        host.appearance(true, false);
        Self {
            host,
            rx,
            events: VecDeque::new(),
            id: 0,
            view: 1,
            revision: 0,
            focus: None,
            screen: String::new(),
        }
    }
    fn download(&mut self, name: &str) {
        self.panel(json!({"action":"download","keys":[name],"choose":false}));
    }
}

#[test]
#[ignore = "requires a throttled loopback SSH server with two fixture files"]
fn one_pane_stops_without_the_other_and_a_new_host_resumes_the_download() {
    let home = Home::new();
    let mut shell = Shell::persisted(&home);
    let card = shell.ssh(1);
    shell.show_panel();
    shell.download("big");
    let row = shell.wait(|v| {
        v["event"] == "files"
            && v["value"]["kind"] == "transfer"
            && v["value"]["state"] == "running"
            && v["value"]["done"].as_u64().is_some_and(|n| n > 0)
    });
    let task = row["value"]["task"].clone();
    shell.open(2, Some(card.clone()));
    shell.listed();
    shell.download("small");
    let prepared = shell.panel(json!({"action":"prepareClose","views":[1,99],"exit":false}));
    assert_eq!(prepared["count"], 1);
    let request = prepared["request"].clone();
    let state = shell.panel(json!({"action":"confirmClose","request":request}));
    assert!(state["ready"] == true || state["waiting"] == true);
    let other = shell.wait(|v| {
        v["event"] == "files"
            && v["value"]["kind"] == "transfer"
            && v["value"]["name"] == "small"
            && v["value"]["state"] == "done"
    });
    assert_eq!(other["value"]["done"], 4);
    let ready = shell.panel(json!({"action":"closeState","request":request}));
    assert_eq!(ready["ready"], true);
    let ended = shell.call(json!({"op":"close","view":1,"requireUndo":true}));
    assert_eq!(ended["undo"], true);
    shell.call(json!({"op":"undo","view":1}));
    shell.finish();
    let partial = home.0.join("Downloads/big");
    let received = fs::metadata(&partial).unwrap().len();
    assert!((1..8 * 1024 * 1024).contains(&received));
    assert_eq!(fs::read(home.0.join("Downloads/small")).unwrap(), b"tiny");

    let mut again = Shell::persisted(&home);
    again.open(1, Some(card));
    again.show_panel();
    let restored = again.wait(|v| {
        v["event"] == "files" && v["value"]["task"] == task && v["value"]["state"] == "failed"
    });
    assert!(restored["value"]["done"].as_u64().unwrap() > 0);
    // Rebuilding the panel repeats the restored row. Observe the next
    // attempt from its own queued or running notification.
    again.events.retain(|v| v["value"]["task"] != task);
    again.panel(json!({"action":"transfer","task":task,"operation":"resume"}));
    let started = again.wait(|v| v["value"]["task"] == task && v["value"]["state"] == "running");
    assert!(
        started["value"]["done"].as_u64().unwrap() >= restored["value"]["done"].as_u64().unwrap()
    );
    let complete = again.transfer(false);
    assert_eq!(complete["task"], task);
    assert_eq!(fs::read(&partial).unwrap(), vec![b'x'; 8 * 1024 * 1024]);
    assert_eq!(fs::read_dir(home.0.join("Downloads")).unwrap().count(), 2);
    again.finish();
}

fn shell_trash_reports_are_not_the_result() {
    for outcome in ["unchanged", "stop", "replaced"] {
        let home = Home::new();
        let path = home.0.join("log");
        fs::write(&path, "old").unwrap();
        fs::write(home.0.join("next"), "next").unwrap();
        let mut shell = Shell::start(&home);
        shell.open(1, None);
        shell.show_panel();
        shell.panel(json!({"action":"delete","keys":["log","next"]}));
        let native = shell.event("native");
        assert_eq!(native["operation"], "trash");
        let request = native["request"].clone();
        let wrong=shell.send(json!({"op":"files","action":"nativeReply","view":2,"request":request,"result":{"status":"moved"}}));
        assert_eq!(shell.wait(|v| v["id"] == wrong)["status"], "error");
        let reply = |status: &str| json!({"action":"nativeReply","request":request,"result":{"status":status}});
        match outcome {
            "stop" => {
                let progress = shell.event("progress");
                shell.panel(json!({"action":"stop","request":progress["request"]}));
                assert_eq!(shell.event("cancelNative")["request"], request);
                fs::rename(&path, home.0.join("moved")).unwrap();
                shell.panel(reply("moved"));
                let result = shell.event("result");
                assert_eq!(result["stopped"], true);
                assert_eq!(result["recycled"], 1);
            }
            "replaced" => {
                shell.panel(reply("unavailable"));
                shell.native("trash", json!({"status":"unavailable"}));
                let ask = shell.event("ask");
                fs::rename(&path, home.0.join("moved")).unwrap();
                fs::write(&path, "new").unwrap();
                shell.panel(json!({"action":"answer","request":ask["request"],"choice":"delete"}));
                let result = shell.event("result");
                assert_eq!(result["removed"], 0);
                assert_eq!(fs::read(&path).unwrap(), b"new");
            }
            _ => {
                shell.panel(reply("moved"));
                let result = shell.event("result");
                assert_eq!(result["recycled"], 0);
                assert_eq!(fs::read(&path).unwrap(), b"old");
            }
        }
        assert_eq!(fs::read(home.0.join("next")).unwrap(), b"next");
        shell.finish();
    }
}

impl Shell {
    fn enter(&self, line: &str) {
        let f = self.focus.unwrap();
        assert_eq!(self.host.text(f, line, false), OK);
        assert_eq!(
            self.host.key(
                f,
                moke_vt::engine::VtInput::Physical {
                    key: "ENTER".into(),
                    modifiers: 0
                }
            ),
            OK
        );
    }
}
fn hidden_panes_leave_the_keyboard_and_disk_alone() {
    let home = Home::new();
    fs::write(home.0.join("original"), "copy").unwrap();
    fs::create_dir(home.0.join("other")).unwrap();
    let mut shell = Shell::start(&home);
    shell.open(1, None);
    shell.show_panel();
    shell.panel(json!({"action":"rename","key":"original"}));
    shell.enter("cd other");
    shell.echo(201);
    shell.panel(json!({"action":"submit","text":"edited"}));
    assert_eq!(shell.event("result")["completed"], 1);
    assert_eq!(fs::read(home.0.join("edited")).unwrap(), b"copy");
    let other = home.0.join("other");
    shell.wait(|v| {
        v["value"]["kind"] == "location"
            && v["value"]["location"]["path"] == other.to_str().unwrap()
    });
    shell.panel(json!({"action":"visible","visible":false}));
    let before = shell.disk().reads.load(Ordering::SeqCst);
    shell.enter("cd ..");
    shell.echo(202);
    shell.open(2, None);
    assert_eq!(shell.disk().reads.load(Ordering::SeqCst), before);
    shell.finish();
}

#[test]
#[ignore = "requires an isolated loopback SSH server"]
fn a_reconnected_pane_uses_the_new_session_only_when_visible() {
    let home = Home::new();
    let mut shell = Shell::start(&home);
    shell.ssh(1);
    assert_eq!(shell.disk().pages.load(Ordering::SeqCst), 0);
    shell.show_panel();
    let old = shell.focus.unwrap();
    shell.panel(json!({"action":"visible","visible":false}));
    shell.enter("exit");
    shell.wait(|v| v["event"] == "session" && v["value"]["stage"] == "disconnected");
    shell.call(json!({"op":"restart","view":1}));
    let ready = shell.wait(|v| {
        v["event"] == "session"
            && v["value"]["stage"] == "ready"
            && v["value"]["attempt"] != old.attempt
    });
    shell.show(1, ready["value"]["attempt"].as_u64().unwrap());
    assert_eq!(shell.disk().pages.load(Ordering::SeqCst), 1);
    shell.events.retain(|v| v["event"] != "files");
    shell.show_panel();
    // Reopening first replays the old list. Only a fresh directory
    // from the new session can restore write access.
    shell.wait(|v| v["value"]["kind"] == "location" && v["value"]["writable"] == true);
    assert_eq!(shell.disk().pages.load(Ordering::SeqCst), 2);
    shell.finish();
}

#[tokio::test]
async fn abandoned_copies_exclude_other_instances_and_late_creations() {
    let home = Home::new();
    let copies = copies::Copies::new(Some(home.0.clone()), tokio::runtime::Handle::current());
    let read = copies.begin(1, 3);
    drop(copies.create(3, 4, None).unwrap());
    assert!(read.keep(4));
    drop(read);
    assert!(copies.create(3, 5, Some("late")).is_err());
    let path = copies.path(1, 4).unwrap();
    assert!(copies.path(2, 4).is_none());
    let abandoned = path.with_file_name(format!("copy-{}-old", crate::new_id().unwrap()));
    let other = path.with_file_name("unrelated");
    fs::write(&abandoned, b"old").unwrap();
    fs::set_permissions(&abandoned, fs::Permissions::from_mode(0o400)).unwrap();
    fs::write(&other, b"safe").unwrap();
    copies.clean().unwrap();
    assert!(!abandoned.exists() && other.exists() && path.exists());
    drop(copies);
    assert!(!path.exists());
}

#[test]
#[ignore = "local file panel throughput measurement with MOKE_FILES=1"]
fn listing_through_the_host() {
    assert!(panel::enabled());
    for count in [10_000, 50_000] {
        let home = Home::new();
        for index in 0..count {
            fs::File::create_new(home.0.join(format!("entry-{index}.txt"))).unwrap();
        }
        let mut shell = Shell::start(&home);
        shell.open(1, None);
        shell.echo(1);
        let mut buffer = vec![0; 8192];
        let mut rows = 0;
        let mut first = None;
        let mut longest = Duration::ZERO;
        let start = Instant::now();
        let end = start + Duration::from_secs(60);
        shell.send(json!({"op":"files","view":1,"action":"visible","visible":true}));
        loop {
            assert!(Instant::now() < end);
            let mut n = 0;
            let at = Instant::now();
            match shell.host.poll(&mut buffer, &mut n) {
                EMPTY => {
                    shell
                        .rx
                        .recv_timeout(end.saturating_duration_since(at))
                        .unwrap();
                    continue;
                }
                MORE => {
                    buffer.resize(n, 0);
                    continue;
                }
                OK => (),
                rc => panic!("{rc}"),
            }
            let event: Value = serde_json::from_slice(&buffer[..n]).unwrap();
            if event["event"] != "files" {
                continue;
            }
            let v = &event["value"];
            if v["kind"] == "end" {
                break;
            }
            if v["kind"] == "rows" {
                if let Some(batch) = v["block"]["insert"].as_array() {
                    first.get_or_insert(start.elapsed());
                    rows += batch.len();
                }
                longest = longest.max(at.elapsed());
            }
        }
        assert!(rows >= count);
        eprintln!(
            "{count} first {:?} all {:?} longest poll + decode {longest:?}",
            first.unwrap(),
            start.elapsed()
        );
        shell.finish();
    }
}

fn a_locked_record_store_leaves_time_for_shell_exit() {
    use moke_kernel::store::{StoreCall, StoreReply};
    let home = Home::new();
    let (tx, rx) = sync::sync_channel(1);
    let (entered, observed) = sync::sync_channel(1);
    let (release, wait) = sync::channel();
    let wait = Arc::new(Mutex::new(wait));
    let host = Host::with_store(Bell(tx), "en".into(), Some(home.0.clone()), move || {
        let wait = wait.clone();
        let entered = entered.clone();
        let mut store = crate::unix::storage::temporary();
        Some(Box::new(move |call, claim| {
            if matches!(call, StoreCall::Transfers { .. }) {
                let _ = entered.try_send(());
                let _ = wait.lock().unwrap().recv_timeout(WAIT);
                return StoreReply::Io;
            }
            store(call, claim)
        }))
    })
    .unwrap();
    host.appearance(true, false);
    let mut s = Shell {
        host,
        rx,
        events: VecDeque::new(),
        id: 0,
        view: 1,
        revision: 0,
        focus: None,
        screen: String::new(),
    };
    s.open(1, None);
    observed.recv_timeout(WAIT).unwrap();
    // A shell may terminate on hangup before a trap can write anything.
    // Probe its actual lifetime without delivering a signal.
    s.enter("echo $$ > shell-pid");
    s.echo(305);
    let pid: i32 = fs::read_to_string(home.0.join("shell-pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(pid > 1);
    // SAFETY: signal zero is a process existence check.
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    s.finish();
    let _ = release.send(());
    // SAFETY: only inspect the process started in the isolated profile.
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}

#[test]
#[ignore = "requires a throttled loopback SSH server with a writable big file"]
fn confirmed_save_as_cleans_up_or_publishes_without_losing_the_original() {
    for scenario in ["touch", "remove", "clear", "cancel", "restart"] {
        let home = Home::new();
        let dir = home.0.join("output");
        fs::create_dir(&dir).unwrap();
        let chosen = dir.join("chosen");
        fs::write(&chosen, b"previous").unwrap();
        let mut s = Shell::start(&home);
        s.ssh(1);
        s.show_panel();
        s.panel(json!({"action":"download","keys":["big"],"choose":true}));
        s.native("saveAs", json!({"status":"destination","path":chosen}));
        let running = s.wait(|v| {
            v["value"]["kind"] == "transfer"
                && v["value"]["state"] == "running"
                && v["value"]["done"].as_u64().is_some_and(|n| n > 0)
        });
        let task = running["value"]["task"].clone();
        let count = || fs::read_dir(&dir).unwrap().count();
        assert_eq!(count(), 2);
        match scenario {
            "touch" => {
                let old = fs::metadata(&chosen).unwrap().permissions().mode();
                fs::set_permissions(&chosen, fs::Permissions::from_mode(old ^ 0o100)).unwrap();
                let done = s.transfer(false);
                let path = PathBuf::from(done["path"].as_str().unwrap());
                assert_ne!(path, chosen);
                assert_eq!(path.parent().unwrap(), dir);
                assert_eq!(fs::read(&path).unwrap(), vec![b'x'; 8 * 1024 * 1024]);
                assert_eq!(count(), 2);
                s.wait(|v| v["value"]["reason"]["code"] == "files.savedBeside");
            }
            _ => {
                if scenario == "cancel" {
                    s.panel(json!({"action":"transfer","task":task,"operation":"cancel"}));
                } else {
                    let request =
                        s.panel(json!({"action":"prepareClose","exit":false}))["request"].clone();
                    s.panel(json!({"action":"confirmClose","request":request}));
                    s.panel(json!({"action":"reopen","request":request}));
                }
                let state = if scenario == "cancel" {
                    "cancelled"
                } else {
                    "failed"
                };
                let stopped =
                    s.wait(|v| v["value"]["task"] == task && v["value"]["state"] == state);
                if stopped["value"]["draining"] == true {
                    s.wait(|v| v["value"]["kind"] == "drained" && v["value"]["task"] == task);
                }
                if scenario == "cancel" {
                    assert_eq!(count(), 1);
                } else {
                    assert_eq!(count(), 2);
                }
                match scenario {
                    "restart" => {
                        s.enter("printf changed > big");
                        s.echo(818);
                        s.events.retain(|v| v["value"]["task"] != task);
                        s.panel(json!({"action":"transfer","task":task,"operation":"resume"}));
                        let failed = s.wait(|v| {
                            v["value"]["task"] == task && v["value"]["state"] == "failed"
                        });
                        if failed["value"]["draining"] == true {
                            s.wait(|v| {
                                v["value"]["kind"] == "drained" && v["value"]["task"] == task
                            });
                        }
                        s.panel(json!({"action":"transfer","task":task,"operation":"retry"}));
                        let q = s.event("ask");
                        assert_eq!(q["title"], "Download again?");
                        assert!(q["message"].as_str().unwrap().contains("replace “chosen”"));
                        assert_eq!(fs::read(&chosen).unwrap(), b"previous");
                        s.panel(json!({"action":"answer","request":q["request"],"choice":"restartDownload"}));
                        assert_eq!(s.transfer(false)["path"], chosen.to_str().unwrap());
                    }
                    "clear" => {
                        s.panel(json!({"action":"clearRecords"}));
                    }
                    "remove" => {
                        s.panel(json!({"action":"transfer","task":task,"operation":"remove"}));
                    }
                    _ => (),
                }
            }
        }
        // The hidden copy is cleared away without a word.
        let kept = |v: &Value| v["value"]["reason"]["code"] == "files.partialKept";
        assert!(!s.events.iter().any(kept), "{scenario}");
        s.finish();
        assert_eq!(
            count(),
            if scenario == "touch" { 2 } else { 1 },
            "{scenario}"
        );
        assert_eq!(
            fs::read(&chosen).unwrap(),
            if scenario == "restart" {
                &b"changed"[..]
            } else {
                &b"previous"[..]
            }
        );
    }
}

fn opening_a_panel_is_independent_of_surface_delivery() {
    use crate::{
        unix::host::{Profile, profile},
        window::{Open, Pane as Tab, Window as Saved},
    };
    for visible_first in [false, true] {
        let home = Home::new();
        let settings = home.0.join("settings");
        let saved = Saved::ordered(
            1,
            [(
                1,
                Tab {
                    open: Open::Shell(format!("unix:{}", profile::TEST_SHELL)),
                    title: String::new(),
                    dir: home.0.to_string_lossy().into_owned(),
                },
            )],
        );
        crate::unix::directory::Directory::open(&settings)
            .unwrap()
            .write("window.json", &saved.encode().unwrap())
            .unwrap();
        let (tx, rx) = sync::sync_channel(1);
        let host = Host::with_profile(
            Bell(tx),
            "en".into(),
            Some(home.0.clone()),
            Some(Profile {
                settings,
                crashes: home.0.join("crashes"),
                build: None,
            }),
            || Some(crate::unix::storage::temporary()),
        )
        .unwrap();
        host.appearance(true, false);
        let mut shell = Shell {
            host,
            rx,
            events: VecDeque::new(),
            id: 0,
            view: 1,
            revision: 0,
            focus: None,
            screen: String::new(),
        };
        shell.call(json!({"op":"restoreWindow"}));
        for view in [1, 2] {
            shell.view = view;
            if view == 2 {
                shell.call(json!({"op":"open","view":view}));
            }
            let reads = shell.disk().reads.load(Ordering::SeqCst);
            if !visible_first {
                shell.panel(json!({"action":"visible","visible":true}));
                shell.assert_panel_hidden(reads);
            }
            if view == 1 {
                shell.call(json!({"op":"restart","view":view}));
            }
            let session = shell.wait(|v| {
                v["event"] == "session" && v["view"] == view && v["value"]["stage"] == "ready"
            });
            shell.show(view, session["value"]["attempt"].as_u64().unwrap());
            if visible_first {
                shell.panel(json!({"action":"visible","visible":true}));
            }
            shell.listed();
            assert!(shell.disk().reads.load(Ordering::SeqCst) > reads);
            shell.panel(json!({"action":"visible","visible":false}));
            shell.events.retain(|v| v["event"] != "files");
        }
        shell.host.activity(0, 1, true);
        let before = shell.disk().reads.load(Ordering::SeqCst);
        shell.panel(json!({"action":"visible","visible":true}));
        shell.assert_panel_hidden(before);
        shell.host.activity(1, 2, false);
        shell.wait(|v| {
            v["event"] == "files"
                && v["view"] == 2
                && v["value"]["kind"] == "end"
                && v["value"]["revision"].as_u64().is_some_and(|r| r > 0)
        });
        // A restored panel can replay its cached end before the new read.
        let deadline = Instant::now() + WAIT;
        while shell.disk().reads.load(Ordering::SeqCst) == before {
            shell.read(deadline);
        }
        shell.finish();
    }
}

impl Shell {
    fn assert_panel_hidden(&mut self, reads: usize) {
        // This command is handled after visibility and its synchronization.
        let id = self.send(json!({"op":"files","view":self.view,"action":"show"}));
        assert_eq!(self.wait(|v| v["id"] == id)["code"], "files.stale");
        assert_eq!(self.disk().reads.load(Ordering::SeqCst), reads);
    }
}

#[test]
#[ignore = "requires a throttled loopback SSH server with a big fixture file"]
fn an_unfinished_download_goes_with_its_task_unless_somebody_changed_it() {
    // What happens to the file before the task goes, and whether it stays then.
    for (ends, named, change, stays) in [
        ("cancel", false, "", false),
        ("cancel", true, "", false),
        ("remove", false, "", false),
        ("remove", true, "", false),
        ("clear", false, "", false),
        ("reopen", false, "", false),
        ("remove", false, "written", true),
        ("clear", false, "written", true),
        ("reopen", false, "written", true),
        ("remove", false, "swapped", true),
        ("clear", false, "swapped", true),
        // It is somebody's own by then, and they know where.
        ("remove", false, "renamed", false),
    ] {
        let case = format!("{ends} {named} {change}");
        let home = Home::new();
        let other = home.0.join("other");
        fs::create_dir(&other).unwrap();
        let path = if named {
            other.join("chosen")
        } else {
            home.0.join("Downloads/big")
        };
        let mut s = Shell::persisted(&home);
        s.ssh(1);
        s.show_panel();
        s.panel(json!({"action":"download","keys":["big"],"choose":named}));
        if named {
            s.native("saveAs", json!({"status":"destination","path":path}));
        }
        let row = |v: &Value, state: &str| {
            v["event"] == "files"
                && v["value"]["kind"] == "transfer"
                && v["value"]["state"] == state
        };
        let begun =
            |v: &Value| row(v, "running") && v["value"]["done"].as_u64().is_some_and(|n| n > 0);
        let task = s.wait(begun)["value"]["task"].clone();
        let failed = |s: &mut Shell| {
            let last = s.wait(|v| row(v, "failed") && v["value"]["task"] == task);
            if last["value"]["draining"] == true {
                s.wait(|v| v["value"]["kind"] == "drained" && v["value"]["task"] == task);
            }
        };
        let transfer = |s: &mut Shell, operation: &str| {
            s.panel(json!({"action":"transfer","task":task,"operation":operation}));
        };
        if ends == "cancel" {
            // Once more from the start, as nothing is left to go on from.
            for again in [true, false] {
                assert!(path.exists(), "{case}");
                transfer(&mut s, "cancel");
                // Shown once more when its file is gone, without any progress.
                s.wait(|v| {
                    row(v, "cancelled")
                        && v["value"]["draining"] == false
                        && v["value"]["done"] == 0
                });
                assert!(!path.exists(), "{case}");
                if again {
                    s.events.retain(|v| v["value"]["task"] != task);
                    transfer(&mut s, "retry");
                    let first = s.wait(|v| row(v, "running"));
                    assert_eq!(first["value"]["done"], 0, "{case}");
                    s.wait(begun);
                }
            }
        } else {
            let request = s.panel(json!({"action":"prepareClose","exit":false}))["request"].clone();
            s.panel(json!({"action":"confirmClose","request":request}));
            s.panel(json!({"action":"reopen","request":request}));
            failed(&mut s);
            // It can still be resumed.
            assert!(fs::metadata(&path).unwrap().len() > 0, "{case}");
            if ends == "reopen" {
                s.finish();
                s = Shell::persisted(&home);
                s.open(1, None);
                s.show_panel();
                failed(&mut s);
            }
            let moved = other.join("moved");
            match change {
                "written" => {
                    use std::io::Write;
                    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
                    file.write_all(b"mine").unwrap();
                }
                "swapped" => {
                    fs::rename(&path, &moved).unwrap();
                    fs::write(&path, b"mine").unwrap();
                }
                "renamed" => fs::rename(&path, &moved).unwrap(),
                _ => (),
            }
            s.events.clear();
            if ends == "clear" {
                s.panel(json!({"action":"clearRecords"}));
            } else {
                transfer(&mut s, "remove");
            }
            s.wait(|v| v["value"]["kind"] == "removeTransfer" && v["value"]["task"] == task);
            assert_eq!(moved.exists(), ["swapped", "renamed"].contains(&change));
        }
        let notice = |v: &Value| v["value"]["reason"]["code"] == "files.partialKept";
        if stays {
            let said = s.wait(notice);
            let text = said["value"]["reason"]["text"].as_str().unwrap();
            assert!(text.contains(path.to_str().unwrap()), "{case}: {text}");
            assert!(fs::read(&path).unwrap().ends_with(b"mine"), "{case}");
        }
        assert_eq!(path.exists(), stays, "{case}");
        s.panel(json!({"action":"refresh"}));
        assert!(!s.events.iter().any(notice), "{case}");
        s.finish();
        assert_eq!(path.exists(), stays, "{case}");
    }
}

#[test]
#[ignore = "requires an isolated loopback SSH server"]
fn folder_upload_merge_and_numbered_download() {
    let home = Home::new();
    let mut shell = Shell::persisted(&home);
    shell.ssh(1);
    shell.show_panel();
    let name = crate::new_id().unwrap();
    let path = home.0.join(&name);
    fs::create_dir_all(path.join("empty")).unwrap();
    fs::create_dir(path.join("bin")).unwrap();
    let script = path.join("bin/go");
    fs::write(&script, b"first").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o751)).unwrap();
    fs::write(path.join(".hidden"), b"keep").unwrap();
    symlink("bin", path.join("link")).unwrap();
    let upload = |shell: &mut Shell| {
        shell.panel(json!({"action":"import","folders":true}));
        shell.native("chooseFolders", json!({"status":"sources","paths":[path]}));
    };
    upload(&mut shell);
    let first = shell.transfer(true);
    assert_eq!(first["name"], name);
    assert!(
        first["detail"].as_str().unwrap().contains("skipped"),
        "{first}"
    );
    shell.panel(json!({"action":"transfer","operation":"issues","task":first["task"]}));
    let details = shell.event("transferIssues");
    assert!(details["text"].as_str().unwrap().contains("link"));
    shell.refresh();
    fs::write(&script, b"second").unwrap();
    fs::remove_file(path.join(".hidden")).unwrap();
    upload(&mut shell);
    let q = shell.event("ask");
    shell.panel(json!({"action":"answer","choice":"overwrite","request":q["request"]}));
    shell.transfer(true);
    shell.refresh();
    let dest = home.0.join("chosen");
    fs::create_dir_all(dest.join(&name)).unwrap();
    shell.panel(json!({"action":"download","keys":[name],"choose":true}));
    shell.native(
        "chooseDirectory",
        json!({"status":"destination","path":dest}),
    );
    let row = shell.transfer(false);
    let copy = dest.join(format!("{name}-1"));
    assert_eq!(row["path"], copy.to_str().unwrap());
    assert!(copy.join("empty").is_dir());
    assert_eq!(fs::read(copy.join("bin/go")).unwrap(), b"second");
    assert_ne!(
        fs::metadata(copy.join("bin/go"))
            .unwrap()
            .permissions()
            .mode()
            & 0o100,
        0
    );
    assert_eq!(fs::read(copy.join(".hidden")).unwrap(), b"keep");
    assert!(copy.join("link").symlink_metadata().is_err());
    assert!(!home.0.join("profile/folder-transfers.bin").exists());
    shell.finish();
}

#[test]
#[ignore = "requires a throttled loopback SSH server with a nested eight MiB file"]
fn folder_checkpoints_survive_exit_and_resume_only_the_same_directory() {
    let home = Home::new();
    let mut shell = Shell::persisted(&home);
    let card = shell.ssh(1);
    shell.show_panel();
    shell.download("resume");
    let started = shell.wait(|e| {
        e["value"]["kind"] == "transfer"
            && e["value"]["name"] == "resume"
            && e["value"]["done"].as_u64().is_some_and(|v| v > 1024)
    });
    let task = started["value"]["task"].clone();
    let prepared = shell.panel(json!({"action":"prepareClose","views":[1],"exit":true}));
    assert_eq!(prepared["count"], 1);
    let request = prepared["request"].clone();
    let mut status = shell.panel(json!({"action":"confirmClose","request":request}));
    let end = Instant::now() + WAIT;
    while status["waiting"] == true {
        assert!(Instant::now() < end);
        status = shell.panel(json!({"action":"closeState","request":request}));
    }
    assert_eq!(status["ready"], true, "{status}");
    shell.finish();
    let folder = home.0.join("Downloads/resume");
    let path = folder.join("big");
    let received = fs::metadata(&path).unwrap().len();
    assert!((1..8 * 1024 * 1024).contains(&received));
    assert_ne!(fs::metadata(&path).unwrap().permissions().mode() & 0o200, 0);
    let journal = home.0.join("profile/folder-transfers.bin");
    assert!(journal.exists());
    let mut again = Shell::persisted(&home);
    again.open(1, Some(card));
    again.show_panel();
    again.wait(|e| e["value"]["task"] == task && e["value"]["state"] == "failed");
    again.events.retain(|e| e["value"]["task"] != task);
    again.panel(json!({"action":"transfer","task":task,"operation":"resume"}));
    again.wait(|e| e["value"]["task"] == task && e["value"]["state"] == "running");
    let complete = again.wait(|e| {
        e["value"]["task"] == task
            && matches!(e["value"]["state"].as_str(), Some("failed" | "done"))
    });
    assert_eq!(complete["value"]["state"], "done", "{complete}");
    assert_eq!(fs::read(&path).unwrap(), vec![b'x'; 8 * 1024 * 1024]);
    let variants = |name: &str| {
        let mut outputs = vec![fs::read(folder.join(name)).unwrap()];
        let lower = folder.join(name.to_lowercase());
        let numbered = folder.join(format!("{}-1", name.to_lowercase()));
        outputs.push(fs::read(if numbered.exists() { numbered } else { lower }).unwrap());
        outputs.sort();
        assert_eq!(outputs, [b"a".to_vec(), b"b".to_vec()]);
    };
    variants("Twin");
    let right = if folder.join("foo-1").exists() {
        "foo-1"
    } else {
        "foo"
    };
    assert_eq!(fs::read(folder.join("Foo/same")).unwrap(), b"a");
    assert_eq!(fs::read(folder.join(right).join("same")).unwrap(), b"b");
    assert!(!journal.exists());
    again.finish();
}

#[test]
#[ignore = "requires a throttled loopback SSH server with a nested eight MiB file"]
fn stopping_a_folder_removes_its_partial_file_but_never_the_destination_tree() {
    let home = Home::new();
    let mut shell = Shell::persisted(&home);
    shell.ssh(1);
    shell.show_panel();
    shell.download("resume");
    let active = shell.wait(|e| {
        e["value"]["kind"] == "transfer"
            && e["value"]["name"] == "resume"
            && e["value"]["done"].as_u64().is_some_and(|n| n > 0)
    });
    let task = active["value"]["task"].clone();
    let folder = home.0.join("Downloads/resume");
    let file = folder.join("big");
    assert!(file.exists());
    fs::write(folder.join("other"), b"user").unwrap();
    shell.panel(json!({"action":"transfer","operation":"cancel","task":task}));
    shell.wait(|e| e["value"]["task"] == task && e["value"]["state"] == "cancelled");
    assert_eq!(fs::read(folder.join("other")).unwrap(), b"user");
    assert!(!file.exists());
    assert!(!home.0.join("profile/folder-transfers.bin").exists());
    shell.panel(json!({"action":"transfer","operation":"remove","task":task}));
    shell.wait(|e| e["value"]["kind"] == "removeTransfer" && e["value"]["task"] == task);
    shell.finish();
}

#[test]
#[ignore = "requires a disposable SSH server with sample directories and symbolic links"]
fn selecting_folders_and_files_uses_a_single_parent_without_following_links() {
    let home = Home::new();
    let profile = home.0.join("profile");
    fs::DirBuilder::new().mode(0o700).create(&profile).unwrap();
    let bad = profile.join("folder-transfers.bin");
    fs::write(&bad, b"corrupt").unwrap();
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o600)).unwrap();
    let mut shell = Shell::persisted(&home);
    shell.ssh(1);
    shell.show_panel();
    shell.wait(|e| e["value"]["reason"]["code"] == "files.recordsDiscarded");
    assert_eq!(
        fs::read(profile.join("folder-transfers.bin.old")).unwrap(),
        b"corrupt"
    );
    let chosen = home.0.join("destination");
    fs::create_dir(&chosen).unwrap();
    fs::write(chosen.join("plain"), "mine").unwrap();
    shell.panel(json!({"action":"download","keys":["tree","plain","empty"],"choose":true}));
    shell.native(
        "chooseDirectory",
        json!({"status":"destination","path":chosen}),
    );
    let mut finished = std::collections::HashSet::new();
    while finished.len() < 3 {
        let row = shell.transfer(false);
        finished.insert(row["task"].as_str().unwrap().to_owned());
        if row["name"] == "tree" {
            shell.panel(json!({"action":"transfer","task":row["task"],"operation":"issues"}));
            let text = shell.event("transferIssues");
            assert!(text["text"].as_str().unwrap().contains("link"), "{text}");
        }
    }
    assert_eq!(fs::read(chosen.join("plain")).unwrap(), b"mine");
    assert_eq!(fs::read(chosen.join("plain-1")).unwrap(), b"remote");
    assert!(chosen.join("empty").is_dir());
    assert_eq!(fs::read(chosen.join("tree/.dot")).unwrap(), b"hidden");
    assert!(chosen.join("tree/link").symlink_metadata().is_err());
    assert!(chosen.join("tree/pipe").symlink_metadata().is_err());
    assert!(!home.0.join("profile/folder-transfers.bin").exists());
    shell.finish();
}

#[test]
#[ignore = "requires a throttled loopback SSH server with an existing merged/sub directory"]
fn a_read_only_upload_resumes_with_one_merge_decision() {
    let home = Home::new();
    let tree = home.0.join("merged");
    fs::create_dir_all(tree.join("sub")).unwrap();
    for item in ["one", "two"] {
        fs::write(tree.join("sub").join(item), b"second").unwrap();
    }
    fs::write(tree.join("pack"), vec![b'x'; 8 * 1024 * 1024]).unwrap();
    fs::set_permissions(tree.join("pack"), fs::Permissions::from_mode(0o444)).unwrap();
    let mut shell = Shell::persisted(&home);
    shell.ssh(1);
    shell.show_panel();
    shell.panel(json!({"action":"import","folders":true}));
    shell.native("chooseFolders", json!({"status":"sources","paths":[tree]}));
    let ask = shell.event("ask");
    shell.panel(json!({"action":"answer","request":ask["request"],"choice":"overwrite"}));
    let started = shell.wait(|e| {
        e["value"]["kind"] == "transfer" && e["value"]["done"].as_u64().is_some_and(|n| n > 0)
    });
    let task = started["value"]["task"].clone();
    let prepared = shell.panel(json!({"action":"prepareClose","views":[1],"exit":false}));
    let request = prepared["request"].clone();
    let mut state = shell.panel(json!({"action":"confirmClose","request":request}));
    let end = Instant::now() + WAIT;
    while state["waiting"] == true {
        assert!(Instant::now() < end);
        state = shell.panel(json!({"action":"closeState","request":request}));
    }
    assert_eq!(state["ready"], true);
    shell.panel(json!({"action":"reopen","request":request}));
    shell.wait(|e| e["value"]["task"] == task && e["value"]["state"] == "failed");
    shell.panel(json!({"action":"transfer","operation":"resume","task":task}));
    shell.wait(|e| e["value"]["task"] == task && e["value"]["state"] == "running");
    let result = shell.wait(|e| {
        e["value"]["kind"] == "ask"
            || e["value"]["task"] == task
                && matches!(e["value"]["state"].as_str(), Some("failed" | "done"))
    });
    assert_eq!(result["value"]["state"], "done", "{result}");
    assert!(
        result["value"]["done"]
            .as_u64()
            .is_some_and(|n| n >= 8 * 1024 * 1024)
    );
    shell.finish();
}

#[test]
#[ignore = "requires a disposable low-space volume and a loopback server with two eight MiB files"]
fn a_full_volume_stops_the_directory_after_the_first_failure() {
    let home = Home::new();
    let volume = PathBuf::from(std::env::var_os("MOKE_TEST_SMALL_VOLUME").unwrap());
    assert!(volume.is_absolute());
    let target = volume.join(crate::new_id().unwrap());
    fs::create_dir(&target).unwrap();
    let mut shell = Shell::persisted(&home);
    shell.ssh(1);
    shell.show_panel();
    shell.panel(json!({"action":"download","keys":["full"],"choose":true}));
    shell.native(
        "chooseDirectory",
        json!({"status":"destination","path":target}),
    );
    let row = shell.wait(|e| e["value"]["kind"] == "transfer" && e["value"]["state"] == "failed");
    assert_eq!(row["value"]["error"]["code"], "files.full", "{row}");
    assert_eq!(row["value"]["resume"], true);
    assert!(!target.join("full/second").exists());
    let task = row["value"]["task"].clone();
    shell.panel(json!({"action":"transfer","operation":"remove","task":task}));
    shell.wait(|e| e["value"]["kind"] == "removeTransfer" && e["value"]["task"] == task);
    assert!(!target.join("full/first").exists());
    shell.finish();
    fs::remove_dir(target.join("full")).unwrap();
    fs::remove_dir(target).unwrap();
}

#[test]
fn local_ssh_stays_in_the_host_row_and_never_reads_a_local_folder() {
    let home = Home::new();
    fs::create_dir_all(home.0.join(".ssh")).unwrap();
    let config = home.0.join(".ssh/config");
    // A symlink to the user's main file must not become a -F override.
    fs::write(home.0.join("shared-config"), "Include hosts\n").unwrap();
    symlink("../shared-config", &config).unwrap();
    fs::write(
        home.0.join(".ssh/hosts"),
        "Host fixture\n  ProxyCommand unused\n",
    )
    .unwrap();
    let mut shell = Shell::start(&home);
    let missing = shell.call(json!({"op":"hosts"}));
    assert!(
        missing["config"][0]["localSshNotice"]
            .as_str()
            .unwrap()
            .contains("ProxyCommand")
    );
    assert!(missing["config"][0]["localSsh"].is_null());

    fs::create_dir(home.0.join("bin")).unwrap();
    let ssh = home.0.join("bin/ssh");
    fs::write(
        &ssh,
        r#"#!/bin/sh
test "$SHELL" = /bin/sh || exit 1
printf 'client-args %s <%s> <%s>\n' "$#" "$1" "$2"
read -r line
printf 'client-exit %s\n' "$line"
"#,
    )
    .unwrap();
    fs::set_permissions(ssh, fs::Permissions::from_mode(0o700)).unwrap();
    let list = shell.call(json!({"op":"hosts"}));
    let host = &list["config"][0];
    assert_eq!(host["localSsh"], true, "{list}");
    assert_eq!(list["menu"][0]["sshConfig"], "fixture");
    let reference = json!({"source":"config","id":host["id"],"revision":host["revision"],
        "name":"wrong","file":"wrong","reason":"wrong"});
    shell.call(json!({"op":"open","view":1,"host":reference}));
    let ready = shell.wait(|v| v["event"] == "session" && v["value"]["stage"] == "ready");
    let row = &ready["value"];
    assert_eq!(row["source"], "config");
    assert_eq!(row["localSsh"], true);
    assert_eq!(row["name"], "fixture");
    assert_eq!(row["title"], "fixture");
    shell.show(1, row["attempt"].as_u64().unwrap());
    let end = Instant::now() + WAIT;
    while !shell.screen.contains("client-args") {
        shell.read(end);
    }
    assert!(
        shell.screen.contains("client-args 2 <--> <fixture>"),
        "{}",
        shell.screen
    );
    assert!(shell.screen.contains("ProxyCommand"), "{}", shell.screen);
    if panel::enabled() {
        shell.panel(json!({"action":"visible","visible":true}));
        let location = shell.event("location");
        assert_eq!(location["source"], "localSsh");
        assert!(!location["writable"].as_bool().unwrap());
        assert_eq!(shell.event("status")["reason"]["code"], "files.localSsh");
        assert_eq!(shell.disk().reads.load(Ordering::SeqCst), 0);
    }
    shell.enter("done");
    let ended = shell.wait(|v| v["event"] == "session" && v["value"]["stage"] == "disconnected");
    assert_eq!(ended["value"]["phase"], "ended");
    shell.call(json!({"op":"restart","view":1}));
    let again = shell.wait(|v| {
        v["event"] == "session"
            && v["value"]["stage"] == "ready"
            && v["value"]["attempt"] != row["attempt"]
    });
    assert_eq!(again["value"]["host"]["id"], host["id"]);
    shell.finish();
}
