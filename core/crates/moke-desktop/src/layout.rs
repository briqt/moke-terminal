// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop layout messages. Only the session owner can admit a new pane,
//! approve a close, or reopen a connection held for undo.
pub mod drag;
mod host;
pub use host::{arrange, change, ordered_views, split};
mod query;
#[cfg(test)]
mod tests;
mod titles;
pub use titles::PaneButtons;

use moke_app::workspace::valid_view;
pub use moke_app::workspace::{Change, Edit, Error, Frame, Outcome, Workspace};
pub use moke_domain::split::{Action, Layout, Point, Rect, Side, Size, Zone};
pub use query::query;
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Error>;

fn id(value: &Value) -> Result<u64> {
    value
        .as_u64()
        .filter(|&n| valid_view(n))
        .ok_or(Error::Invalid)
}

fn side(value: &Value) -> Result<Side> {
    match value.as_str() {
        Some("left") => Ok(Side::Left),
        Some("right") => Ok(Side::Right),
        Some("top") => Ok(Side::Top),
        Some("bottom") => Ok(Side::Bottom),
        _ => Err(Error::Invalid),
    }
}

fn size(value: &Value) -> Result<Size> {
    let [width, height] = array(value)?;
    let read = |v: &Value| {
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(Error::Invalid)
    };
    Ok(Size {
        width: read(width)?,
        height: read(height)?,
    })
}

fn coordinate(value: &Value) -> Result<i32> {
    value
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or(Error::Invalid)
}

fn array<const N: usize>(value: &Value) -> Result<&[Value; N]> {
    value
        .as_array()
        .and_then(|v| v.as_slice().try_into().ok())
        .ok_or(Error::Invalid)
}

fn bounds(v: &Value) -> Result<Rect> {
    let [l, t, r, b] = array(&v["bounds"])?;
    Ok(Rect {
        left: coordinate(l)?,
        top: coordinate(t)?,
        right: coordinate(r)?,
        bottom: coordinate(b)?,
    })
}

fn frame(v: &Value) -> Result<Frame> {
    measured(v, bounds(v)?)
}

fn measured(v: &Value, rect: Rect) -> Result<Frame> {
    Frame::new(
        rect,
        v["scale"].as_f64().ok_or(Error::Invalid)?,
        size(&v["cell"])?,
        size(&v["chrome"])?,
    )
}

fn index(v: &Value) -> Result<usize> {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(Error::Invalid)
}

fn delta(v: &Value) -> Result<i64> {
    v["delta"].as_i64().ok_or(Error::Invalid)
}

fn revision(v: &Value) -> Result<u64> {
    v["revision"].as_u64().ok_or(Error::Invalid)
}

/// Parse the split destination separately from the new ID assigned by the
/// host. Apply at this revision before launching the new session.
pub fn split_request(args: &Value, new_view: u64) -> Result<(u64, Change)> {
    Ok((
        revision(args)?,
        Change::Split {
            view: new_view,
            target: id(&args["target"])?,
            side: side(&args["side"])?,
            frame: frame(args)?,
        },
    ))
}

fn edit(args: &Value) -> Result<Edit> {
    let kind = args["kind"].as_str().ok_or(Error::Invalid)?;
    if kind == "undo" {
        return Ok(Edit::Undo);
    }
    let view = id(&args["view"])?;
    Ok(match kind {
        "move" | "merge" | "swap" => Edit::Place {
            view,
            tab: kind == "merge",
            action: Action {
                target: id(&args["target"])?,
                zone: if kind == "swap" {
                    Zone::Center
                } else {
                    Zone::Edge(side(&args["side"])?)
                },
            },
            frame: frame(args)?,
        },
        "detach" => Edit::Detach {
            view,
            at: index(&args["at"])?,
        },
        "resize" => Edit::Resize {
            view,
            divider: index(&args["divider"])?,
            delta: delta(args)?,
            frame: frame(args)?,
        },
        "equalizePair" => Edit::EqualizePair {
            view,
            divider: index(&args["divider"])?,
            frame: frame(args)?,
        },
        "adjust" => Edit::Adjust {
            view,
            side: side(&args["side"])?,
            frame: frame(args)?,
        },
        "equalize" => Edit::Equalize(view),
        "zoom" => Edit::Zoom {
            view,
            enabled: args["enabled"].as_bool().ok_or(Error::Invalid)?,
        },
        _ => return Err(Error::Invalid),
    })
}

/// Only references and measured inputs cross the command boundary. Never
/// install a caller-provided tree, geometry result or focus destination.
pub fn apply(workspace: &mut Workspace, current: Option<u64>, args: &Value) -> Result<Value> {
    let revision = revision(args)?;
    if revision != workspace.revision() {
        return Err(Error::Stale {
            revision: workspace.revision(),
        });
    }
    let outcome = workspace.apply(revision, current, Change::Edit(edit(args)?), &[])?;
    Ok(json!({"revision":outcome.revision,"tabs":outcome.tabs,
        "current":outcome.current,"recipients":outcome.recipients}))
}

pub fn failure(error: Error) -> Value {
    let code = match error {
        Error::Stale { revision } => return json!({"code":"stale","revision":revision}),
        Error::Invalid => "invalid",
        Error::Missing => "missing",
        Error::Duplicate => "duplicate",
        Error::NoSpace => "noSpace",
        Error::Unchanged => "unchanged",
        Error::Last => "last",
        Error::Expired => "expired",
    };
    json!({"code":code})
}
