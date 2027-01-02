// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Wire protocol shared by the native desktop hosts.
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// A synchronous JSON query without a window or a host. The caller
/// supplies the input and output buffers for the duration of this call.
///
/// # Safety
/// Input must be readable for len bytes. Output and size must be
/// writable, disjoint and live until this call returns.
pub unsafe fn json_answer(
    question: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
    size: *mut usize,
    answer: impl FnOnce(&serde_json::Value) -> Option<serde_json::Value>,
) -> i32 {
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        ptr, slice,
    };
    catch_unwind(AssertUnwindSafe(|| {
        if question.is_null()
            || size.is_null()
            || len > isize::MAX as usize
            || capacity > isize::MAX as usize
            || (out.is_null() && capacity != 0)
        {
            return INVALID;
        }
        let question = unsafe { slice::from_raw_parts(question, len) };
        let Some(answer) = serde_json::from_slice(question)
            .ok()
            .and_then(|question| answer(&question))
        else {
            return INVALID;
        };
        let answer = answer.to_string();
        unsafe { *size = answer.len() };
        if answer.len() > capacity {
            return MORE;
        }
        unsafe { ptr::copy_nonoverlapping(answer.as_ptr(), out, answer.len()) };
        OK
    }))
    .unwrap_or(PANIC)
}

pub use moke_app::workspace::PREVIEW;
/// Maximum serialized command size, checked before parsing or dispatch.
pub const COMMAND_LIMIT: usize = 1 << 20;
pub const OK: i32 = 0;
pub const EMPTY: i32 = 1;
pub const MORE: i32 = 2;
pub const PASS: i32 = 3;
pub const VERSION: i32 = -1;
pub const INVALID: i32 = -2;
pub const CLOSED: i32 = -3;
pub const BUSY: i32 = -4;
pub const PANIC: i32 = -5;
pub const FAILED: i32 = -6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Destination {
    pub view: u64,
    pub attempt: u64,
    pub sample: u64,
    pub question: u64,
    pub allowed: bool,
}
impl Destination {
    pub fn permits_paste(self, args: &serde_json::Value) -> bool {
        self.allowed
            && args["attempt"] == self.attempt
            && args["question"] == self.question
            && args
                .get("paneSample")
                .map_or(self.sample == 0, |n| *n == self.sample)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Info,
    Settings,
    Set,
    Shells,
    Hosts,
    SaveHost,
    DeleteHost,
    DuplicateHost,
    Answer,
    RemoteCloseCheck,
    RemoteCreate,
    RemoteRename,
    RemoteRefresh,
    RemoteShell,
    RemoteSelect,
    Foreground,
    Undo,
    Rename,
    Restart,
    SelectAll,
    Open,
    Close,
    Copy,
    Paste,
    PasteDecision,
    Upload,
    #[cfg(debug_assertions)]
    ResetDevice,
    #[cfg(debug_assertions)]
    FailDevice,
    #[cfg(debug_assertions)]
    Panic,
    Find,
    FindStep,
    FindClose,
    Keys,
    SaveKey,
    ClearFingerprint,
    CrashNotice,
    Crashes,
    DeleteCrash,
    CopyPublicKey,
    DeleteKey,
    RestoreWindow,
    DropFiles,
    TransportEvent,
    TelnetCoding,
    ControlLogin,
    NetworkOpen,
    NetworkClose,
    NetworkStatus,
    NetworkList,
    NetworkSave,
    NetworkDelete,
    NetworkLogout,
    NetworkDevices,
    NetworkWatch,
    NetworkLoginUrl,
    NetworkCancel,
    Link,
    CopyLink,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    CopyDone,
    ImportPreview,
    Import,
    UseKey,
    Layout,
    Files,
    Backup,
}
/// Secret fields never enter the general JSON tree or a UI completion.
pub struct Request {
    pub op: Op,
    pub view: u64,
    pub args: Value,
    pub backup: Option<crate::remote::CommandSecrets>,
    pub prompt: Option<crate::remote::Prompt>,
    pub password: Option<crate::remote::InputText>,
    pub network_password: Option<crate::remote::InputText>,
    pub key: Option<Box<crate::remote::KeyInput>>,
}
impl Request {
    pub fn parse(data: &[u8]) -> Option<Self> {
        use crate::remote::{KeyInput, Prompt, split_secrets};
        let (header, mut secrets) = split_secrets(data)?;
        let (op, view, mut args) = Op::parse(&header)?;
        let backup = if op == Op::Backup {
            let action = args["action"].as_str()?;
            if secrets.pem.is_some()
                || args.get("value").is_some()
                || (secrets.password.is_some() && action != "configure")
                || (secrets.passphrase.is_some()
                    && !matches!(action, "configure" | "export" | "unlock"))
            {
                return None;
            }
            Some(std::mem::take(&mut secrets))
        } else {
            None
        };
        let key = if op == Op::SaveKey {
            Some(Box::new(KeyInput::from_command(
                args.take(),
                secrets.passphrase,
                secrets.pem,
            )))
        } else if secrets.passphrase.is_some() || secrets.pem.is_some() {
            return None;
        } else {
            None
        };
        let network_password = if op == Op::NetworkSave {
            secrets.password.take()
        } else {
            None
        };
        let password = if op == Op::SaveHost && args.get("password").is_some() {
            args.as_object_mut()?.remove("password");
            secrets.password.take()
        } else {
            None
        };
        let prompt = match (op, secrets.password, args.get("accept")) {
            (Op::Answer, Some(password), None) => Some(Prompt::entered(password, &args)),
            (Op::Answer, None, Some(Value::Bool(accept))) => Some(Prompt::Trust(*accept)),
            (Op::Answer, ..) | (_, Some(_), _) => return None,
            _ => None,
        };
        Some(Self {
            op,
            view,
            args,
            backup,
            prompt,
            password,
            network_password,
            key,
        })
    }
}

impl Op {
    pub fn is_preference_write(self) -> bool {
        matches!(self, Self::Set | Self::DeleteCrash)
    }

