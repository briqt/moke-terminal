// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{ListProjection, SessionGrouping, SessionListRow, SessionSort, lists::project};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Undecided,
    Shell,
    Remote { key: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListingState {
    Known,
    Checking,
    Connecting,
    Offline,
    NotInstalled,
    Unreadable,
    /// A live source whose first list has not been requested.
    Idle,
}

#[derive(Clone, Debug)]
pub struct RemoteCatalog {
    pub state: ListingState,
    pub read_at: i64,
    pub keys: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ListedSession {
    pub host: String,
    pub row: SessionListRow,
    pub epoch: i64,
    pub changed: bool,
    pub destination: Destination,
    pub catalog: Option<RemoteCatalog>,
}

#[derive(Debug)]
pub struct RemoteLine {
    pub section: Option<u32>,
    pub anchor: u32,
    pub source: Option<u32>,
    pub state: ListingState,
    pub others: Vec<u32>,
}

#[derive(Debug)]
pub struct SessionList {
    pub list: ListProjection,
    pub remotes: Vec<RemoteLine>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Landing {
    Row { index: u32 },
    Undecided { index: u32 },
    New,
}

impl ListedSession {
    fn reaches(&self, other: &Self) -> bool {
        !self.changed
            && !other.changed
            && self.host == other.host
            && self.row.target_key == other.row.target_key
            && self.epoch == other.epoch
    }
}

pub fn landing(
    all: &[ListedSession],
    source: u32,
    key: Option<&str>,
    front: Option<u32>,
) -> Landing {
    let Some(from) = all.get(source as usize) else {
        return Landing::New;
    };
    let mut pending = None;
    for (i, row) in all.iter().enumerate().filter(|(_, r)| from.reaches(r)) {
        let index = i as u32;
        match &row.destination {
            Destination::Remote { key: k } if Some(k.as_str()) == key => {
                return Landing::Row { index };
            }
            Destination::Undecided
                if pending.is_none_or(|old: u32| {
                    Some(index) == front
                        || Some(old) != front
                            && row.row.started_at < all[old as usize].row.started_at
                }) =>
            {
                pending = Some(index)
            }
            _ => {}
        }
    }
    pending.map_or(Landing::New, |index| Landing::Undecided { index })
}

fn priority(c: &RemoteCatalog) -> (u8, i64) {
    use ListingState::*;
    (
        match c.state {
            Known => 4,
            Checking => 3,
            Connecting => 2,
            NotInstalled | Unreadable | Idle => 1,
            Offline => 0,
        },
        c.read_at,
    )
}

/// The layout and its indices always refer to the same immutable set of rows.
pub fn session_list(
    all: &[ListedSession],
    grouping: SessionGrouping,
    sort: SessionSort,
    order: &[String],
    hosts: &[String],
) -> SessionList {
    use SessionGrouping::{Connection, Host};
    let list = project(
        all.iter().map(|s| (&s.row, s.host.as_str())),
        grouping,
        sort,
        if grouping == Host { hosts } else { order },
    );
    let mut seen = HashSet::new();
    let mut remotes = Vec::new();
    for host in hosts
        .iter()
        .chain(all.iter().map(|r| &r.host))
        .filter(|h| seen.insert(*h))
    {
        let Some(anchor) = all
            .iter()
            .position(|r| r.host == *host && r.catalog.is_some())
        else {
            continue;
        };
        let section = matches!(grouping, Host | Connection).then(|| {
            list.sections
                .iter()
                .position(|g| g.rows.contains(&(anchor as u32)))
                .unwrap() as u32
        });
        let mut line = RemoteLine {
            section,
            anchor: anchor as u32,
            source: None,
            state: ListingState::Offline,
            others: vec![],
        };
        if let Some((i, from, catalog)) = all
            .iter()
            .enumerate()
            .filter(|(_, r)| r.host == *host && !r.changed)
            .filter_map(|(i, r)| Some((i, r, r.catalog.as_ref()?)))
            .max_by_key(|(_, _, c)| priority(c))
        {
            line.state = catalog.state;
            if !matches!(line.state, ListingState::Offline | ListingState::Connecting) {
                line.source = Some(i as u32);
            }
            let occupied: HashSet<_> = all
                .iter()
                .filter(|r| from.reaches(r))
                .filter_map(|r| match &r.destination {
                    Destination::Remote { key } => Some(key),
                    _ => None,
                })
                .collect();
            line.others = catalog
                .keys
                .iter()
                .enumerate()
                .filter(|(_, k)| !occupied.contains(k))
                .map(|(j, _)| j as u32)
                .collect();
        }
        remotes.push(line);
    }
    SessionList { list, remotes }
}
