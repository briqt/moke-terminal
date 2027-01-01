// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::split::{Drag, DropResult, View};

fn tree(value: &Value) -> Result<Layout> {
    let tree = Layout::from_value(value).map_err(|_| Error::Invalid)?;
    if tree.panes().into_iter().any(|id| !valid_view(id)) {
        return Err(Error::Invalid);
    }
    Ok(tree)
}

fn rect(r: Rect) -> Value {
    json!([r.left, r.top, r.right, r.bottom])
}

fn point(value: &Value) -> Result<Point> {
    let [x, y] = array(value)?;
    Ok(Point {
        x: coordinate(x)?,
        y: coordinate(y)?,
    })
}

fn geometry(view: &View<'_>) -> Value {
    let panes: Vec<_> = view
        .panes()
        .iter()
        .map(|(id, r)| json!({"view":id,"rect":rect(*r)}))
        .collect();
    let dividers: Vec<_> = view
        .dividers()
        .iter()
        .map(|d| json!({"axis":d.axis,"rect":rect(d.rect)}))
        .collect();
    json!({"panes":panes,"dividers":dividers})
}

fn action_value(action: Action) -> Value {
    let zone = match action.zone {
        Zone::Center => "center",
        Zone::Edge(Side::Left) => "left",
        Zone::Edge(Side::Right) => "right",
        Zone::Edge(Side::Top) => "top",
        Zone::Edge(Side::Bottom) => "bottom",
    };
    json!({"target":action.target,"zone":zone})
}

fn action(value: &Value) -> Result<Action> {
    let zone = if value["zone"] == "center" {
        Zone::Center
    } else {
        Zone::Edge(side(&value["zone"])?)
    };
    Ok(Action {
        target: id(&value["target"])?,
        zone,
    })
}

fn preview(value: &Value, target: &Layout, view: &View<'_>) -> Result<Value> {
    let origin = value
        .get("source")
        .filter(|v| !v.is_null())
        .map(tree)
        .transpose()?;
    let pane = id(&value["view"])?;
    if let Some(from) = &origin {
        if !from.contains(pane) || from.panes().iter().any(|&p| target.contains(p)) {
            return Err(Error::Invalid);
        }
    } else if !target.contains(pane) {
        return Err(Error::Missing);
    }
    let drag = match (value["drag"].as_str(), origin.as_ref()) {
        (Some("pane"), None) => Drag::Pane(pane),
        (Some("pane"), Some(tab)) => Drag::FromTab { tab, pane },
        (Some("tab"), Some(tab)) => Drag::Tab(tab),
        _ => return Err(Error::Invalid),
    };
    let result = if value["ask"] == "hit" {
        let previous = value
            .get("previous")
            .filter(|v| !v.is_null())
            .map(action)
            .transpose()?;
        view.hit(drag, point(&value["point"])?, previous)
    } else {
        let at = action(value)?;
        if !target.contains(at.target) {
            return Err(Error::Missing);
        }
        view.preview(drag, at)
    };
    Ok(match result {
        DropResult::Change {
            action, highlight, ..
        } => json!({"action":action_value(action),"highlight":rect(highlight)}),
        DropResult::Unchanged => failure(Error::Unchanged),
        DropResult::NoSpace(action) => json!({"code":"noSpace","action":action_value(action)}),
    })
}

fn answer(value: &Value) -> Result<Value> {
    if value["ask"] == "members" {
        let mut tabs = Vec::new();
        for input in value["tabs"].as_array().ok_or(Error::Invalid)? {
            let layout = tree(input)?;
            tabs.push(json!({"views":layout.panes(), "zoom":layout.zoomed()}));
        }
        return Ok(json!({"tabs":tabs}));
    }
    let layout = tree(&value["tree"])?;
    let frame = frame(value)?;
    let view = frame.view(&layout);
    match value["ask"].as_str() {
        Some("geometry") => Ok(geometry(&view)),
        Some("divider") => Ok(json!({"divider":view.divider_at(point(&value["point"])?) })),
        Some("neighbor") => {
            let pane = id(&value["view"])?;
            if !layout.contains(pane) {
                return Err(Error::Missing);
            }
            Ok(json!({"view":view.neighbor(pane,side(&value["side"])?) }))
        }
        Some("hit" | "place") => preview(value, &layout, &view),
        Some("resize" | "equalizePair") => {
            let i = index(&value["divider"])?;
            if i >= view.dividers().len() {
                return Err(Error::Invalid);
            }
            let tree = if value["ask"] == "resize" {
                view.resize(i, delta(value)?)
            } else {
                view.equalize_pair(i)
            };
            Ok(geometry(&frame.view(&tree)))
        }
        _ => Err(Error::Invalid),
    }
}

/// Stateless UI query. For membership pass the entire tabs array without
/// measurements. For geometry pass a single tree from that array and
/// physical client measurements. Divider indices refer to this exact view.
pub fn query(value: &Value) -> Value {
    answer(value).unwrap_or_else(failure)
}
