// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Keep one ordinary window row per destination, in Layout::panes order.
//! The optional top-level "splits" field groups those rows. Older readers
//! ignore it and recover all destinations as independent tabs. The existing
//! active index remains the focused row in that same flat list.

use super::{Axis, Layout, MAX_DEPTH, MAX_ROWS, Node, PaneId, Part, TOTAL, members};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    Unsupported,
    Malformed,
}

/// No runtime identifiers are persisted. Keep the window's byte limit and
/// ordinary row fields (including focus and zoom) unchanged.
pub fn save(tabs: &[Layout]) -> Result<Option<Value>, Invalid> {
    let ids = members(tabs).ok_or(Invalid::Malformed)?;
    if ids.len() > MAX_ROWS {
        return Err(Invalid::Unsupported);
    }
    if ids.len() == tabs.len() {
        return Ok(None);
    }
    let rows: BTreeMap<_, _> = tabs
        .iter()
        .flat_map(Layout::panes)
        .enumerate()
        .map(|(i, id)| (id, i as u64))
        .collect();
    let groups: Vec<_> = tabs.iter().map(|t| t.remap(|id| rows[&id])).collect();
    Ok(Some(json!({"v": 1, "tabs": groups})))
}

/// Supply one fresh ID per original row, or None only for a destination
/// definitively omitted. An unavailable service is still a pane.
///
/// Missing or null grouping means one tab per surviving row. For valid
/// destination rows, handle [Invalid::Malformed] by discarding only the
/// grouping and retrying with `restore(None, rows)`. On [Invalid::Unsupported],
/// preserve the record without rewriting it.
pub fn restore(saved: Option<&Value>, rows: &[Option<PaneId>]) -> Result<Vec<Layout>, Invalid> {
    if rows.len() > MAX_ROWS {
        return Err(Invalid::Malformed);
    }
    let mut seen = BTreeSet::new();
    if !rows.iter().flatten().all(|id| seen.insert(*id)) {
        return Err(Invalid::Malformed);
    }
    let Some(saved) = saved.filter(|v| !v.is_null()) else {
        return Ok(rows.iter().flatten().copied().map(Layout::single).collect());
    };
    if saved["v"].as_i64().ok_or(Invalid::Malformed)? != 1 {
        return Err(Invalid::Unsupported);
    }
    let tabs = saved["tabs"].as_array().ok_or(Invalid::Malformed)?;
    if tabs.is_empty() || tabs.len() > rows.len() {
        return Err(Invalid::Malformed);
    }
    let mut result = Vec::new();
    let mut cursor = 0;
    for tab in tabs {
        let start = cursor;
        let root = read_node(&tab["root"], None, 0, &mut cursor)?;
        let zoom = reference(&tab["zoom"])?;
        if cursor > rows.len() || zoom.is_some_and(|id| cursor == start + 1 || !root.contains(id)) {
            return Err(Invalid::Malformed);
        }
        let mut layout = Some(Layout { root, zoom });
        for (i, row) in rows.iter().enumerate().take(cursor).skip(start) {
            if row.is_none() {
                layout = layout.and_then(|t| t.close(i as u64));
            }
        }
        if let Some(tab) = layout {
            let zoom = zoom.filter(|&id| tab.root.contains(id));
            result.push(tab.zoom(zoom).remap(|id| rows[id as usize].unwrap()));
        }
    }
    if cursor != rows.len() {
        return Err(Invalid::Malformed);
    }
    Ok(result)
}

fn reference(value: &Value) -> Result<Option<PaneId>, Invalid> {
    if value.is_null() {
        Ok(None)
    } else {
        value.as_u64().map(Some).ok_or(Invalid::Malformed)
    }
}

// Bound recursion before descending, even when given a programmatically built
// value. Each row must appear exactly once in order, including omitted rows.
fn read_node(
    value: &Value,
    parent: Option<Axis>,
    depth: usize,
    cursor: &mut usize,
) -> Result<Node, Invalid> {
    if value.as_object().is_none_or(|v| v.len() != 1) || *cursor >= MAX_ROWS {
        return Err(Invalid::Malformed);
    }
    if let Some(id) = value["pane"].as_u64() {
        if id != *cursor as u64 {
            return Err(Invalid::Malformed);
        }
        *cursor += 1;
        return Ok(Node::Pane(id));
    }
    let split = &value["split"];
    let axis = match split["axis"].as_str() {
        Some("row") => Axis::Row,
        Some("column") => Axis::Column,
        _ => return Err(Invalid::Malformed),
    };
    let entries = split["parts"].as_array().ok_or(Invalid::Malformed)?;
    if parent == Some(axis) || depth >= MAX_DEPTH || !(2..=MAX_ROWS).contains(&entries.len()) {
        return Err(Invalid::Malformed);
    }
    let mut remaining = TOTAL;
    let mut parts = Vec::new();
    for part in entries {
        let weight = part["weight"]
            .as_u64()
            .filter(|&n| n > 0 && n <= remaining)
            .ok_or(Invalid::Malformed)?;
        remaining -= weight;
        let from = reference(&part["from"])?;
        let node = read_node(&part["node"], Some(axis), depth + 1, cursor)?;
        parts.push(Part { weight, from, node });
    }
    if remaining != 0
        || parts.iter().any(|part| {
            part.from.is_some_and(|id| {
                part.node.contains(id) || !parts.iter().any(|p| p.node.contains(id))
            })
        })
    {
        return Err(Invalid::Malformed);
    }
    Ok(Node::Split { axis, parts })
}
