// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The local crash journal uses immutable IDs and validated report bodies.
use crate::remote::Result;
use serde_json::{Value, json};
use std::io;

/// Keep only an opaque key for a compiler-supplied path.
pub fn source_key(file: &str) -> u64 {
    use sha2::{Digest, Sha256};
    let base = file.rsplit(['/', '\\']).next().unwrap_or_default();
    let digest = Sha256::digest(base.as_bytes());
    let mut key = [0; 8];
    key.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(key)
}

pub(crate) struct Key {
    pub name: String,
    pub time: u64,
    pub id: String,
}

pub(crate) fn valid_id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Key {
    pub(crate) fn parse(name: &str) -> Option<Self> {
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
}

pub struct Entry {
    pub id: String,
    /// Damaged and oversized reports remain individually deletable.
    pub report: Option<Value>,
}

pub fn notice(result: io::Result<Option<String>>) -> Result<Value> {
    Ok(json!({"reportId":result.map_err(|_|"read")?}))
}
pub fn list(result: io::Result<Vec<Entry>>) -> Result<Value> {
    let reports = result
        .map_err(|_| "read")?
        .into_iter()
        .map(|entry| json!({"id":entry.id,"report":entry.report}))
        .collect::<Vec<_>>();
    Ok(json!({"reports":reports}))
}
pub fn deleted(result: io::Result<()>) -> Result<Value> {
    result.map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => "missing",
        _ => "write",
    })?;
    Ok(json!({}))
}
