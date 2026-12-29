// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Crash reports have no free-text input. Neither a message nor a formatted
//! stack can reliably be distinguished from a command or terminal output.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const LIMIT: usize = 5;
pub const MAX_BYTES: usize = 48 * 1024;
pub const MAX_FRAMES: usize = 32;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Architecture {
    X64,
    Arm64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub version: [u16; 4],
    pub os: [u16; 3],
    pub arch: Architecture,
    pub debug: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub enum ManagedClass {
    Exception,
    OutOfMemoryException,
    InvalidOperationException,
    NullReferenceException,
    IndexOutOfRangeException,
    ArgumentException,
    IOException,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub enum Fault {
    Managed {
        code: u32,
        exception: ManagedClass,
        offsets: Vec<u32>,
    },
    Panic {
        source: u64,
        line: u32,
    },
    Native {
        code: u32,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub build: Build,
    pub fault: Fault,
}

fn digest(text: &str) -> u64 {
    let bytes = Sha256::digest(text.as_bytes());
    u64::from_be_bytes(bytes[..8].try_into().unwrap())
}

// The compiler may supply absolute paths. Keep only an opaque source key.
pub fn source_key(file: &str) -> u64 {
    digest(file.rsplit(['/', '\\']).next().unwrap_or_default())
}

impl Capture {
    /// The id and UTC time come from the validated storage key, never from a
    /// report body. _capture is local and contains only enums and numbers.
    fn render(&self, id: &str, utc: &str) -> Option<Value> {
        if utc.len() != 24
            || !utc
                .bytes()
                .zip(b"0000-00-00T00:00:00.000Z")
                .all(|(c, &shape)| {
                    if shape == b'0' {
                        c.is_ascii_digit()
                    } else {
                        c == shape
                    }
                })
        {
            return None;
        }
        let (kind, class, summary, trace, normalized) = match &self.fault {
            Fault::Managed {
                code,
                exception,
                offsets,
            } => {
                if offsets.len() > MAX_FRAMES {
                    return None;
                }
                let class = format!("{exception:?}");
                let trace = offsets
                    .iter()
                    .map(|v| format!("at MokeTerminal+0x{v:x}"))
                    .collect::<Vec<_>>();
                (
                    if *exception == ManagedClass::OutOfMemoryException {
                        "oom"
                    } else {
                        "uncaught"
                    },
                    class.to_owned(),
                    format!("{class} (HRESULT 0x{code:08X})"),
                    trace.join("\n"),
                    "|at MokeTerminal+<hex>".repeat(trace.len().min(5)),
                )
            }
            Fault::Panic { source, line } => (
                "uncaught",
                "RustPanic".into(),
                "Rust panic".into(),
                format!("at moke_win (source {source:016x}:{line})"),
                format!("|at moke_win (source {source:016x})"),
            ),
            Fault::Native { code } => {
                let class = format!("SEH 0x{code:08X}");
                (
                    "native_crash",
                    class.clone(),
                    class,
                    String::new(),
                    String::new(),
                )
            }
        };
        let fingerprint = digest(&format!("{kind}|{class}{normalized}"));
        let Build {
            version: [a, b, c, d],
            os: [major, minor, build],
            arch,
            debug,
        } = self.build;
        let version_code = self
            .build
            .version
            .iter()
            .fold(0u64, |n, v| n << 16 | u64::from(*v));
        let abi = match arch {
            Architecture::X64 => "x64",
            Architecture::Arm64 => "arm64",
        };
        if trace.len() > 32 * 1024 || id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        Some(json!({
            "schemaVersion": 1, "reportId": id, "platform": "windows",
            "appVersion": format!("{a}.{b}.{c}.{d}"), "versionCode": version_code,
            "buildType": if debug { "debug" } else { "release" },
            "osVersion": format!("{major}.{minor}.{build}"), "abi": abi,
            "kind": kind, "createdAt": utc, "fingerprint": format!("{fingerprint:016x}"),
            "summary": summary, "breadcrumbs": [], "stackTrace": trace,
        }))
    }

    pub fn encode(&self, id: &str, utc: &str) -> Option<Vec<u8>> {
        let mut report = self.render(id, utc)?;
        report["_capture"] = json!(self);
        let bytes = serde_json::to_vec(&report).ok()?;
        (bytes.len() <= MAX_BYTES).then_some(bytes)
    }

    /// Rebuild from the same narrow vocabulary at the display/export
    /// boundary. Never pass through strings, even in an edited report.
    pub fn read(bytes: &[u8], id: &str, utc: &str) -> Option<Value> {
        if bytes.len() > MAX_BYTES {
            return None;
        }
        let mut disk: Value = serde_json::from_slice(bytes).ok()?;
        let capture: Capture =
            serde_json::from_value(disk.as_object_mut()?.remove("_capture")?).ok()?;
        let wire = capture.render(id, utc)?;
        (disk == wire).then_some(wire)
    }
}

/// Most recent first. The third consecutive failure within the cooling
/// interval suppresses automatic UI only. The list is always accessible.
pub fn allow_notice(times: &[u64]) -> bool {
    !matches!(times, [a,b,c,..] if a.abs_diff(*b) <= 10_000 && b.abs_diff(*c) <= 10_000)
}

#[cfg(test)]
mod tests;
