// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::remote::Catalog;

pub struct Initial {
    pub pane: Pane,
    pub card: Option<Value>,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Start,
    OnSelect,
    Manual,
}

impl Window {
    /// Build the entire list without connecting to any of its destinations.
    pub async fn startup(self, catalog: &Catalog) -> Vec<Initial> {
        let listing = self.listing(catalog).await;
        let active = self.active;
        self.initial(listing.as_ref(), |index| index == active)
    }

    pub(super) async fn listing(&self, catalog: &Catalog) -> Option<Value> {
        if self.tabs.iter().any(|p| matches!(p.open, Open::Host(_))) {
            let config = self
                .tabs
                .iter()
                .any(|p| matches!(&p.open, Open::Host(h) if h.source == "config"));
            crate::restore::listing(catalog, config).await
        } else {
            None
        }
    }

    pub(super) fn initial(
        self,
        listing: Option<&Value>,
        visible: impl Fn(usize) -> bool,
    ) -> Vec<Initial> {
        self.tabs
            .into_iter()
            .enumerate()
            .map(|(index, pane)| {
                let (card, action) = match &pane.open {
                    Open::Shell(id) => (
                        None,
                        if id.starts_with("manual:") {
                            Action::Manual
                        } else {
                            Action::Start
                        },
                    ),
                    Open::Host(h) => (
                        listing.and_then(|l| h.display_card(l)),
                        if visible(index) {
                            Action::Start
                        } else {
                            Action::OnSelect
                        },
                    ),
                };
                Initial { pane, card, action }
            })
            .collect()
    }

    pub fn ordered(active: u64, rows: impl IntoIterator<Item = (u64, Pane)>) -> Self {
        let mut window = Self::default();
        for (id, pane) in rows {
            if active == id {
                window.active = window.tabs.len();
            }
            window.tabs.push(pane);
        }
        window
    }
}

impl Pane {
    pub fn snapshot(
        previous: Option<&Self>,
        link: Option<&Link>,
        shell: Option<&str>,
        title: &str,
        dir: &str,
    ) -> Option<Self> {
        let open = match (link, previous) {
            (Some(link), _) => Open::Host(Remote::capture(link)),
            (None, Some(old)) => old.open.clone(),
            _ => Open::Shell(shell.filter(|s| !s.is_empty())?.to_owned()),
        };
        let dir = if matches!(open, Open::Shell(_)) && !dir.chars().any(char::is_control) {
            dir.into()
        } else {
            String::new()
        };
        Some(Self {
            open,
            title: title.into(),
            dir,
        })
    }
}
