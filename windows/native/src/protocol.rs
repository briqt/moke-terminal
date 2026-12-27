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
    Foreground,
    Undo,
    Rename,
    Restart,
    SelectAll,
    Open,
    Close,
    Copy,
    Paste,
    #[cfg(debug_assertions)]
    ResetDevice,
    #[cfg(debug_assertions)]
    FailDevice,
    #[cfg(debug_assertions)]
    Panic,
}
impl Op {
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
            "foreground" => Self::Foreground,
            _ if view == 0 => return None,
            "restart" => Self::Restart,
            "rename" if v["title"].is_string() => Self::Rename,
            "undo" => Self::Undo,
            "selectAll" => Self::SelectAll,
            "open" => Self::Open,
            "close" => Self::Close,
            "copy" => Self::Copy,
            "paste" => Self::Paste,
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
    state: Option<(u64, &'static str)>,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Ledger {
    high: u64,
    pending: BTreeMap<u64, Arc<AtomicBool>>,
    queue: VecDeque<Item>,
    stopped: bool,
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
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.pending.remove(&id).is_none() {
            return;
        }
        let body = match result {
            Ok(Some(data)) => json!({"id":id,"status":"ok","data":data}),
            Ok(None) => json!({"id":id,"status":"ok"}),
            Err(code @ ("cancelled" | "closed")) => json!({"id":id,"status":code}),
            Err(code) => json!({"id":id,"status":"error","code":code}),
        };
        s.queue.push_back(Item {
            state: None,
            bytes: body.to_string().into_bytes(),
        });
        drop(s);
        self.wake.signal();
    }
    pub fn notify(&self, view: u64, event: &'static str, body: Value) {
        let key = matches!(event, "session" | "title" | "directory" | "selection")
            .then_some((view, event));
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
        if key.is_some() {
            s.queue.retain(|item| item.state != key)
        }
        s.queue.push_back(Item { state: key, bytes });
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
            bytes: br#"{"event":"stopped"}"#.to_vec(),
        });
        // Do not touch the event after the consumer can observe stopped.
        self.wake.signal();
    }
    pub fn drained(&self) -> bool {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.stopped && s.queue.is_empty()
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
        s.queue.pop_front();
        OK
    }
}
