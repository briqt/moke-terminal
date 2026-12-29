// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{BUSY, CLOSED, EMPTY, INVALID, MORE, OK};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::Win32::{Foundation::HANDLE, System::Threading::SetEvent};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Info,
    Settings,
    Set,
    Shells,
    Hosts,
    SaveHost,
    DeleteHost,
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
    DropFiles,
}
impl Op {
    pub fn is_preference_write(self) -> bool {
        matches!(self, Self::Set | Self::DeleteCrash)
    }

    pub fn parse(json: &[u8]) -> Option<(Self, u64, Value)> {
        let v: Value = serde_json::from_slice(json).ok()?;
        let view = match v.get("view") {
            Some(n) => n.as_u64().filter(|id| *id > 0 && *id < crate::PREVIEW)?,
            None => 0,
        };
        let op = match v.get("op")?.as_str()? {
            "info" if view == 0 => Self::Info,
            "settings" if view == 0 => Self::Settings,
            "set" if view == 0 && v["patch"].is_object() => Self::Set,
            "shells" if view == 0 => Self::Shells,
            "keys" if view == 0 => Self::Keys,
            "saveKey" if view == 0 => Self::SaveKey,
            "copyPublicKey" if view == 0 && v["window"].as_u64().is_some_and(|h| h != 0) => {
                Self::CopyPublicKey
            }
            "deleteKey" if view == 0 => Self::DeleteKey,
            "hosts" if view == 0 => Self::Hosts,
            "crashNotice" if view == 0 => Self::CrashNotice,
            "crashes" if view == 0 => Self::Crashes,
            "deleteCrash" if view == 0 && v["reportId"].is_string() => Self::DeleteCrash,
            "saveHost" if view == 0 => Self::SaveHost,
            "deleteHost" if view == 0 => Self::DeleteHost,
            "answer" if view > 0 && v["ask"].is_u64() && v["attempt"].is_u64() => Self::Answer,
            "foreground" => Self::Foreground,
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
            "paste" => Self::Paste,
            "dropFiles"
                if v["paths"]
                    .as_array()
                    .is_some_and(|p| !p.is_empty() && p.iter().all(Value::is_string)) =>
            {
                Self::DropFiles
            }
            "pasteDecision"
                if v["token"].as_u64().is_some_and(|n| n > 0) && v["accept"].is_boolean() =>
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

#[derive(Clone, Copy)]
pub struct Wake(pub usize);
impl Wake {
    pub fn signal(self) {
        if self.0 != 0 {
            // The UI owns the event until all workers have stopped.
            unsafe {
                let _ = SetEvent(HANDLE(self.0 as _));
            }
        }
    }
}

struct Item {
    destination: Option<super::Destination>,
    state: Option<(u64, &'static str)>,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Ledger {
    delivered: BTreeMap<u64, super::Destination>,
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
pub struct Events {
    state: Mutex<Ledger>,
    pub wake: Wake,
    pub closing: AtomicBool,
}
impl Events {
    pub fn new(wake: Wake) -> Self {
        Self {
            state: Default::default(),
            wake,
            closing: AtomicBool::new(false),
        }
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
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.pending.remove(&id).is_none() {
            return;
        }
        if let Some(view) = view {
            s.preserve_session(view);
        }
        let body = match result {
            Ok(Some(data)) => json!({"id":id,"status":"ok","data":data}),
            Ok(None) => json!({"id":id,"status":"ok"}),
            Err(code @ ("cancelled" | "closed")) => json!({"id":id,"status":code}),
            Err(code) if not_applied => {
                json!({"id":id,"status":"error","code":code,"notApplied":true})
            }
            Err(code) => json!({"id":id,"status":"error","code":code}),
        };
        s.queue.push_back(Item {
            state: None,
            destination: None,
            bytes: body.to_string().into_bytes(),
        });
        drop(s);
        self.wake.signal();
    }
    pub fn notify(&self, view: u64, event: &'static str, body: Value) {
        let key = matches!(
            event,
            "session"
                | "title"
                | "directory"
                | "selection"
                | "find"
                | "sections"
                | "configChanged"
                | "pasteConfirm"
        )
        .then_some((view, event));
        let destination = (event == "session"
            && matches!(body["source"].as_str(), Some("saved" | "config")))
        .then(|| super::Destination {
            view,
            attempt: body["attempt"].as_u64().unwrap_or_default(),
            sample: body["paneSample"].as_u64().unwrap_or_default(),
            question: body["question"].as_u64().unwrap_or_default(),
            allowed: matches!(body["stage"].as_str(), Some("ready" | "asking")),
        });
        let bytes = match event {
            "exit" | "error" => json!({"event":event,"view":view,"code":body}),
            _ => json!({"event":event,"view":view,"value":body}),
        }
        .to_string()
        .into_bytes();
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.stopped {
            return;
        }
        if matches!(event, "ask" | "manageAsk") {
            s.preserve_session(view);
        }
        if key.is_some() {
            s.queue.retain(|item| item.state != key)
        }
        if event == "exit" {
            s.delivered.remove(&view);
        }
        s.queue.push_back(Item {
            state: key,
            bytes,
            destination,
        });
        drop(s);
        self.wake.signal();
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
    pub(super) fn forget(&self, view: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.delivered.remove(&view);
        for item in &mut state.queue {
            if item.destination.is_some_and(|d| d.view == view) {
                item.destination = None
            }
        }
    }
    pub(super) fn destination(&self, view: u64) -> Option<super::Destination> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .delivered
            .get(&view)
            .copied()
    }
    pub fn poll(&self, buffer: &mut [u8], bytes: &mut usize) -> i32 {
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
            crate::timing::mark("session.ui");
        }
        buffer[..*bytes].copy_from_slice(&item.bytes);
        if let Some(d) = s.queue.pop_front().and_then(|i| i.destination) {
            s.delivered.insert(d.view, d);
        }
        OK
    }
}
