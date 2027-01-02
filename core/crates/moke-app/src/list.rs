// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The sessions of a window in sections by host, as every desktop app lists them. A section keeps
//! its place from the first session of its host to the last.

use crate::catalog::sessions::projection::{Projection, state_name, token};
use crate::workspace::{Error, Workspace};
use moke_domain::{
    Destination, Landing, ListedSession, ListingState, SessionGrouping, SessionListRow,
    SessionSort, landing, remote_places, session_list, tmux_catalog,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default, PartialEq, Eq)]
pub struct Member {
    pub view: u64,
    /// The host by its identity, empty for this computer.
    pub host: String,
    pub name: String,
    /// What the session reaches. Only those that reach the same share their remote sessions.
    pub target: String,
    pub epoch: i64,
    /// The host is set up differently by now, or it is not known what this session reaches.
    pub changed: bool,
    pub attempt: Option<u64>,
    /// What is known of the remote sessions, with those turned on.
    pub projection: Option<Projection>,
}

/// Both a live sidebar and the result of a proposed detach follow this
/// order. Keep surviving groups in place and append new ones in tree order.
pub struct TabOrder<'a> {
    pub groups: Vec<(&'a str, Vec<u64>)>,
    encountered: Vec<&'a str>,
}

pub fn grouped_tabs<'a>(
    tabs: &[moke_domain::split::Layout],
    mut by_view: BTreeMap<u64, &'a str>,
    prior: impl Iterator<Item = &'a str>,
) -> Result<TabOrder<'a>, Error> {
    let mut blocks = BTreeMap::<&str, Vec<u64>>::new();
    let mut order = Vec::new();
    let mut encountered = Vec::new();
    for tab in tabs {
        let ids = tab.panes();
        let host = *by_view.get(&ids[0]).ok_or(Error::Missing)?;
        for id in &ids {
            encountered.push(by_view.remove(id).ok_or(Error::Missing)?);
        }
        if !blocks.contains_key(host) {
            order.push(host);
        }
        blocks.entry(host).or_default().extend(ids);
    }
    if !by_view.is_empty() {
        return Err(Error::Missing);
    }
    let groups = prior
        .chain(order)
        .filter_map(|host| blocks.remove(host).map(|views| (host, views)))
        .collect();
    Ok(TabOrder {
        groups,
        encountered,
    })
}

#[derive(Default)]
pub struct Sections(Vec<Value>);

impl Sections {
    /// The sections as they were arranged last.
    pub fn last(&self) -> &[Value] {
        &self.0
    }

    /// What a host was called last. It may have been deleted since.
    pub fn name(&self, host: &str) -> Option<&str> {
        let section = self.0.iter().find(|s| s["host"] == host)?;
        section["name"].as_str().filter(|name| !name.is_empty())
    }

    /// Gives the remote sessions that can be chosen from each member, null without any, and all
    /// sections if they are not the same as before.
    pub fn arrange(
        &mut self,
        members: &[Member],
        active: u64,
        management: bool,
    ) -> (Vec<Value>, Option<Value>) {
        let (lists, sections) = self.project(members, active, management);
        (lists, self.publish(sections))
    }

    /// Group whole tabs without changing the host identities used for
    /// remote session lists, occupancy, or landing. Lists follow members.
    pub fn arrange_tabs(
        &mut self,
        workspace: &Workspace,
        members: &[Member],
        active: u64,
        management: bool,
    ) -> Result<(Vec<Value>, Option<Value>), Error> {
        let mut by_view = BTreeMap::new();
        for member in members {
            if by_view.insert(member.view, member.host.as_str()).is_some() {
                return Err(Error::Duplicate);
            }
        }
        let prior = self.0.iter().filter_map(|s| s["host"].as_str());
        let order = grouped_tabs(workspace.tabs(), by_view, prior.clone())?;
        let (lists, sections) = self.project(members, active, management);
        let mut named: BTreeMap<_, _> = sections
            .into_iter()
            .map(|s| (s["host"].as_str().unwrap_or_default().to_owned(), s))
            .collect();
        let mut result = Vec::new();
        for (host, views) in order.groups {
            let mut section = named.remove(host).ok_or(Error::Missing)?;
            section["views"] = views.into();
            result.push(section);
        }
        // A host represented only inside other tabs still has its own
        // remote-session action, following the ordinary groups.
        for host in prior.chain(order.encountered) {
            if let Some(mut section) = named.remove(host)
                && section.get("remote").is_some()
            {
                section["views"] = json!([]);
                result.push(section);
            }
        }
        Ok((lists, self.publish(result)))
    }