    pub fn parse(json: &[u8]) -> Option<(Self, u64, Value)> {
        let v: Value = serde_json::from_slice(json).ok()?;
        let view = match v.get("view") {
            Some(n) => n
                .as_u64()
                .filter(|&id| moke_app::workspace::valid_view(id))?,
            None => 0,
        };
        let op = match v.get("op")?.as_str()? {
            "backup" if view == 0 && v["action"].is_string() => Self::Backup,
            "info" if view == 0 => Self::Info,
            "restoreWindow" if view == 0 => Self::RestoreWindow,
            "networkOpen" if view == 0 => Self::NetworkOpen,
            "networkClose" if view == 0 => Self::NetworkClose,
            "networkStatus" if view == 0 => Self::NetworkStatus,
            "networkList" if view == 0 => Self::NetworkList,
            "networkSave" if view == 0 => Self::NetworkSave,
            "networkDelete" if view == 0 => Self::NetworkDelete,
            "networkLogout" if view == 0 => Self::NetworkLogout,
            "networkDevices" if view == 0 => Self::NetworkDevices,
            "networkWatch" if view == 0 && v["on"].is_boolean() => Self::NetworkWatch,
            "networkLoginUrl" if view == 0 && v["attempt"].is_u64() => Self::NetworkLoginUrl,
            "networkCancel" if view == 0 && v["attempt"].is_u64() => Self::NetworkCancel,
            "settings" if view == 0 => Self::Settings,
            "set" if view == 0 && v["patch"].is_object() => Self::Set,
            "shells" if view == 0 => Self::Shells,
            "keys" if view == 0 => Self::Keys,
            "importPreview" if view == 0 => Self::ImportPreview,
            "import" if view == 0 => Self::Import,
            "useKey" if view == 0 => Self::UseKey,
            "saveKey" if view == 0 => Self::SaveKey,
            "copyPublicKey" if view == 0 && v["window"].as_u64().is_some_and(|h| h != 0) => {
                Self::CopyPublicKey
            }
            "deleteKey" if view == 0 => Self::DeleteKey,
            "transportEvent"
                if view == 0 && matches!(v["kind"].as_str(), Some("path" | "resume")) =>
            {
                Self::TransportEvent
            }
            "controlLogin" if view != 0 && v["attempt"].is_u64() => Self::ControlLogin,
            "telnetCoding" if view != 0 && v["attempt"].is_u64() => Self::TelnetCoding,
            "hosts" if view == 0 => Self::Hosts,
            "crashNotice" if view == 0 => Self::CrashNotice,
            "crashes" if view == 0 => Self::Crashes,
            "deleteCrash" if view == 0 && v["reportId"].is_string() => Self::DeleteCrash,
            "saveHost" if view == 0 => Self::SaveHost,
            "deleteHost" if view == 0 => Self::DeleteHost,
            "duplicateHost" if view == 0 => Self::DuplicateHost,
            "answer" if view > 0 && v["ask"].is_u64() && v["attempt"].is_u64() => Self::Answer,
            "foreground" => Self::Foreground,
            "layout" => Self::Layout,
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            "files" if view != 0 && crate::file_panel::enabled() => Self::Files,
            _ if view == 0 => return None,
            "clearFingerprint"
                if v["attempt"].is_u64() && v["jump"].is_boolean() && v["saved"].is_string() =>
            {
                Self::ClearFingerprint
            }
            "remoteCreate"
                if v["name"].is_string()
                    && v["sourceView"].is_u64()
                    && v["attempt"].is_u64()
                    && v["generation"].is_u64() =>
            {
                Self::RemoteCreate
            }
            "remoteRename"
                if v["name"].is_string()
                    && v["token"].is_string()
                    && v["attempt"].is_u64()
                    && v["generation"].is_u64() =>
            {
                Self::RemoteRename
            }
            "remoteCloseCheck" if v["attempt"].is_u64() => Self::RemoteCloseCheck,
            "remoteRefresh" if v["attempt"].is_u64() => Self::RemoteRefresh,
            "remoteSelect"
                if v["sourceView"].is_u64()
                    && v["attempt"].is_u64()
                    && v["generation"].is_u64()
                    && v["token"].is_string() =>
            {
                Self::RemoteSelect
            }
            "remoteShell" if v["attempt"].is_u64() && v["generation"].is_u64() => Self::RemoteShell,
            "restart" => Self::Restart,
            "rename" if v["title"].is_string() => Self::Rename,
            "undo" => Self::Undo,
            "selectAll" => Self::SelectAll,
            "open"
                if v.get("host").is_some()
                    && (!v["host"].is_object()
                        || ["shell", "directory", "clean", "duplicate"]
                            .iter()
                            .any(|k| v.get(*k).is_some())) =>
            {
                return None;
            }
            "open" => Self::Open,
            "close" => Self::Close,
            "find"
                if v["text"].is_string() && v["attempt"].is_u64() && v["paneSample"].is_u64() =>
            {
                Self::Find
            }
            "findStep" if v["query"].is_u64() && v["newer"].is_boolean() => Self::FindStep,
            "findClose" if v["query"].is_u64() => Self::FindClose,
            "copy" => Self::Copy,
            "link"
                if ["x", "y"]
                    .iter()
                    .all(|k| i32::try_from(v[*k].as_i64().unwrap_or(i64::MAX)).is_ok()) =>
            {
                Self::Link
            }
            "copyLink" if v["url"].is_string() => Self::CopyLink,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            "copyDone" if v["selection"].is_u64() && v["revision"].is_u64() => Self::CopyDone,
            "paste" => Self::Paste,
            "dropFiles"
                if v["paths"]
                    .as_array()
                    .is_some_and(|p| !p.is_empty() && p.iter().all(Value::is_string)) =>
            {
                Self::DropFiles
            }
            "upload"
                if v["token"].as_u64().is_some_and(|n| n > 0)
                    && matches!(v["action"].as_str(), Some("confirm" | "insert" | "close")) =>
            {
                Self::Upload
            }
            // Number 0 refuses whatever was pasted before, even if it did not ask yet.
            "pasteDecision"
                if v["token"].as_u64().is_some_and(|n| n > 0) && v["accept"].is_boolean()
                    || v["token"] == 0 && v["accept"] == false =>
            {
                Self::PasteDecision
            }
            #[cfg(debug_assertions)]
            "debug.reset" => Self::ResetDevice,
            #[cfg(debug_assertions)]
            "debug.failDevice" => Self::FailDevice,
            #[cfg(debug_assertions)]
            "debug.panic" => Self::Panic,
            _ => return None,
        };
        Some((op, view, v))
    }
}

/// Wake the UI without calling back into the host. The optional timing
/// hook runs only when a session snapshot is actually copied to the UI.
pub trait Wake {
    fn signal(&self);
    fn session_delivered(&self) {}
}

struct Item {
    files: bool,
    destination: Option<Destination>,
    state: Option<(u64, &'static str)>,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Ledger {
    delivered: BTreeMap<u64, Destination>,
    high: u64,
    pending: BTreeMap<u64, Arc<AtomicBool>>,
    queue: VecDeque<Item>,
    stopped: bool,
}
impl Ledger {
    // A prompt or completion consumes this attempt. A later snapshot may
    // replace another update, but cannot move this one past its consumer.
    fn preserve_session(&mut self, view: u64) {
        if let Some(item) = self
            .queue
            .iter_mut()
            .rev()
            .find(|i| i.state == Some((view, "session")))
        {
            item.state = None;
        }
    }
}
pub struct Events<W> {
    state: Mutex<Ledger>,
    pub wake: W,
    pub closing: AtomicBool,
}
impl<W: Wake> Events<W> {
    pub fn new(wake: W) -> Self {
        Self {
            state: Default::default(),
            wake,
            closing: AtomicBool::new(false),
        }
    }
    /// Retain the normal request/reply contract even when the caller
    /// supplied too much data. No bytes have to be read in this case.
    pub fn oversized(&self, id: u64) -> i32 {
        if let Err(status) = self.accept(id) {
            return status;
        }
        self.finish(id, Err("commandTooLarge"));
        OK
    }

