// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The line protocol in netbridge/PIPE.md. Neither frames nor parse errors
//! are suitable for diagnostics.
use moke_kernel::network::bridge::{NetCall, NetReply, Secret};
use serde_json::{Value, json};
use std::io::{self, BufRead};
use zeroize::{Zeroize, Zeroizing};

pub(super) const LIMIT: usize = 4 << 20;

pub(super) struct Request {
    pub name: &'static str,
    args: Value,
    pub expected: &'static str,
}
impl Drop for Request {
    fn drop(&mut self) {
        if let Some(args) = self.args.as_object_mut() {
            for value in args.values_mut() {
                if let Value::String(value) = value {
                    value.zeroize()
                }
            }
        }
    }
}

impl Request {
    pub fn new(call: &NetCall, kernel: u64) -> Option<Self> {
        use NetCall::*;
        let (name, args, expected) = match call {
            StartNode {
                instance,
                network,
                control,
                hostname,
                auth_key,
            } => (
                "StartNode",
                json!({"instance":instance,"network":network,"control":control,
                  "hostname":hostname,"auth_key":auth_key.expose()}),
                "Done",
            ),
            StartProxy {
                instance,
                kind,
                host,
                port,
                username,
                password,
                ca,
            } => (
                "StartProxy",
                json!({"instance":instance,"kind":kind,"host":host,"port":port,
                  "username":username.expose(),"password":password.expose(),"ca":ca}),
                "Done",
            ),
            Stop { instance } => ("Stop", json!({"instance":instance}), "Done"),
            Logout { instance } => ("Logout", json!({"instance":instance}), "Done"),
            LoginUrl { instance } => ("LoginUrl", json!({"instance":instance}), "Text"),
            Status { instance } => ("Status", json!({"instance":instance}), "Json"),
            Peers { instance } => ("Peers", json!({"instance":instance}), "Json"),
            Resolve { instance, target } => (
                "Resolve",
                json!({"instance":instance,"target":target}),
                "Text",
            ),
            Leases { instance } => ("Leases", json!({"instance":instance}), "Count"),
            SweepTickets => ("SweepTickets", json!({}), "Done"),
            DialError { username } => ("DialError", json!({"username":username}), "Text"),
            OpenDial {
                instance,
                file_root,
            } => (
                "OpenDial",
                json!({"instance":instance,
                "file_root":file_root.map(|root|format!("{kernel}:{root}"))}),
                "Dial",
            ),
            CancelDial { username } => ("CancelDial", json!({"username":username}), "Done"),
            OpenRelay {
                relay,
                instance,
                target,
            } => (
                "OpenRelay",
                json!({"relay":relay,"instance":instance,"target":target}),
                "Port",
            ),
            StartLocalRelay { relay, port, auth } => (
                "StartLocalRelay",
                json!({"relay":relay,"port":port,"auth":encode(auth.expose())}),
                "Done",
            ),
            RefreshLocalRelay {
                relay,
                backend,
                request,
                needed,
            } => (
                "RefreshLocalRelay",
                json!({"relay":relay,"backend":backend,"request":request,"needed":needed}),
                "Backend",
            ),
            CloseRelay { relay } => ("CloseRelay", json!({"relay":relay}), "Done"),
            MarkerRead { .. }
            | MarkerWrite { .. }
            | MarkerClear { .. }
            | StateExists { .. }
            | StateDelete { .. }
            | RetireList
            | RetireWrite { .. }
            | RetireClear { .. }
            | Evicted { .. }
            | IdentityList => return None,
        };
        Some(Self {
            name,
            args,
            expected,
        })
    }

    pub fn drained(kernel: u64, root: u64) -> Self {
        Self {
            name: "FileDialsDrained",
            args: json!({"file_root":format!("{kernel}:{root}")}),
            expected: "Exists",
        }
    }

    pub fn line(&self, id: u64) -> Option<Zeroizing<Vec<u8>>> {
        let mut data =
            Zeroizing::new(format!(r#"{{"id":{id},"call":"{}","args":"#, self.name).into_bytes());
        serde_json::to_writer(&mut *data, &self.args).ok()?;
        data.extend_from_slice(b"}\n");
        (data.len() <= LIMIT).then_some(data)
    }
}

pub(super) fn read(reader: &mut impl BufRead) -> io::Result<Value> {
    let mut line = Zeroizing::new(Vec::new());
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let end = chunk.iter().position(|&b| b == b'\n');
        let count = end.map_or(chunk.len(), |n| n + 1);
        if line.len() + count > LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        line.extend_from_slice(&chunk[..count]);
        reader.consume(count);
        if end.is_some() {
            break;
        }
    }
    let value: Value = serde_json::from_slice(&line).map_err(|_| io::ErrorKind::InvalidData)?;
    // The parser keeps the last occurrence of a repeated member. In a
    // valid document each colon outside strings corresponds to one member.
    let mut quoted = false;
    let mut escaped = false;
    let mut members = 0;
    for &byte in line.iter() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b':' if !quoted => members += 1,
            _ => {}
        }
    }
    if members != count_members(&value) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(value)
}

fn count_members(value: &Value) -> usize {
    match value {
        Value::Object(map) => map.len() + map.values().map(count_members).sum::<usize>(),
        Value::Array(values) => values.iter().map(count_members).sum(),
        _ => 0,
    }
}

fn port(v: &Value) -> Option<u16> {
    u16::try_from(v.as_u64()?).ok().filter(|n| *n != 0)
}

pub(super) fn reply(mut frame: Value, expected: &str) -> Option<NetReply> {
    use NetReply::*;
    let Value::String(kind) = frame.get_mut("reply")?.take() else {
        return None;
    };
    if kind != expected && kind != "Error" {
        return None;
    }
    if frame.as_object()?.len() != if kind == "Done" { 2 } else { 3 } {
        return None;
    }
    if kind == "Done" {
        return Some(Done);
    }
    let mut v = frame.get_mut("value")?.take();
    Some(match kind.as_str() {
        "Json" if v.is_object() => Json(v.to_string()),
        "Text" => {
            let Value::String(text) = v else {
                return None;
            };
            Text(text)
        }
        "Count" => Count(u32::try_from(v.as_u64()?).ok()?),
        "Port" => Port(port(&v)?),
        "Backend" => Backend(v.as_u64()?),
        "Exists" => Exists(v.as_bool()?),
        "Dial" if v.as_object()?.len() == 4 => {
            let host = v["host"].as_str()?;
            if host != "localhost" && !host.parse::<std::net::IpAddr>().ok()?.is_loopback() {
                return None;
            }
            let host = if host == "localhost" {
                std::net::Ipv4Addr::LOCALHOST.to_string()
            } else {
                host.to_owned()
            };
            let Value::String(password) = v.get_mut("password")?.take() else {
                return None;
            };
            let password = Secret::new(password);
            Dial {
                host,
                port: port(&v["port"])?,
                username: v["username"].as_str()?.to_owned(),
                password,
            }
        }
        "Error" if v.as_object()?.len() == 2 && v["code"].is_string() && v["detail"] == "" => {
            Error { raw: v.to_string() }
        }
        _ => return None,
    })
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

// Only relay keys need encoding. State values stay in their wire encoding.
fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = u32::from_be_bytes([
            0,
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ]);
        for i in 0..4 {
            out.push(if i > chunk.len() {
                '='
            } else {
                ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
    out
}