    fn project(
        &self,
        members: &[Member],
        active: u64,
        management: bool,
    ) -> (Vec<Value>, Vec<Value>) {
        let all: Vec<_> = members.iter().map(listed).collect();
        let lists = lists(members, &all, active, management);
        let host = |section: &Value| section["host"].as_str().unwrap_or_default().to_owned();
        let hosts: Vec<_> = self.0.iter().map(host).collect();
        let (by, sort) = (SessionGrouping::Host, SessionSort::Manual);
        let groups = session_list(&all, by, sort, &[], &hosts);
        let view = |i: u32| members[i as usize].view;
        let mut sections: Vec<_> = groups
            .list
            .sections
            .into_iter()
            .map(|g| {
                let views: Vec<_> = g.rows.into_iter().map(view).collect();
                json!({"host":g.key,"name":g.label,"views":views})
            })
            .collect();
        for line in groups.remotes {
            let Some(section) = line.section else {
                continue;
            };
            let from = line.source.unwrap_or(line.anchor) as usize;
            let count = (line.state == ListingState::Known).then_some(line.others.len());
            let unsupported = members[from]
                .projection
                .as_ref()
                .is_some_and(|p| p.unsupported);
            sections[section as usize]["remote"] = json!({
                "view":members[from].view, "attempt":members[from].attempt,
                "generation":lists[from]["generation"],
                "state":state_name(line.state, unsupported), "count":count,
            });
        }
        (lists, sections)
    }

    fn publish(&mut self, sections: Vec<Value>) -> Option<Value> {
        if self.0 == sections {
            return None;
        }
        self.0.clone_from(&sections);
        Some(Value::Array(sections))
    }
}

/// Where a session stands in the list of a window.
pub struct Place<'a> {
    pub view: u64,
    /// The host by its identity, empty for this computer.
    pub host: &'a str,
    /// Its section is folded away.
    pub folded: bool,
}

/// The session to show when one goes: the next of the same host or the one before it, so that
/// whoever types on does not reach another machine. Without one there, it is the closest to be
/// seen in the list. `list` has the session that goes as well. None if it is the only one.
pub fn neighbor(list: &[Place], gone: u64) -> Option<u64> {
    let mut lines: Vec<_> = list.iter().collect();
    // A session that was opened just now can still stand between those of another host.
    lines.sort_by_key(|line| list.iter().position(|first| first.host == line.host));
    let at = lines.iter().position(|line| line.view == gone)?;
    let (before, after) = (&lines[..at], &lines[at + 1..]);
    let near = |fits: &dyn Fn(&Place) -> bool| {
        let mut near = after.iter().chain(before.iter().rev());
        near.find(|line| fits(line)).map(|line| line.view)
    };
    near(&|line| line.host == lines[at].host)
        .or_else(|| near(&|line| !line.folded))
        .or_else(|| near(&|_| true))
}

fn listed(m: &Member) -> ListedSession {
    let projection = m.projection.as_ref();
    ListedSession {
        host: m.host.clone(),
        row: SessionListRow {
            display_name: m.name.clone(),
            group: String::new(),
            target_key: m.target.clone(),
            path: None,
            directory_key: None,
            directory_label: None,
            started_at: m.view as i64,
            last_activity_at: 0,
        },
        epoch: m.epoch,
        changed: m.changed || projection.is_some_and(|p| p.connection.target_changed),
        destination: projection.map_or(Destination::Shell, |p| p.destination.clone()),
        catalog: projection.map(|p| tmux_catalog(&p.connection)),
    }
}

