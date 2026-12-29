// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Isolated from the settings lock, backup blocks and shell discovery.
mod emergency;
use super::{Storage, private};
use crate::new_id;
use crate::windows::crash::Capture;
pub use emergency::Emergency;
use moke_domain::crash::{LIMIT, MAX_BYTES, allow_notice};
use serde_json::Value;
use std::{
    fs,
    io::{self, Read},
    time::SystemTime,
};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};

struct Key {
    name: String,
    time: u64,
    id: String,
}

fn valid_id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Key {
    fn parse(name: &str) -> Option<Self> {
        let (time, id) = name
            .strip_prefix("report_")?
            .strip_suffix(".json")?
            .split_once('_')?;
        if time.len() != 13 || !time.bytes().all(|b| b.is_ascii_digit()) || !valid_id(id) {
            return None;
        }
        Some(Self {
            name: name.into(),
            time: time.parse().ok()?,
            id: id.into(),
        })
    }

    fn utc(&self) -> io::Result<String> {
        unsafe extern "system" {
            fn FileTimeToSystemTime(file: *const FILETIME, utc: *mut SYSTEMTIME) -> i32;
        }
        // Milliseconds since 1970 to 100 ns ticks since 1601.
        let ticks = (self.time + 11_644_473_600_000) * 10_000;
        let file = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut t = SYSTEMTIME::default();
        // SAFETY: both time structures live through the call.
        if unsafe { FileTimeToSystemTime(&file, &mut t) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
        ))
    }
}

pub struct Entry {
    pub id: String,
    /// Damaged and oversized reports remain individually deletable.
    pub report: Option<Value>,
}

fn entries(dir: &Storage) -> io::Result<Vec<Key>> {
    let mut keys = Vec::new();
    for entry in fs::read_dir(&dir.root)? {
        let entry = entry?;
        if let Some(key) = entry.file_name().to_str().and_then(Key::parse)
            && entry.file_type()?.is_file()
        {
            keys.push(key);
        }
    }
    keys.sort_unstable_by(|a, b| b.name.cmp(&a.name));
    // Also repair an interruption between durable publish and eviction.
    for key in keys.drain(LIMIT.min(keys.len())..) {
        fs::remove_file(dir.root.join(key.name))?;
    }
    Ok(keys)
}

// Keep directory and lock errors distinct from a single unreadable body.
fn read_report(dir: &Storage, key: &Key) -> io::Result<Option<Value>> {
    let mut bytes = Vec::new();
    private::read(&dir.root.join(&key.name))?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(Capture::read(&bytes, &key.id, &key.utc()?))
}

fn publish(dir: &Storage, capture: &Capture, time: u64, id: &str) -> io::Result<()> {
    let key =
        Key::parse(&format!("report_{time:013}_{id}.json")).ok_or(io::ErrorKind::InvalidData)?;
    let bytes = capture
        .encode(id, &key.utc()?)
        .ok_or(io::ErrorKind::InvalidData)?;
    // Do not grow the directory if a previous eviction still fails.
    entries(dir)?;
    dir.write(&key.name, &bytes, || true)?;
    entries(dir)?;
    Ok(())
}