    pub fn accept(&self, id: u64) -> Result<Arc<AtomicBool>, i32> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.stopped || self.closing.load(Ordering::Acquire) {
            return Err(CLOSED);
        }
        if id <= s.high {
            return Err(INVALID);
        }
        if s.pending.len() + s.queue.len() >= 1024 {
            return Err(BUSY);
        }
        let flag = Arc::new(AtomicBool::new(false));
        s.high = id;
        s.pending.insert(id, flag.clone());
        Ok(flag)
    }
    pub fn cancel(&self, id: u64) -> i32 {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(flag) = s.pending.get(&id) else {
            return INVALID;
        };
        flag.store(true, Ordering::Release);
        OK
    }
    pub fn finish(&self, id: u64, result: Result<(), &str>) {
        self.complete(id, result.map(|_| None));
    }
    pub fn complete(&self, id: u64, result: Result<Option<Value>, &str>) {
        self.complete_for(None, id, result, false)
    }
    pub fn complete_open(&self, view: u64, id: u64, result: Result<Option<Value>, &str>) {
        self.complete_for(Some(view), id, result, false)
    }
    /// The server was not asked, so the name can be corrected and sent again.
    pub fn reject_management(&self, id: u64, code: &str) {
        self.complete_for(None, id, Err(code), true)
    }
    fn complete_for(
        &self,
        view: Option<u64>,
        id: u64,
        result: Result<Option<Value>, &str>,
        not_applied: bool,
    ) {
        let body = match result {
            Ok(Some(data)) => json!({"id":id,"status":"ok","data":data}),
            Ok(None) => json!({"id":id,"status":"ok"}),
            Err(code @ ("cancelled" | "closed")) => json!({"id":id,"status":code}),
            // A server that finds the name taken leaves everything as it was.
            Err(code) if not_applied || code == "exists" => {
                json!({"id":id,"status":"error","code":code,"notApplied":true})
            }
            Err(code) => json!({"id":id,"status":"error","code":code}),
        };
        self.reply(view, id, body);
    }

