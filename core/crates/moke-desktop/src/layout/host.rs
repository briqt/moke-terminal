// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The desktop hosts own sessions. The workspace owns their positions.
use crate::layout::{self, Change, Workspace};
use crate::session::list::{Member, Place, Sections};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub fn change(
    workspace: &mut Workspace,
    selected: &mut Option<u64>,
    sections: &Sections,
    change: Change,
    folded: &Value,
) -> Result<Value, &'static str> {
    let removing = matches!(change, Change::Close { .. } | Change::Remove(_));
    let places = if removing {
        sections
            .last()
            .iter()
            .flat_map(|s| {
                let host = s["host"].as_str().unwrap_or("");
                let folded = folded
                    .as_array()
                    .is_some_and(|v| v.iter().any(|h| h == host));
                s["views"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                    .map(move |view| Place { view, host, folded })
            })
            .collect()
    } else {
        Vec::new()
    };
    let rev = workspace.revision();
    let out = workspace
        .apply(rev, *selected, change, &places)
        .map_err(|e| match e {
            layout::Error::Last => "last",
            layout::Error::Missing => "missing",
            layout::Error::Expired => "expired",
            layout::Error::Duplicate => "already_open",
            _ => "invalid",
        })?;
    *selected = out.current;
    // Exit and hidden precede the next coalesced snapshot. Only a
    // surviving sibling takes precedence over the UI's folded order.
    Ok(if removing {
        json!({"tabClosed":out.tab_closed,"current":out.current,"recipients":out.recipients})
    } else {
        Value::Null
    })
}

/// The first grid is derived from the same measured frame that admitted the split.
pub fn split(
    workspace: &mut Workspace,
    selected: &mut Option<u64>,
    view: u64,
    args: &Value,
) -> Result<moke_vt::Size, layout::Error> {
    let (revision, change) = layout::split_request(args, view)?;
    let Change::Split { frame, .. } = change else {
        unreachable!()
    };
    let cell = layout::size(&args["cell"])?;
    let chrome = layout::size(&args["chrome"])?;
    let cell_width = u16::try_from(cell.width).map_err(|_| layout::Error::Invalid)?;
    let cell_height = u16::try_from(cell.height).map_err(|_| layout::Error::Invalid)?;
    let out = workspace.apply(revision, *selected, change, &[])?;
    *selected = out.current;
    let tab = workspace.tab(view).ok_or(layout::Error::Missing)?;
    let geometry = frame.view(tab);
    let (_, rect) = geometry
        .panes()
        .iter()
        .find(|(id, _)| *id == view)
        .ok_or(layout::Error::Missing)?;
    Ok(moke_vt::Size {
        cols: (rect.width().saturating_sub(chrome.width) / cell.width).clamp(2, 1024) as u16,
        rows: (rect.height().saturating_sub(chrome.height) / cell.height).clamp(2, 1024) as u16,
        cell_width,
        cell_height,
    })
}

/// Preserve tree order when several rows can satisfy the same remote
/// selection. Include unplaced sessions so membership repair can see them.
pub fn ordered_views(workspace: &Workspace, mut live: BTreeSet<u64>) -> Vec<u64> {
    let mut views: Vec<_> = workspace
        .tabs()
        .iter()
        .flat_map(|t| t.panes())
        .filter(|id| live.remove(id))
        .collect();
    views.extend(live);
    views
}

/// The supplied members are the actual rows, excluding undo slots and previews.
pub fn arrange(
    workspace: &mut Workspace,
    selected: &mut Option<u64>,
    sections: &mut Sections,
    members: &[Member],
    active: u64,
    management: bool,
) -> Result<(Vec<Value>, Option<Value>), layout::Error> {
    if let Ok(groups) = sections.arrange_tabs(workspace, members, active, management) {
        return Ok(groups);
    }
    // Repair only the missing and surplus slots. Never retire a session
    // or reconstruct a surviving tab to repair a list.
    let preferred = *selected;
    let mut live: BTreeSet<_> = members.iter().map(|m| m.view).collect();
    let gone: Vec<_> = workspace
        .tabs()
        .iter()
        .flat_map(|t| t.panes())
        .filter(|id| !live.remove(id))
        .collect();
    for view in gone {
        *selected = workspace
            .apply(workspace.revision(), *selected, Change::Remove(view), &[])?
            .current;
    }
    for view in live {
        let change = if workspace.hidden().any(|v| v == view) {
            Change::Reopen(view)
        } else {
            Change::Open { view, after: None }
        };
        *selected = workspace
            .apply(workspace.revision(), *selected, change, &[])?
            .current;
    }
    if let Some(id) = preferred
        && let Some(tab) = workspace.tab(id)
    {
        *selected = Some(tab.visible(Some(id)));
    }
    sections.arrange_tabs(workspace, members, active, management)
}