impl Storage {
    pub fn record_crash(&self, capture: &Capture) -> io::Result<()> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_millis() as u64;
        self.record_at(capture, now)
    }

    fn record_at(&self, capture: &Capture, now: u64) -> io::Result<()> {
        let dir = Storage::at(self.root.join("crashes"))?;
        // The panic hook may still be holding this lock on another thread.
        let _lock = private::try_lock(&dir.root.join("store.lock"))?;
        let id = new_id().map_err(|e| io::Error::other(e.to_string()))?;
        publish(&dir, capture, now, &id)
    }

    /// Claim before presenting anything. A crash during presentation must
    /// never replay that prompt. Startup never parses a report body.
    pub fn crash_notice(&self) -> io::Result<Option<String>> {
        let path = self.root.join("crashes");
        if !path.try_exists()? {
            return Ok(None);
        }
        let dir = Storage::at(path)?;
        let _lock = private::try_lock(&dir.root.join("store.lock"))?;
        emergency::recover(&dir)?;
        let keys = entries(&dir)?;
        let Some(first) = keys.first() else {
            return Ok(None);
        };
        let cursor = dir.root.join("prompted");
        match private::read(&cursor) {
            Ok(f) => {
                let mut ids = String::new();
                f.take((LIMIT * 33 + 1) as u64).read_to_string(&mut ids)?;
                if ids.lines().any(|id| id == first.id) {
                    return Ok(None);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let ids = keys
            .iter()
            .map(|k| k.id.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        dir.write("prompted", ids.as_bytes(), || true)?;
        let times = keys.iter().map(|k| k.time).collect::<Vec<_>>();
        Ok(allow_notice(&times).then(|| first.id.clone()))
    }

    pub fn crashes(&self) -> io::Result<Vec<Entry>> {
        let path = self.root.join("crashes");
        if !path.try_exists()? {
            return Ok(vec![]);
        }
        let dir = Storage::at(path)?;
        let _lock = private::try_lock(&dir.root.join("store.lock"))?;
        emergency::recover(&dir)?;
        let mut list = Vec::new();
        for key in entries(&dir)? {
            let report = read_report(&dir, &key).ok().flatten();
            list.push(Entry { id: key.id, report });
        }
        Ok(list)
    }

    pub fn delete_crash(&self, id: &str) -> io::Result<()> {
        let dir = Storage::at(self.root.join("crashes"))?;
        let _lock = private::try_lock(&dir.root.join("store.lock"))?;
        // Never use a caller-provided string as a pathname or a list position.
        let key = entries(&dir)?
            .into_iter()
            .find(|k| k.id == id)
            .ok_or(io::ErrorKind::NotFound)?;
        fs::remove_file(dir.root.join(key.name))
    }
}

#[cfg(test)]
#[test]
fn crash_journal_survives_interruption_and_suppresses_replay() {
    use crate::windows::crash::{Architecture, Build, Fault};
    let temp = std::env::temp_dir().join(new_id().unwrap());
    let capture = Capture {
        build: Build {
            version: [1, 0, 0, 0],
            os: [10, 0, 1],
            arch: Architecture::X64,
            debug: true,
        },
        fault: Fault::Native { code: 0xc0000005 },
    };
    fs::create_dir(&temp).unwrap();
    let store = Storage::open_profile(&temp).unwrap();
    assert!(store.crashes().unwrap().is_empty());
    let dir = store.root.join("crashes");
    for n in 1..=7 {
        store.record_at(&capture, 1_700_000_000_000 + n).unwrap();
        assert_eq!(store.crash_notice().unwrap().is_some(), n < 3);
        assert!(store.crash_notice().unwrap().is_none());
    }
    store.record_at(&capture, 1_700_000_011_000).unwrap();
    // An unresponsive writer must not block the settings worker on launch.
    let held = private::lock(&dir.join("store.lock")).unwrap();
    assert!(store.crash_notice().is_err());
    drop(held);
    let id = store.crash_notice().unwrap().unwrap();
    let tmp = dir.join(super::temporary().unwrap());
    fs::write(&tmp, b"{").unwrap();
    let foreign = dir.join("report_other.json");
    fs::write(&foreign, []).unwrap();
    let reopened = Storage::open_profile(&temp).unwrap();
    let reports = reopened.crashes().unwrap();
    assert_eq!(reports.len(), 5);
    assert_eq!(reports[0].id, id);
    assert_eq!(
        reports[0].report.as_ref().unwrap()["createdAt"],
        "2023-11-14T22:13:31.000Z"
    );
    assert!(!tmp.exists());
    assert!(reopened.delete_crash("../report_other.json").is_err());
    assert!(foreign.exists());
    fs::write(
        dir.join(format!("report_1700000011000_{id}.json")),
        vec![0; MAX_BYTES + 1],
    )
    .unwrap();
    assert!(reopened.crashes().unwrap()[0].report.is_none());
    let path = dir.join(format!("report_1700000011000_{id}.json"));
    let unreadable = temp.join("another-name");
    fs::hard_link(&path, &unreadable).unwrap();
    let list = reopened.crashes().unwrap();
    assert!(list[0].report.is_none() && list[1].report.is_some());
    fs::remove_file(unreadable).unwrap();
    reopened.delete_crash(&id).unwrap();
    assert_eq!(store.crashes().unwrap().len(), 4);
    assert!(store.crash_notice().unwrap().is_none());
    drop((store, reopened));
    fs::remove_dir_all(temp).unwrap();
}
