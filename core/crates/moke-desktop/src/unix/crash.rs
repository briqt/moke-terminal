// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Process-local diagnostics. The platform supplies a dedicated directory
//! and numeric build information. Exports never include the local capture.
mod emergency;
#[cfg(test)]
mod tests;

use super::directory::Directory;
use crate::{
    diagnostics::{self, Entry, Key},
    remote::Result,
};
use moke_domain::crash::{LIMIT, MAX_BYTES, Report, allow_notice};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs::File, io, path::Path};

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Architecture {
    X64,
    Arm64,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub version: [u16; 4],
    pub version_code: u64,
    pub os: [u16; 3],
    pub arch: Architecture,
    pub debug: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Fault {
    Panic { source: u64, line: u32 },
    Signal(i32),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    build: Build,
    fault: Fault,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

impl Key {
    fn utc(&self) -> io::Result<String> {
        let seconds = (self.time / 1000) as libc::time_t;
        let mut time = std::mem::MaybeUninit::uninit();
        // SAFETY: gmtime_r initializes the caller's storage on success.
        let t = unsafe {
            if libc::gmtime_r(&seconds, time.as_mut_ptr()).is_null() {
                return Err(invalid());
            }
            time.assume_init()
        };
        Ok(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            t.tm_year + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec,
            self.time % 1000
        ))
    }
}

impl Capture {
    fn render(&self, key: &Key) -> io::Result<Value> {
        let (kind, class, summary, trace, frames) = match self.fault {
            Fault::Panic { source, line } => (
                "uncaught",
                "RustPanic".to_owned(),
                "Rust panic".to_owned(),
                format!("at moke (source {source:016x}:{line})"),
                format!("|at moke (source {source:016x})"),
            ),
            Fault::Signal(n) if emergency::SIGNALS.contains(&n) => {
                let class = format!("Signal {n}");
                (
                    "native_crash",
                    class.clone(),
                    class,
                    String::new(),
                    String::new(),
                )
            }
            _ => return Err(invalid()),
        };
        let Build {
            version: [a, b, c, d],
            version_code,
            os: [x, y, z],
            arch,
            debug,
        } = self.build;
        Report {
            id: &key.id,
            platform: std::env::consts::OS,
            app_version: &format!("{a}.{b}.{c}.{d}"),
            version_code,
            build_type: if debug { "debug" } else { "release" },
            os_version: &format!("{x}.{y}.{z}"),
            abi: match arch {
                Architecture::Arm64 => "arm64",
                Architecture::X64 => "x64",
            },
            kind,
            created_at: &key.utc()?,
            summary: &summary,
            breadcrumbs: &[],
            stack_trace: &trace,
        }
        .wire(&class, &frames)
        .ok_or_else(invalid)
    }
}

// A fork may keep a duplicate open until exec. Do not rely on the last
// close to unlock an operation that has already returned to its caller.
struct JournalLock(File);
impl Drop for JournalLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub struct Journal(Directory);
impl Journal {
    pub fn open_directory(path: &Path) -> io::Result<Self> {
        Directory::open(path).map(Self)
    }

    /// Install once, early in the process. The emergency descriptor and
    /// callbacks outlive this object and every window using it.
    pub fn install(&self, build: Build) -> io::Result<()> {
        let _lock = self.lock()?;
        emergency::recover(self)?;
        emergency::install(&self.0, build)
    }

    fn lock(&self) -> io::Result<JournalLock> {
        let file = self.0.file("store.lock", libc::O_RDWR | libc::O_CREAT)?;
        file.try_lock()?;
        Ok(JournalLock(file))
    }

    fn entries(&self) -> io::Result<Vec<Key>> {
        let mut keys: Vec<_> = self
            .0
            .names()?
            .iter()
            .filter_map(|n| Key::parse(n))
            .collect();
        keys.sort_unstable_by(|a, b| b.name.cmp(&a.name));
        for key in keys.drain(LIMIT.min(keys.len())..) {
            self.0.remove(&key.name)?;
        }
        Ok(keys)
    }

    fn publish(&self, time: u64, id: &str, capture: &Capture) -> io::Result<()> {
        let key = Key::parse(&format!("report_{time:013}_{id}.json")).ok_or_else(invalid)?;
        let mut body = capture.render(&key)?;
        body["_capture"] = json!(capture);
        let bytes = serde_json::to_vec(&body)?;
        if bytes.len() > MAX_BYTES {
            return Err(invalid());
        }
        self.entries()?;
        self.0.write(&key.name, &bytes)?;
        self.entries()?;
        Ok(())
    }

    fn report(&self, key: &Key) -> io::Result<Value> {
        let bytes = self.0.read(&key.name, MAX_BYTES)?.ok_or_else(invalid)?;
        let mut body: Value = serde_json::from_slice(&bytes)?;
        let raw = body
            .as_object_mut()
            .and_then(|v| v.remove("_capture"))
            .ok_or_else(invalid)?;
        let capture: Capture = serde_json::from_value(raw)?;
        let report = capture.render(key)?;
        if report != body {
            return Err(invalid());
        }
        Ok(report)
    }

    fn load(&self) -> io::Result<Vec<Entry>> {
        let _lock = self.lock()?;
        emergency::recover(self)?;
        Ok(self
            .entries()?
            .into_iter()
            .map(|key| {
                let report = self.report(&key).ok();
                Entry { id: key.id, report }
            })
            .collect())
    }
    pub fn crashes(&self) -> Result<Value> {
        diagnostics::list(self.load())
    }

    fn claim(&self) -> io::Result<Option<String>> {
        let _lock = self.lock()?;
        emergency::recover(self)?;
        let keys = self.entries()?;
        let Some(first) = keys.first() else {
            return Ok(None);
        };
        let ids = self.0.read("prompted", LIMIT * 33)?.unwrap_or_default();
        if ids
            .split(|b| *b == b'\n')
            .any(|id| id == first.id.as_bytes())
        {
            return Ok(None);
        }
        let ids = keys
            .iter()
            .map(|key| key.id.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        self.0.write("prompted", ids.as_bytes())?;
        let times: Vec<_> = keys.iter().map(|key| key.time).collect();
        Ok(allow_notice(&times).then(|| first.id.clone()))
    }
    pub fn crash_notice(&self) -> Result<Value> {
        diagnostics::notice(self.claim())
    }

    pub fn delete_crash(&self, id: &str) -> Result<Value> {
        diagnostics::deleted((|| {
            let _lock = self.lock()?;
            let key = self
                .entries()?
                .into_iter()
                .find(|k| k.id == id)
                .ok_or(io::ErrorKind::NotFound)?;
            self.0.remove(&key.name)
        })())
    }

    /// The native picker owns the destination. Supply only verified JSON.
    pub fn export(&self, id: &str) -> Result<Vec<u8>> {
        let _lock = self.lock().map_err(|_| "read")?;
        let key = self
            .entries()
            .map_err(|_| "read")?
            .into_iter()
            .find(|k| k.id == id)
            .ok_or("missing")?;
        let value = self.report(&key).map_err(|_| "read")?;
        let bytes = serde_json::to_vec_pretty(&value).map_err(|_| "read")?;
        if bytes.len() > MAX_BYTES {
            return Err("read");
        }
        Ok(bytes)
    }
}
