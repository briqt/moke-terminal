// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exercise the same bridge and event stream as the native window. All data
//! and processes belong to a separate debug profile.
use crate::{Host, Look, Message, OK, Route, Size, Surface, Wake, tests::drain};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

struct Client {
    host: Host,
    id: u64,
    pending: Vec<Value>,
}
impl Client {
    fn wait(&mut self, matches: impl Fn(&Value) -> bool) -> Value {
        let until = Instant::now() + Duration::from_secs(12);
        loop {
            self.pending.extend(
                drain(&self.host.shared.events)
                    .into_iter()
                    .filter(|v| v["event"] == "files" || v.get("id").is_some()),
            );
            if let Some(i) = self.pending.iter().position(&matches) {
                return self.pending.remove(i);
            }
            assert!(
                Instant::now() < until,
                "no matching event in {:?}",
                self.pending
            );
            std::thread::yield_now()
        }
    }
    fn send(&mut self, v: Value) -> Value {
        self.id += 1;
        let id = self.id;
        assert_eq!(self.host.command(id, v.to_string().as_bytes()), OK);
        self.wait(|v| v["id"] == id)
    }
    fn call(&mut self, v: Value) -> Value {
        let result = self.send(v);
        assert_eq!(result["status"], "ok", "{result}");
        result["data"].clone()
    }
    fn files(&mut self, mut args: Value) {
        args["op"] = "files".into();
        args["view"] = 1.into();
        self.call(args);
    }
    fn event(&mut self, kind: &str) -> Value {
        self.wait(|e| e["view"] == 1 && e["value"]["kind"] == kind)["value"].clone()
    }
    fn list(&mut self, folder: &Path) -> u64 {
        let location = self.wait(|e| {
            e["view"] == 1
                && e["value"]["kind"] == "location"
                && e["value"]["location"]["path"] == folder.to_str().unwrap()
        });
        let revision = location["value"]["revision"].as_u64().unwrap();
        self.wait(|e| {
            e["view"] == 1 && e["value"]["kind"] == "end" && e["value"]["revision"] == revision
        });
        revision
    }
    fn start(folder: &Path) -> Self {
        let host = Host::start(Wake(0)).unwrap();
        assert_eq!(host.post(Message::Appearance(Look::Dark)), OK);
        let mut c = Self {
            host,
            id: 0,
            pending: vec![],
        };
        assert_eq!(c.call(json!({"op":"info"}))["files"], true);
        c.call(json!({"op":"settings","language":"en"}));
        c.call(json!({"op":"shells","refresh":true}));
        c.call(json!({"op":"open","view":1,"shell":"cmd","directory":folder}));
        let surface = Surface::new(11);
        assert_eq!(
            c.host.post(Message::Surface {
                view: 1,
                window: 1,
                surface
            }),
            OK
        );
        let size = Size {
            width: 640,
            height: 400,
            dpi: 96,
            ..Default::default()
        };
        let post = |host: &Host, action: Message| {
            let route = Route {
                view: 1,
                binding: 11,
                destination: None,
            };
            assert_eq!(host.post(Message::To(route, Box::new(action))), OK);
        };
        // Selection can precede the first nonempty layout. Remember the
        // panel request, but never accept row actions on an invisible pane.
        post(&c.host, Message::Current(Default::default()));
        c.files(json!({"action":"visible","visible":true}));
        let hidden = c.send(json!({"op":"files","view":1,"action":"show"}));
        assert_eq!(hidden["code"], "files.stale");
        assert!(c.pending.iter().all(|e| e["value"]["kind"] != "rows"));
        post(&c.host, Message::Size(size, 11));
        post(&c.host, Message::Focus(Some(Default::default())));
        c
    }
    fn finish(mut self) {
        assert_eq!(self.host.shutdown(), OK);
        let until = Instant::now() + Duration::from_secs(8);
        while !self.host.shared.events.drained() {
            assert!(Instant::now() < until);
            drain(&self.host.shared.events);
            std::thread::yield_now();
        }
        self.host.worker.take().unwrap().join().unwrap();
    }
}

