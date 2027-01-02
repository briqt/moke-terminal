// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drag previews carry the exact command that was measured, never a new
//! tree. The owner checks the workspace revision and recomputes the edit.
use super::*;
use moke_domain::split::Metrics;
use std::collections::BTreeMap;

fn metrics(scale: f64) -> Result<Metrics> {
    Metrics::new(scale, Size::default(), Size::default()).ok_or(Error::Invalid)
}

pub fn started(start: Point, point: Point, scale: f64) -> bool {
    metrics(scale).is_ok_and(|m| m.drag_started(start, point))
}

pub fn whole_tab(members: usize, folded: bool) -> bool {
    members == 1 || folded
}

pub(super) fn start_query(q: &Value) -> Result<Value> {
    let source = query::tree(&q["source"])?;
    if !source.contains(id(&q["view"])?) {
        return Err(Error::Missing);
    }
    let m = metrics(q["scale"].as_f64().ok_or(Error::Invalid)?)?;
    let started = m.drag_started(query::point(&q["start"])?, query::point(&q["point"])?);
    let tab = whole_tab(source.panes().len(), q["folded"] == true);
    Ok(json!({"started":started,"drag":if tab{"tab"}else{"pane"}}))
}

pub(super) fn decorate(q: &Value, mut reply: Value) -> Result<Value> {
    if q["ask"] != "hit" || q.get("revision").is_none() {
        return Ok(reply);
    }
    let zh = q["zh"] == true;
    if reply["code"] == "noSpace" {
        reply["hint"] = if zh {
            "空间不足"
        } else {
            "Not enough space"
        }
        .into();
        return Ok(reply);
    }
    if reply.get("highlight").is_none() {
        return Ok(reply);
    }
    let target = id(&reply["action"]["target"])?;
    let title = q["titles"][target.to_string()]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(if zh { "此窗格" } else { "this pane" });
    let side = reply["action"]["zone"].as_str().ok_or(Error::Invalid)?;
    let (hint, done) = match (side, zh) {
        ("left", true) => ("在左侧拆分".to_owned(), format!("已移到 {title} 左侧")),
        ("right", true) => ("在右侧拆分".to_owned(), format!("已移到 {title} 右侧")),
        ("top", true) => ("在上方拆分".to_owned(), format!("已移到 {title} 上方")),
        ("bottom", true) => ("在下方拆分".to_owned(), format!("已移到 {title} 下方")),
        ("center", true) => (format!("与 {title} 对调"), format!("已与 {title} 对调")),
        ("left", false) => (
            "Split left".to_owned(),
            format!("Moved to the left of {title}"),
        ),
        ("right", false) => (
            "Split right".to_owned(),
            format!("Moved to the right of {title}"),
        ),
        ("top", false) => ("Split above".to_owned(), format!("Moved above {title}")),
        ("bottom", false) => ("Split below".to_owned(), format!("Moved below {title}")),
        ("center", false) => (
            format!("Swap with {title}"),
            format!("Swapped with {title}"),
        ),
        _ => return Err(Error::Invalid),
    };
    let kind = if side == "center" {
        "swap"
    } else if q["drag"] == "tab" {
        "merge"
    } else {
        "move"
    };
    let area = reply.get("bounds").unwrap_or(&q["bounds"]);
    let command = json!({"op":"layout","kind":kind,"revision":revision(q)?,"view":id(&q["view"])?,
        "target":target,"side":side,"bounds":area,"scale":q["scale"],"cell":q["cell"],"chrome":q["chrome"]});
    reply["command"] = command;
    reply["hint"] = hint.into();
    reply["done"] = done.into();
    Ok(reply)
}

/// A row without a box is inside a folded block or host group. All views
/// still contribute their actual host identity to the projected grouping.
#[derive(serde::Deserialize)]
pub struct Row {
    pub view: u64,
    pub host: String,
    pub name: String,
    pub span: Option<[i32; 2]>,
}

#[derive(serde::Deserialize)]
pub struct Group {
    pub host: String,
    pub name: String,
    pub header: [i32; 2],
    pub folded: bool,
}

pub struct Sidebar<'a> {
    pub tabs: &'a [Layout],
    pub rows: &'a [Row],
    pub groups: &'a [Group],
    pub bounds: Rect,
    pub scale: f64,
    pub zh: bool,
}

#[derive(Debug, PartialEq)]
pub struct Insertion {
    pub at: usize,
    pub line: Rect,
    pub hint: String,
    pub done: String,
}

