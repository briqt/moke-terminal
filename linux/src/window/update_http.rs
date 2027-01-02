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

async fn fetch(spec: &Value) -> Result<Value, &'static str> {
    let flags = glib::UriFlags::ENCODED;
    let mut uri =
        glib::Uri::parse(spec["url"].as_str().ok_or("invalid")?, flags).map_err(http::reason)?;
    let limit = spec["limit"].as_u64().ok_or("invalid")? as usize;
    let agent = spec["userAgent"].as_str().ok_or("invalid")?;
    let accept = spec["accept"].as_str().unwrap_or("*/*");
    let redirects = spec["redirects"].as_u64().ok_or("invalid")?;
    for _ in 0..=redirects {
        let reply = http::send(
            &uri,
            "GET",
            &[("User-Agent", agent), ("Accept", accept)],
            Default::default(),
            limit,
        )
        .await?;
        let status = reply.status;
        if let Some(next) = reply.location {
            uri = uri.parse_relative(&next, flags).map_err(http::reason)?;
            if spec["follow"] == false {
                return Ok(json!({"status":status,"text":uri.to_str().as_str()}));
            }
            continue;
        }
        return Ok(
            json!({"status":status,"text":std::str::from_utf8(&reply.body).unwrap_or_default()}),
        );
    }
    Err("network")
}