#[test]
#[ignore = "requires an isolated MOKE_TEST_HOME and staged console runtime"]
fn file_commands_keep_the_selected_object_and_the_original_pane() {
    let home = crate::preferences::test_home()
        .filter(|p| p.is_absolute())
        .unwrap();
    if !moke_desktop::file_panel::enabled() {
        // Switches are process-wide. Exercise the off and on paths in
        // separate processes without changing the runner's environment.
        let mut host = Host::start(Wake(0)).unwrap();
        assert_eq!(
            host.command(
                1,
                br#"{"op":"files","view":1,"action":"visible","visible":true}"#
            ),
            crate::INVALID
        );
        assert!(host.shared.files.get().is_none());
        Client {
            host,
            id: 0,
            pending: vec![],
        }
        .finish();
        let case = concat!(
            module_path!(),
            "::file_commands_keep_the_selected_object_and_the_original_pane"
        );
        let (_, name) = case.split_once("::").unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", name, "--nocapture"])
            .env("MOKE_FILES", "1")
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(80);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success() && home.join("verified").is_file());
                return;
            }
            if Instant::now() >= end {
                let _ = child.kill();
                let _ = child.wait();
                panic!("panel test did not finish")
            }
            std::thread::park_timeout(Duration::from_millis(20));
        }
    }
    for case in ["unchanged", "replaced", "stopped"] {
        let dir = home.join(case);
        fs::create_dir(&dir).unwrap();
        let path = dir.join("output.log");
        fs::write(&path, b"first").unwrap();
        fs::write(dir.join("other"), b"other").unwrap();
        let mut c = Client::start(&dir);
        let revision = c.list(&dir);
        fs::write(&path, b"first and last").unwrap();
        c.files(json!({"action":"preview","key":"output.log","revision":revision}));
        let event = c.wait(|e| e["view"] == 1 && e["value"]["content"].is_u64());
        let id = event["value"]["content"].as_u64().unwrap();
        let data = c.host.shared.files.get().unwrap();
        assert_eq!(&*data.content(1, id, false).unwrap().0, b"first and last");
        assert!(data.content(2, id, false).is_none());
        c.files(json!({"action":"back"}));
        assert!(
            c.host
                .shared
                .files
                .get()
                .unwrap()
                .content(1, id, false)
                .is_none()
        );
        c.files(json!({"action":"delete","keys":["output.log","other"],"revision":revision}));
        let native = c.event("native");
        assert_eq!(native["operation"], "trash");
        let request = native["request"].clone();
        let bad=c.send(json!({"op":"files","view":2,"action":"nativeReply","request":request,"result":{"status":"moved"}}));
        assert_eq!(bad["status"], "error");
        let reply = |id: &Value, status: &str| json!({"action":"nativeReply","request":id,"result":{"status":status}});
        match case {
            "stopped" => {
                let progress = c.event("progress");
                c.files(json!({"action":"stop","request":progress["request"]}));
                assert_eq!(c.event("cancelNative")["request"], request);
                fs::rename(&path, dir.join("moved")).unwrap();
                c.files(reply(&request, "moved"));
                let result = c.event("result");
                assert_eq!(result["stopped"], true);
                assert_eq!(result["recycled"], 1);
            }
            "replaced" => {
                c.files(reply(&request, "unavailable"));
                let other = c.event("native");
                c.files(reply(&other["request"], "unavailable"));
                let ask = c.event("ask");
                fs::rename(&path, dir.join("before")).unwrap();
                fs::write(&path, b"replacement").unwrap();
                c.files(json!({"action":"answer","request":ask["request"],"choice":"delete"}));
                assert_eq!(c.event("result")["removed"], 0);
                assert_eq!(fs::read(&path).unwrap(), b"replacement");
            }
            _ => {
                c.files(reply(&request, "moved"));
                assert_eq!(c.event("result")["recycled"], 0);
                assert_eq!(fs::read(&path).unwrap(), b"first and last");
            }
        }
        assert_eq!(fs::read(dir.join("other")).unwrap(), b"other");
        c.files(json!({"action":"visible","visible":false}));
        c.finish();
    }
    fs::write(home.join("verified"), []).unwrap();
}
