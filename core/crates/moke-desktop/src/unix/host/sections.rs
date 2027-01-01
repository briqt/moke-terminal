// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Where each session stands in the list of all.
use super::*;
use crate::{remote::Directory, session::list::Member};
use moke_domain::Destination;
use std::collections::BTreeSet;

/// Tab boundaries and the active remote session affect grouping even
/// when the flat list of members has not changed.
#[derive(PartialEq, Eq)]
pub(super) struct Grouped {
    revision: u64,
    active: u64,
    members: Vec<Member>,
    hidden: Vec<Member>,
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    fn member(&self, view: u64, directory: &Directory) -> Option<Member> {
        let sections = &self.sections;
        let named = |id: &str| {
            directory
                .label(id)
                .or_else(|| sections.name(id))
                .map(str::to_owned)
        };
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
        #[cfg(test)]
        self.assert_members();
        self.arrange_live();
    }

    pub(super) fn arrange_live(&mut self) {
        let directory = self.desktop.catalog.directory();
        let names = directory.borrow();
        let members: Vec<_> = crate::layout::ordered_views(&self.workspace, self.live_views())
            .into_iter()
            .filter_map(|id| self.member(id, &names))
            .collect();
        let hidden: Vec<_> = self
            .hidden
            .keys()
            .filter_map(|&id| self.member(id, &names))
            .collect();
        drop(names);
        let next = Grouped {
            revision: self.workspace.revision(),
            active: self.current.view,
            members,
            hidden,
        };
        if self.grouped.as_ref() == Some(&next) {
            self.send_tabs();
            return;
        }
        #[cfg(test)]
        {
            self.arrangements += 1;
        }
        let Ok((lists, sections)) = crate::layout::arrange(
            &mut self.workspace,
            &mut self.layout.selected,
            &mut self.sections,
            &next.members,
            next.active,
            true,
        ) else {
            debug_assert!(false, "a live tab must have one member for every pane");
            return;
        };
        self.send_tabs();
        let visible = next.members.iter().zip(lists);
        for (member, list) in visible.chain(next.hidden.iter().map(|m| (m, Value::Null))) {
            let Some(pane) = self.panes.get_mut(&member.view) else {
                continue;
            };
            pane.list = list;
            let Some(projection) = &member.projection else {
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
            pane.remote_name.clone_from(&projection.name);
            pane.row.pane.clone_from(&projection.pane);
        }
        self.grouped = Some(next);
        if let Some(sections) = sections {
            self.shared.events.notify(0, "sections", sections);
        }
    }

    fn live_views(&self) -> BTreeSet<u64> {
        self.panes
            .keys()
            .chain(self.starting.keys())
            .chain(self.failed.keys())
            .copied()
            .chain(self.choices.values().filter_map(|c| c.provisional()))
            .filter(|id| !self.hidden.contains_key(id))
            .collect()
    }

    #[cfg(test)]
    pub(super) fn assert_members(&self) {
        let listed = self.live_views();
        let mut tree = BTreeSet::new();
        for view in self.workspace.tabs().iter().flat_map(|t| t.panes()) {
            assert!(tree.insert(view), "duplicate pane {view}");
        }
        assert_eq!(listed, tree);
        assert_eq!(
            self.workspace.hidden().collect::<BTreeSet<_>>(),
            self.hidden.keys().copied().collect()
        );
    }
}