    pub fn layout_error(&self, id: u64, error: crate::layout::Error) {
        let mut body = crate::layout::failure(error);
        body["id"] = id.into();
        body["status"] = "error".into();
        self.reply(None, id, body);
    }

    fn reply(&self, view: Option<u64>, id: u64, body: Value) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.pending.remove(&id).is_none() {
            return;
        }
        if let Some(view) = view {
            s.preserve_session(view);
        }
        s.queue.push_back(Item {
            files: false,
            state: None,
            destination: None,
            bytes: body.to_string().into_bytes(),
        });
        drop(s);
        self.wake.signal();
    }
    pub fn notify(&self, view: u64, event: &'static str, body: Value) {
        self.enqueue(view, event, body);
    }

    pub fn send_tabs(&self, workspace: &crate::layout::Workspace, delivered: &mut Option<u64>) {
        if let Some(snapshot) = workspace.event_since(*delivered)
            && self.enqueue(0, "tabs", snapshot)
        {
            *delivered = Some(workspace.revision());
        }
    }

    /// A snapshot cursor advances only when the live queue accepts it.
    fn enqueue(&self, view: u64, event: &'static str, body: Value) -> bool {
        let key = matches!(
            event,
            "session"
                | "title"
                | "directory"
                | "selection"
                | "find"
                | "sections"
                | "tabs"
                | "configChanged"
                | "programCopy"
                | "pasteConfirm"
                | "upload"
        )
        .then_some((view, event));
        let destination = (event == "session"
            && matches!(body["source"].as_str(), Some("saved" | "config")))
        .then(|| Destination {
            view,
            attempt: body["attempt"].as_u64().unwrap_or_default(),
            sample: body["paneSample"].as_u64().unwrap_or_default(),
            question: body["question"].as_u64().unwrap_or_default(),
            allowed: matches!(body["stage"].as_str(), Some("ready" | "asking")),
        });
        let bytes = match event {
            "exit" if body.is_object() => json!({"event":event,"view":view,"value":body}),
            "exit" | "error" => json!({"event":event,"view":view,"code":body}),
            _ => json!({"event":event,"view":view,"value":body}),
        }
        .to_string()
        .into_bytes();
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.stopped {
            return false;
        }
        if matches!(
            event,
            "ask" | "manageAsk" | "controlRequired" | "trustNotSaved"
        ) {
            s.preserve_session(view);
        }
        if key.is_some() {
            s.queue.retain(|item| item.state != key)
        }
        if event == "exit" {
            s.delivered.remove(&view);
        }
        s.queue.push_back(Item {
            files: event == "files",
            state: key,
            bytes,
            destination,
        });
        drop(s);
        self.wake.signal();
        true
    }
    pub fn stop(&self, failed: bool) {
        self.closing.store(true, Ordering::Release);
        let ids: Vec<u64> = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .keys()
            .copied()
            .collect();
        for id in ids {
            self.finish(id, Err(if failed { "panic" } else { "closed" }))
        }
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.stopped = true;
        s.queue.push_back(Item {
            files: false,
            state: None,
            destination: None,
            bytes: br#"{"event":"stopped"}"#.to_vec(),
        });
        // Do not touch the event after the consumer can observe stopped.
        self.wake.signal();
    }
    pub fn drained(&self) -> bool {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.stopped && s.queue.is_empty()
    }
    pub fn forget(&self, view: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.delivered.remove(&view);
        for item in &mut state.queue {
            if item.destination.is_some_and(|d| d.view == view) {
                item.destination = None
            }
        }
    }
    pub fn destination(&self, view: u64) -> Option<Destination> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .delivered
            .get(&view)
            .copied()
    }
    pub fn poll(&self, buffer: &mut [u8], bytes: &mut usize) -> i32 {
        self.poll_tagged(buffer, bytes, OK)
    }
    // A native client can decode file batches on a separate serial worker.
    pub(crate) fn poll_tagged(&self, buffer: &mut [u8], bytes: &mut usize, files: i32) -> i32 {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(item) = s.queue.front() else {
            *bytes = 0;
            return EMPTY;
        };
        *bytes = item.bytes.len();
        if buffer.len() < *bytes {
            return MORE;
        }
        if matches!(item.state, Some((_, "session"))) {
            self.wake.session_delivered();
        }
        buffer[..*bytes].copy_from_slice(&item.bytes);
        let status = if item.files { files } else { OK };
        if let Some(d) = s.queue.pop_front().and_then(|i| i.destination) {
            s.delivered.insert(d.view, d);
        }
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct Probe {
        signals: Cell<u32>,
        deliveries: Cell<u32>,
    }
    impl Wake for Probe {
        fn signal(&self) {
            self.signals.set(self.signals.get() + 1);
        }
        fn session_delivered(&self) {
            self.deliveries.set(self.deliveries.get() + 1);
        }
    }

    #[test]
    fn an_oversized_command_has_one_identifiable_error_and_never_runs() {
        let events = Events::new(Probe::default());
        assert_eq!(events.oversized(12), OK);
        assert_eq!(events.oversized(12), INVALID);
        let mut buffer = [0; 256];
        let mut n = 0;
        assert_eq!(events.poll(&mut buffer, &mut n), OK);
        assert_eq!(
            serde_json::from_slice::<Value>(&buffer[..n]).unwrap(),
            json!({"id":12,"status":"error","code":"commandTooLarge"})
        );
        assert_eq!(events.poll(&mut buffer, &mut n), EMPTY);
        assert!(events.accept(13).is_ok());
    }

    #[test]
    fn tagging_file_events_preserves_the_shared_queue_and_untagged_consumers() {
        let events = Events::new(Probe::default());
        events.notify(1, "files", json!({"kind":"end","revision":8}));
        events.notify(1, "session", json!({}));
        events.notify(1, "files", json!({"kind":"reset","revision":9}));
        let mut n = 0;
        let mut buf = [0; 256];
        assert_eq!(events.poll_tagged(&mut [], &mut n, 3), MORE);
        assert_eq!(events.poll_tagged(&mut buf, &mut n, 3), 3);
        assert_eq!(
            serde_json::from_slice::<Value>(&buf[..n]).unwrap()["value"]["revision"],
            8
        );
        assert_eq!(events.poll_tagged(&mut buf, &mut n, 3), OK);
        assert_eq!(events.poll(&mut buf, &mut n), OK);
        assert_eq!(
            serde_json::from_slice::<Value>(&buf[..n]).unwrap()["value"]["revision"],
            9
        );
    }

    #[test]
    fn host_abi_keeps_wire_bytes_and_retries_without_publishing_a_question() {
        let events = Events::new(Probe::default());
        let (op, view, _) =
            Op::parse(br#"{"op":"open","view":4,"host":{"source":"saved"}}"#).unwrap();
        assert_eq!((op, view), (Op::Open, 4));
        assert!(Op::parse(br#"{"op":"open","view":4,"host":{},"shell":"x"}"#).is_none());
        assert!(Op::parse(br#"{"op":"answer","view":4,"ask":2}"#).is_none());
        assert!(Op::parse(br#"{"op":"open","view":9223372036854775807}"#).is_none());
        let flag = events.accept(3).unwrap();
        assert_eq!(events.accept(3).unwrap_err(), INVALID);
        events.notify(
            view,
            "session",
            json!({"source":"saved","stage":"login","attempt":9}),
        );
        events.notify(
            view,
            "session",
            json!({"source":"saved","stage":"asking","attempt":9,"question":2}),
        );
        let mut bytes = 0;
        assert_eq!(events.poll(&mut [], &mut bytes), MORE);
        assert_eq!(events.wake.deliveries.get(), 0);
        assert!(events.destination(view).is_none());
        let mut buf = vec![0; bytes];
        assert_eq!(events.poll(&mut buf, &mut bytes), OK);
        assert_eq!(buf,br#"{"event":"session","value":{"attempt":9,"question":2,"source":"saved","stage":"asking"},"view":4}"#);
        assert_eq!(events.wake.deliveries.get(), 1);
        assert!(
            events
                .destination(view)
                .unwrap()
                .permits_paste(&json!({"attempt":9,"question":2}))
        );
        assert_eq!(events.cancel(3), OK);
        assert!(flag.load(Ordering::Acquire));
        events.finish(3, Err("cancelled"));
        events.finish(3, Ok(()));
        events.accept(4).unwrap();
        events.stop(false);
        for wire in [
            r#"{"id":3,"status":"cancelled"}"#,
            r#"{"id":4,"status":"closed"}"#,
            r#"{"event":"stopped"}"#,
        ] {
            assert_eq!(events.poll(&mut buf, &mut bytes), OK);
            assert_eq!(&buf[..bytes], wire.as_bytes());
        }
        assert_eq!(events.wake.signals.get(), 5);
        assert!(events.drained());
        assert_eq!(events.poll(&mut buf, &mut bytes), EMPTY);
    }
}

#[test]
fn only_the_intended_command_can_claim_secret_fields() {
    for invalid in [
        r#"{"op":"hosts","pem":"text"}"#,
        r#"{"op":"saveHost","value":"wrongField"}"#,
        r#"{"op":"saveHost","password":"one","value":"two"}"#,
        r#"{"op":"saveKey","value":"text"}"#,
        r#"{"op":"answer","view":2,"attempt":1,"ask":4,"value":"text","accept":true}"#,
    ] {
        assert!(Request::parse(invalid.as_bytes()).is_none());
    }
    for value in ["", "replacement"] {
        let wire = json!({"op":"saveHost","password":value});
        let edit = Request::parse(&serde_json::to_vec(&wire).unwrap()).unwrap();
        assert_eq!(edit.password.unwrap().as_str(), value);
        assert_eq!(edit.args, json!({"op":"saveHost"}));
    }
    let keep = Request::parse(
        br#"{"op":"answer","view":2,"attempt":1,"ask":4,"value":"text","save":true}"#,
    )
    .unwrap();
    assert!(matches!(
        keep.prompt,
        Some(crate::remote::Prompt::SavePassword(_))
    ));
    let key = Request::parse(br#"{"op":"saveKey","pem":"text","passphrase":"text"}"#).unwrap();
    assert!(key.args.is_null() && key.key.is_some());
    let login =
        Request::parse(br#"{"op":"answer","view":2,"attempt":1,"ask":4,"value":"text"}"#).unwrap();
    assert_eq!(login.args["value"], "");
    assert!(matches!(
        login.prompt,
        Some(crate::remote::Prompt::Password(_))
    ));
}
