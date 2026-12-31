// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where each session stands in the list of all.
use super::*;
use crate::{
    remote::Directory,
    session::list::{Member, Sections},
};
use moke_domain::Destination;

/// The views in the order they are listed, and the sections made of them.
#[derive(Default)]
pub(super) struct Order {
    views: Vec<u64>,
    sections: Sections,
}

impl Order {
    pub(super) fn listed(&self) -> impl Iterator<Item = u64> + '_ {
        self.sections.last().iter()
            .flat_map(|s| s["views"].as_array().into_iter().flatten())
            .filter_map(Value::as_u64)
    }

    /// Another session stands behind the one it was opened from.
    pub fn follow(&mut self, view: u64, after: Option<u64>) {
        let at = after.and_then(|after| self.views.iter().position(|v| *v == after));
        let at = at.map_or(self.views.len(), |i| i + 1);
        self.views.insert(at, view);
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    fn member(&self, view: u64, directory: &Directory) -> Option<Member> {
        let sections = &self.order.sections;
        let named = |id: &str| directory.label(id).or_else(|| sections.name(id)).map(str::to_owned);
        // One that isn't open yet, or never got that far, is known by the host it was meant for.
        let Some(pane) = self.panes.get(&view) else {
            let starting = self.starting.get(&view).map(|s| &s.reference);
            let reference = starting.or_else(|| self.failed.get(&view));
            let field = |key: &str| reference.and_then(|r| r[key].as_str());
            let host = match reference {
                Some(_) => field("id").unwrap_or_default().to_owned(),
                None => self.chosen_host(view)?,
            };
            let name = named(&host).or_else(|| field("name").map(str::to_owned));
            return Some(Member {
                view,
                name: name.unwrap_or_default(),
                host,
                changed: true,
                ..Default::default()
            });
        };
        let Some((login, link)) = &pane.remote else {
            return Some(Member {
                view,
                ..Default::default()
            });
        };
        let host = &login.host.target.host;
        let name = named(&host.id).unwrap_or_else(|| host.endpoint.address.clone());
        let known = |link: &Arc<Link>| {
            let ready = pane.stage == Stage::Ready;
            link.project(!pane.stage.terminal(), ready)
        };
        Some(Member {
            view,
            host: host.id.clone(),
            name,
            target: link.scope.target_stamp.clone(),
            epoch: login.host.epoch as i64,
            changed: directory.changed(&login.host),
            attempt: Some(pane.attempt),
            projection: Some(link).filter(|l| l.enabled).map(known),
        })
    }

    /// Puts every session in its section, and gives each what can be done with the remote
    /// sessions of its host.
    pub(super) fn arrange(&mut self) {
        let directory = self.desktop.catalog.directory().borrow().clone();
        let mut last: Vec<_> = self.panes.keys().copied().collect();
        last.retain(|view| !self.order.views.contains(view));
        last.sort_unstable();
        self.order.views.extend(last);
        // One that was closed keeps its place as long as it can come back.
        let (mut views, mut members, mut hidden) = (vec![], vec![], vec![]);
        for view in std::mem::take(&mut self.order.views) {
            if let Some(member) = self.member(view, &directory) {
                views.push(view);
                if self.hidden.contains_key(&view) {
                    hidden.push(member);
                } else {
                    members.push(member);
                }
            }
        }
        self.order.views = views;
        let sections = &mut self.order.sections;
        let (lists, sections) = sections.arrange(&members, self.current.view, true);
        let visible = members.into_iter().zip(lists);
        for (member, list) in visible.chain(hidden.into_iter().map(|m| (m, Value::Null))) {
            let Some(pane) = self.panes.get_mut(&member.view) else {
                continue;
            };
            pane.list = list;
            let Some(projection) = member.projection else {
                continue;
            };
            let destination = match projection.destination {
                Destination::Undecided => "pending",
                Destination::Shell => "shell",
                Destination::Remote { .. } => "remote",
            };
            pane.status.changed |= pane.destination != destination
                || pane.remote_name != projection.name
                || pane.row.pane != projection.pane;
            pane.destination = destination;
            pane.remote_name = projection.name;
            pane.row.pane = projection.pane;
        }
        if let Some(sections) = sections {
            self.shared.events.notify(0, "sections", sections);
        }
    }
}
