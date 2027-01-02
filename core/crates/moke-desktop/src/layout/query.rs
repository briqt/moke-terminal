// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::split::{Drag, DropResult, View};

pub(super) fn tree(value: &Value) -> Result<Layout> {
    let tree = Layout::from_value(value).map_err(|_| Error::Invalid)?;
    if tree.panes().into_iter().any(|id| !valid_view(id)) {
        return Err(Error::Invalid);
    }
    Ok(tree)
}

fn rect(r: Rect) -> Value {
    json!([r.left, r.top, r.right, r.bottom])
}

pub(super) fn point(value: &Value) -> Result<Point> {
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

fn preview(value: &Value, target: &Layout, view: &View<'_>) -> Result<DropResult> {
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
    Ok(result)
}

fn drop_reply(result: DropResult) -> Value {
    match result {
        DropResult::Change {
            action, highlight, ..
        } => json!({"action":action_value(action),"highlight":rect(highlight)}),
        DropResult::Unchanged => failure(Error::Unchanged),
        DropResult::NoSpace(action) => json!({"code":"noSpace","action":action_value(action)}),
    }
}

/// The input bounds are the content below the system toolbar. With a
/// strip, extend them upward for the titles hosted by the toolbar. Use the
/// returned bounds for the corresponding layout or open command.
struct Titles {
    content: Rect,
    extended: Rect,
    scale: f64,
}

impl Titles {
    fn new(v: &Value) -> Result<Self> {
        let content = bounds(v)?;
        let height = coordinate(&v["strip"])?;
        // A toolbar that floats over the content contributes zero height.
        if height < 0 {
            return Err(Error::Invalid);
        }
        let top = content.top.checked_sub(height).ok_or(Error::Invalid)?;
        Ok(Self {
            content,
            extended: Rect { top, ..content },
            scale: v["scale"].as_f64().ok_or(Error::Invalid)?,
        })
    }

    fn for_layout(&self, view: &View<'_>) -> Rect {
        if view.panes().iter().any(|(_, r)| {
            r.right == self.extended.right
                && r.top == self.extended.top
                && f64::from(r.width()) < 290.0 * self.scale
        }) {
            self.content
        } else {
            self.extended
        }
    }

    fn geometry(&self, value: &Value, layout: &Layout) -> Result<Value> {
        let frame = measured(value, self.extended)?;
        let area = self.for_layout(&frame.view(layout));
        let mut result = geometry(&measured(value, area)?.view(layout));
        result["bounds"] = rect(area);
        Ok(result)
    }
}

fn answer(value: &Value) -> Result<Value> {
    match value["ask"].as_str() {
        Some("dragStart") => return drag::start_query(value),
        Some("dragSidebar") => return drag::sidebar_query(value),
        Some("paneButtons") => return titles::buttons(value),
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        Some("files") => {
            return crate::file_panel::presentation::query(value).ok_or(Error::Invalid);
        }
        Some("paneTitle") => return titles::header(value),
        Some("tabRows") => return titles::rows(value),
        _ => {}
    }
    if value["ask"] == "members" {
        let mut tabs = Vec::new();
        for input in value["tabs"].as_array().ok_or(Error::Invalid)? {
            let layout = tree(input)?;
            tabs.push(json!({"views":layout.panes(), "zoom":layout.zoomed()}));
        }
        return Ok(json!({"tabs":tabs}));
    }
    let mut layout = tree(&value["tree"])?;
    if value["includeCovered"] == true {
        layout = layout.zoom(None);
    }
    let titles = value.get("strip").map(|_| Titles::new(value)).transpose()?;
    let frame = if let Some(t) = &titles {
        let extended = measured(value, t.extended)?;
        if matches!(value["ask"].as_str(), Some("place" | "hit")) {
            // Pick the target in the visible tree. Only then decide whether
            // the resulting top row can still share the system toolbar.
            let place;
            let request = if value["ask"] == "hit" {
                let visible = measured(value, t.for_layout(&extended.view(&layout)))?;
                let at = match preview(value, &layout, &visible.view(&layout))? {
                    DropResult::Change { action, .. } | DropResult::NoSpace(action) => action,
                    DropResult::Unchanged => return Ok(failure(Error::Unchanged)),
                };
                let mut q = value.clone();
                q["ask"] = "place".into();
                q.as_object_mut()
                    .unwrap()
                    .extend(action_value(at).as_object().unwrap().clone());
                place = q;
                &place
            } else {
                value
            };
            let mut drop = preview(request, &layout, &extended.view(&layout))?;
            let mut area = t.extended;
            if let DropResult::Change { layout: next, .. } = &drop {
                area = t.for_layout(&extended.view(next));
                if area != t.extended {
                    drop = preview(request, &layout, &measured(value, area)?.view(&layout))?;
                }
            }
            let mut reply = drop_reply(drop);
            reply["bounds"] = rect(area);
            return drag::decorate(value, reply);
        }
        if value["ask"] == "geometry" {
            return t.geometry(value, &layout);
        }
        measured(value, t.for_layout(&extended.view(&layout)))?
    } else {
        frame(value)?
    };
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
        Some("hit" | "place") => drag::decorate(value, drop_reply(preview(value, &layout, &view)?)),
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
            match titles {
                Some(t) => t.geometry(value, &tree),
                None => Ok(geometry(&frame.view(&tree))),
            }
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
