// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! GIO handles proxy discovery, tunnelling, TLS and system trust. Use a single HTTP/1.0
//! request per connection so that no transfer codings or persistent connections are needed.
use super::*;
use moke_desktop::update::{PackageTarget, answer};
use std::time::{Duration, Instant};

pub(super) async fn ask(mut question: Value, target: PackageTarget) -> Value {
    let start = Instant::now();
    question["replies"] = json!([]);
    loop {
        let Ok((mut q, response)) = gio::spawn_blocking(move || {
            let result = answer(&question, target).unwrap_or_default();
            (question, result)
        })
        .await
        else {
            return Value::Null;
        };
        let spec = &response["request"];
        if spec.is_null() {
            return response;
        }
        let mut time = Duration::from_secs(12);
        if q["ask"] == "check" {
            time = time.saturating_sub(start.elapsed());
        }
        let reply = match glib::future_with_timeout(time, fetch(spec)).await {
            Ok(Ok(value)) => value,
            Ok(Err(reason)) => json!({"missing":reason}),
            Err(_) => json!({"missing":"timeout"}),
        };
        q["replies"].as_array_mut().unwrap().push(reply);
        question = q;
    }
}

fn reason(error: glib::Error) -> &'static str {
    if error.matches(gio::IOErrorEnum::TimedOut) {
        "timeout"
    } else if error.matches(gio::TlsError::Unavailable) {
        "tlsUnavailable"
    } else if error.matches(gio::TlsError::BadCertificate) {
        "certificate"
    } else {
        "network"
    }
}

async fn fetch(spec: &Value) -> Result<Value, &'static str> {
    let flags = glib::UriFlags::ENCODED;
    let mut uri =
        glib::Uri::parse(spec["url"].as_str().ok_or("invalid")?, flags).map_err(reason)?;
    let limit = spec["limit"].as_u64().ok_or("invalid")? as usize;
    let client = gio::SocketClient::new();
    client.set_tls(true);
    client.set_timeout(12);
    if !gio::TlsBackend::default().supports_tls() {
        return Err("tlsUnavailable");
    }
    let redirects = spec["redirects"].as_u64().ok_or("invalid")?;
    for _ in 0..=redirects {
        let name = uri.host().ok_or("invalid")?;
        if uri.scheme() != "https"
            || uri.userinfo().is_some()
            || name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_:".contains(&c))
        {
            return Err("network");
        }
        let mut host = if name.contains(':') {
            format!("[{name}]")
        } else {
            name.to_string()
        };
        if !matches!(uri.port(), -1 | 443) {
            host.push_str(&format!(":{}", uri.port()));
        }
        let connection = client
            .connect_to_uri_future(&uri.to_str(), 443)
            .await
            .map_err(reason)?;
        let mut path = uri.path().to_string();
        if let Some(query) = uri.query() {
            path.push('?');
            path.push_str(&query);
        }
        if !path.starts_with('/') || path.bytes().any(|c| !(33..=126).contains(&c)) {
            return Err("invalid");
        }
        let agent = spec["userAgent"].as_str().ok_or("invalid")?;
        let accept = spec["accept"].as_str().unwrap_or("*/*");
        let request = format!(
            "GET {path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: {agent}\r\nAccept: {accept}\r\nConnection: close\r\n\r\n"
        );
        let (_, _, error) = connection
            .output_stream()
            .write_all_future(request.into_bytes(), glib::Priority::DEFAULT)
            .await
            .map_err(|(_, e)| reason(e))?;
        if let Some(error) = error {
            return Err(reason(error));
        }
        let input = connection.input_stream();
        let mut data = Vec::new();
        let head = loop {
            let block = input
                .read_bytes_future(8192, glib::Priority::DEFAULT)
                .await
                .map_err(reason)?;
            if block.is_empty() || data.len() >= 65536 {
                return Err("invalid");
            }
            let start = data.len().saturating_sub(3);
            data.extend_from_slice(&block);
            if let Some(index) = data[start..].windows(4).position(|s| s == b"\r\n\r\n") {
                break start + index + 4;
            }
        };
        let header = std::str::from_utf8(&data[..head]).map_err(|_| "invalid")?;
        let mut lines = header.lines();
        let status: u16 = lines
            .next()
            .and_then(|s| s.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .ok_or("invalid")?;
        let redirect = (300..400).contains(&status);
        let mut length = None;
        let mut location = None;
        for line in lines.filter(|line| !line.is_empty()) {
            let (key, value) = line.split_once(':').ok_or("invalid")?;
            match key.to_ascii_lowercase().as_str() {
                "location" => location = Some(value.trim()),
                _ if redirect => (),
                "content-length" if length.is_none() => {
                    length = Some(value.trim().parse::<usize>().map_err(|_| "invalid")?)
                }
                "transfer-encoding" | "content-length" => return Err("invalid"),
                _ => (),
            }
        }
        if redirect && let Some(next) = location {
            uri = uri.parse_relative(next, flags).map_err(reason)?;
            if spec["follow"] == false {
                return Ok(json!({"status":status,"text":uri.to_str().as_str()}));
            }
            continue;
        }
        let empty = json!({"status":status,"text":""});
        if !(200..300).contains(&status) || length.is_some_and(|n| n > limit) {
            return Ok(empty);
        }
        while data.len() - head <= limit && length.is_none_or(|n| data.len() - head < n) {
            let block = input
                .read_bytes_future(32768, glib::Priority::DEFAULT)
                .await
                .map_err(reason)?;
            if block.is_empty() {
                break;
            }
            data.extend_from_slice(&block);
        }
        let body = &data[head..];
        if body.len() > limit || length.is_some_and(|n| n != body.len()) {
            return Ok(empty);
        }
        return Ok(json!({"status":status,"text":std::str::from_utf8(body).unwrap_or_default()}));
    }
    Err("network")
}
