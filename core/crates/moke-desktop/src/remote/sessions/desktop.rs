// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Both desktop hosts render the same immutable session list and must
//! validate a choice against the same source and suggested landing pane.
use super::{
    Link, Operation, Result,
    projection::{Projection, state_name, token},
};
use crate::protocol::Op;
use moke_domain::{Landing, ListedSession, ListingState, landing, remote_places};
use serde_json::{Value, json};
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

pub fn lists(
    views: &[u64],
    all: &[ListedSession],
    projections: &[Option<Projection>],
    active: u64,
    management: bool,
) -> Vec<Value> {
    let front = views.iter().position(|id| *id == active).map(|n| n as u32);
    let front_id = front
        .and_then(|i| projections[i as usize].as_ref())
        .map(|p| p.connection.scope.connection_id.as_str());
    let peers = projections
        .iter()
        .flatten()
        .map(|p| p.connection.clone())
        .collect::<Vec<_>>();
    projections.iter().enumerate().map(|(n, projection)|{
            let Some(p)=projection else{return Value::Null};
                let catalog = all[n].catalog.as_ref().unwrap();
                let state = if all[n].changed {
                    ListingState::Offline
                } else {
                    catalog.state
                };
                let manage = state == ListingState::Known && management;
                let mut own_token = "";
                let mut items = vec![];
                if state == ListingState::Known {
                    let places = remote_places(&peers, &p.connection.scope.connection_id, front_id);
                    for ((row, place), key) in p.rows.iter().zip(places).zip(&catalog.keys) {
                        let target = match landing(all, n as u32, Some(key), front) {
                            Landing::New => 0,
                            Landing::Row { index } | Landing::Undecided { index } => {
                                views[index as usize]
                            }
                        };
                        let token = token(key);
                        if manage && p.can_manage && p.own_token.as_ref() == Some(&token) {
                            own_token = p.own_token.as_deref().unwrap_or_default();
                        }
                        items.push(json!({"token":token,"name":row.name,"doing":row.doing.as_deref().unwrap_or(""),
                            "canManage":manage && p.can_manage,"windows":row.windows,"elsewhere":place.elsewhere,
                            "ownClientsExcluded":row.clients > place.elsewhere,"here":place.here,"front":place.front,
                            "selected":!place.here && p.remembered.as_ref()==Some(&row.name),"landing":target}));
                    }
                }
                let creation = match landing(all, n as u32, None, front) {
                    Landing::Undecided { index } => views[index as usize],
                    _ => 0,
                };
                let can_create = manage && p.can_create;
                let default_name = if can_create {
                    p.default_name(&all[n].row.display_name)
                } else {
                    String::new()
                };
                json!({
                    "canCreate":can_create, "defaultName":default_name, "landing":creation,
                    "ownToken":own_token, "state":state_name(state), "generation":p.generation,
                    "busy":p.busy, "shell":p.shell && !all[n].changed, "ended":p.ended, "items":items
                })
        }).collect()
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