impl Sidebar<'_> {
    pub fn insertion(&self, view: u64, point: Point) -> Option<Insertion> {
        if !self.bounds.contains(point) {
            return None;
        }
        let m = metrics(self.scale).ok()?;
        // The entire scroll viewport is a detach target. The group under
        // the pointer is determined by its heading, not by the distance
        // to the snapped line or the original host of a nested pane.
        let over = self
            .groups
            .iter()
            .rev()
            .find(|g| g.header[0] <= point.y)
            .or_else(|| self.groups.first())?;

        let source = self.rows.iter().find(|row| row.view == view)?;
        let mut tabs = self.tabs.to_vec();
        let origin = tabs.iter_mut().find(|t| t.contains(view))?;
        *origin = origin.close(view)?;
        // Project one detach at the end. The other tabs keep their order,
        // so each surviving neighbor gives us a possible insertion index.
        tabs.push(Layout::single(view));
        let hosts = self
            .rows
            .iter()
            .map(|r| (r.view, r.host.as_str()))
            .collect::<BTreeMap<_, _>>();
        if hosts.len() != self.rows.len() {
            return None;
        }
        let prior = self.groups.iter().map(|g| g.host.as_str());
        let order = crate::list::grouped_tabs(&tabs, hosts, prior).ok()?;
        let index = order
            .groups
            .iter()
            .position(|(host, _)| *host == source.host)?;
        let members = &order.groups[index].1;
        let group = self.groups.iter().find(|g| g.host == source.host);
        let visible = self
            .rows
            .iter()
            .filter_map(|r| Some((r.view, r.span?)))
            .collect::<BTreeMap<_, _>>();
        let end = self
            .groups
            .iter()
            .map(|g| g.header[1])
            .chain(visible.values().map(|s| s[1]))
            .max()?;
        let mut slots = Vec::new();
        let mut after = tabs.len() - 1;
        for (at, tab) in tabs[..tabs.len() - 1].iter().enumerate() {
            let ids = tab.panes();
            if !members.contains(&ids[0]) {
                continue;
            }
            after = at + 1;
            let mut spans = ids.iter().filter_map(|k| visible.get(k));
            if let Some(first) = spans.next() {
                let bottom = spans.next_back().unwrap_or(first)[1];
                slots.push((first[0], at));
                slots.push((bottom, after));
            }
        }
        if slots.is_empty() {
            let y = group.map_or(end, |g| g.header[1]);
            slots.push((y, after));
        }
        let (y, at) = slots
            .into_iter()
            .min_by_key(|&(y, _)| point.y.abs_diff(y))?;
        let y = y.clamp(self.bounds.top, self.bounds.bottom);
        let stroke = i32::try_from(m.divider).ok()?;
        let line = Rect {
            top: y.saturating_sub(stroke).max(self.bounds.top),
            bottom: y.saturating_add(stroke).min(self.bounds.bottom),
            ..self.bounds
        };
        let name = group.map_or(&source.name, |g| &g.name);
        let snapped = over.host != source.host;
        let (hint, done) = match (self.zh, snapped) {
            (true, true) => (format!("拆到「{name}」组"), format!("已拆到「{name}」组")),
            (true, false) => ("拆成独立标签".into(), "已拆成独立标签".into()),
            (false, true) => (
                format!("New tab in {name}"),
                format!("Moved to a new tab in {name}"),
            ),
            (false, false) => ("Move to a new tab".into(), "Moved to a new tab".into()),
        };
        Some(Insertion {
            at,
            line,
            hint,
            done,
        })
    }
}

pub(super) fn sidebar_query(q: &Value) -> Result<Value> {
    if q["drag"] != "pane" {
        return Err(Error::Unchanged);
    }
    let tabs = q["tabs"]
        .as_array()
        .ok_or(Error::Invalid)?
        .iter()
        .map(query::tree)
        .collect::<Result<Vec<_>>>()?;
    let rows: Vec<Row> = serde_json::from_value(q["rows"].clone()).map_err(|_| Error::Invalid)?;
    let groups: Vec<Group> =
        serde_json::from_value(q["groups"].clone()).map_err(|_| Error::Invalid)?;
    let sidebar = Sidebar {
        tabs: &tabs,
        rows: &rows,
        groups: &groups,
        bounds: bounds(q)?,
        scale: q["scale"].as_f64().ok_or(Error::Invalid)?,
        zh: q["zh"] == true,
    };
    let view = id(&q["view"])?;
    let insert = sidebar
        .insertion(view, query::point(&q["point"])?)
        .ok_or(Error::Unchanged)?;
    let r = insert.line;
    Ok(
        json!({"line":[r.left,r.top,r.right,r.bottom],"hint":insert.hint,"done":insert.done,
        "command":{"op":"layout","kind":"detach","view":view,"at":insert.at,"revision":revision(q)?}}),
    )
}