fn lists(members: &[Member], all: &[ListedSession], active: u64, management: bool) -> Vec<Value> {
    let front = members.iter().position(|m| m.view == active);
    let connection = |m: &Member| m.projection.as_ref().map(|p| p.connection.clone());
    let front_id = front.and_then(|i| connection(&members[i]));
    let front_id = front_id.as_ref().map(|c| c.scope.connection_id.as_str());
    let front = front.map(|i| i as u32);
    let peers: Vec<_> = members.iter().filter_map(connection).collect();
    let list = |(n, m): (usize, &Member)| {
        let Some(p) = &m.projection else {
            return Value::Null;
        };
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
                        members[index as usize].view
                    }
                };
                let token = token(key);
                if manage && p.can_manage && p.own_token.as_ref() == Some(&token) {
                    own_token = p.own_token.as_deref().unwrap_or_default();
                }
                items.push(json!({
                    "token":token, "name":row.name, "doing":row.doing.as_deref().unwrap_or(""),
                    "canManage":manage && p.can_manage, "windows":row.windows,
                    "elsewhere":place.elsewhere,
                    "ownClientsExcluded":row.clients > place.elsewhere,
                    "here":place.here, "front":place.front,
                    "selected":!place.here && p.remembered.as_ref() == Some(&row.name),
                    "landing":target,
                }));
            }
        }
        let creation = match landing(all, n as u32, None, front) {
            Landing::Undecided { index } => members[index as usize].view,
            _ => 0,
        };
        let can_create = manage && p.can_create;
        let default_name = match can_create {
            true => p.default_name(&all[n].row.display_name),
            false => String::new(),
        };
        json!({
            "canCreate":can_create, "defaultName":default_name, "landing":creation,
            "ownToken":own_token, "state":state_name(state, p.unsupported), "generation":p.generation,
            "busy":p.busy, "shell":p.shell && !all[n].changed, "ended":p.ended && !p.unsupported, "items":items,
        })
    };
    members.iter().enumerate().map(list).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(view: u64, host: &str, name: &str) -> Member {
        Member {
            view,
            host: host.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn closing_a_session_stays_on_its_host_and_else_goes_to_the_closest_in_sight() {
        // Folded sections in parentheses.
        let next = |list: &str, gone| {
            let places = list.split_whitespace().map(|line| {
                let folded = line.starts_with('(');
                let (host, view) = line.trim_matches(['(', ')']).split_once(':').unwrap();
                let view = view.parse().unwrap();
                Place { view, host, folded }
            });
            neighbor(&places.collect::<Vec<_>>(), gone)
        };
        let list = ":1 :2 :3 a:4 a:5 b:6";
        assert_eq!(next(list, 1), Some(2));
        assert_eq!(next(list, 2), Some(3));
        // The last of this computer goes to the one above it, not to a host.
        assert_eq!(next(list, 3), Some(2));
        assert_eq!(next(list, 4), Some(5));
        assert_eq!(next(list, 5), Some(4));
        assert_eq!(next(list, 6), Some(5));
        assert_eq!(next(":1 a:2 b:3", 2), Some(3));
        // What is folded away is not beside it, unless it is of the same host or all there is.
        assert_eq!(next(":1 a:2 (b:3) c:4", 2), Some(4));
        assert_eq!(next(":1 (a:2) b:3", 3), Some(1));
        assert_eq!(next(":1 (a:2) (a:3) b:4", 3), Some(2));
        assert_eq!(next("(:1) a:2 (b:3)", 2), Some(3));
        // Opened from the first shell and not placed by the host yet.
        assert_eq!(next(":1 a:3 :2", 1), Some(2));
        assert_eq!(next(":1 a:3 :2", 2), Some(1));
        assert_eq!(next(":1 a:3 :2", 3), Some(2));
        assert_eq!(next(":1", 1), None);
        assert_eq!(next(":1", 2), None);
    }

    #[test]
    fn a_section_keeps_its_place_until_its_last_session_has_gone() {
        let mut sections = Sections::default();
        let mut arrange = |members: &[(u64, &str, &str)]| {
            let members: Vec<_> = members.iter().map(|m| member(m.0, m.1, m.2)).collect();
            let (lists, changed) = sections.arrange(&members, 1, true);
            assert!(lists.iter().all(Value::is_null));
            changed.map(|sections| {
                let sections = sections.as_array().unwrap().iter();
                let line = |s: &Value| format!("{}:{}", s["name"].as_str().unwrap(), s["views"]);
                sections.map(line).collect::<Vec<_>>().join(" ")
            })
        };
        // Two hosts can have the same address, and one can be called like the other.
        let two = [(1, "", ""), (2, "a", "web"), (3, "b", "web")];
        assert_eq!(arrange(&two).unwrap(), ":[1] web:[2] web:[3]");
        assert_eq!(arrange(&two), None);
        let more = [
            (4, "b", "web"),
            (1, "", ""),
            (2, "a", "web"),
            (3, "b", "web"),
        ];
        assert_eq!(arrange(&more).unwrap(), ":[1] web:[2] web:[4,3]");
        let without = [(4, "b", "web"), (1, "", ""), (3, "b", "web")];
        assert_eq!(arrange(&without).unwrap(), ":[1] web:[4,3]");
        let again = [
            (5, "a", "db"),
            (4, "b", "web"),
            (1, "", ""),
            (3, "b", "web"),
        ];
        assert_eq!(arrange(&again).unwrap(), ":[1] web:[4,3] db:[5]");
        assert_eq!(arrange(&[]).unwrap(), "");
    }
}
