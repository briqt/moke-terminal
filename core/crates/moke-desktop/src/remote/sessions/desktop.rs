// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Both desktop hosts must validate a choice of a remote session against
//! the same source and suggested landing pane.
use super::{Link, Operation, Result};
use crate::protocol::Op;
use serde_json::Value;
use tokio::time::{Duration, Instant};

// A remote attach can finish after the first observation. Retry early,
// then leave room for one full kernel observation (ten seconds).
pub struct Attachment {
    start: Instant,
    retry: usize,
}
impl Attachment {
    const READS: [u64; 4] = [150, 450, 1050, 2250];
    const LIMIT: u64 = 11_000;
    pub fn new(start: Instant) -> Self {
        Self { start, retry: 0 }
    }
    pub fn wake(&self) -> Instant {
        self.start
            + Duration::from_millis(Self::READS.get(self.retry).copied().unwrap_or(Self::LIMIT))
    }
    pub fn due(&mut self, now: Instant) -> Result<bool> {
        if now >= self.start + Duration::from_millis(Self::LIMIT) {
            return Err("connect");
        }
        if now < self.wake() {
            return Ok(false);
        }
        while self.retry < Self::READS.len() && self.wake() <= now {
            self.retry += 1;
        }
        Ok(true)
    }
}

#[test]
fn attachment_check_retries_early_and_stops_when_the_client_never_appears() {
    let start = Instant::now();
    let mut wait = Attachment::new(start);
    assert_eq!(wait.due(start), Ok(false));
    assert_eq!(wait.due(start + Duration::from_millis(160)), Ok(true));
    assert_eq!(wait.due(start + Duration::from_millis(160)), Ok(false));
    assert_eq!(wait.due(start + Duration::from_secs(4)), Ok(true));
    assert_eq!(wait.due(start + Duration::from_secs(12)), Err("connect"));
}

impl Link {
    pub fn operation(&self, op: Op, args: &Value) -> Result<Operation> {
        let link = self;
        let stamp = args["generation"].as_i64().unwrap_or_default();
        let identity = args["token"].as_str();
        let operation = match op {
            Op::RemoteCreate | Op::RemoteRename => {
                let name = args["name"].as_str().ok_or("invalid")?;
                let token = if op == Op::RemoteRename {
                    Some(identity.ok_or("invalid")?)
                } else {
                    None
                };
                link.management(stamp, name, token)?
            }
            Op::RemoteSelect => {
                Operation::Select(link.selection(stamp, identity.ok_or("invalid")?)?)
            }
            Op::RemoteRefresh => Operation::Refresh,
            _ => return Err("unsupported"),
        };
        Ok(operation)
    }
}
impl Operation {
    pub fn landing(&self, list: &Value, args: &Value) -> Result<(u64, bool)> {
        let operation = self;
        let identity = args["token"].as_str();
        let suggested = if matches!(operation, Operation::Create(_)) {
            list["landing"].as_u64()
        } else {
            list["items"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["token"].as_str() == identity))
                .and_then(|row| row["landing"].as_u64())
        }
        .ok_or("stale")?;

        let reuse_only = args
            .get("reuseOnly")
            .map_or(Some(false), Value::as_bool)
            .ok_or("invalid")?;
        Ok((suggested, reuse_only))
    }
}
