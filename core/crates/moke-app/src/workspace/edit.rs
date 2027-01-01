// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use moke_domain::split::{Action, Drag, DropResult, Metrics, Rect, Size, View, Zone};

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    bounds: Rect,
    metrics: Metrics,
}

impl Frame {
    pub fn new(bounds: Rect, scale: f64, cell: Size, chrome: Size) -> Result<Self> {
        if bounds.width() == 0 || bounds.height() == 0 || cell.width == 0 || cell.height == 0 {
            return Err(Error::Invalid);
        }
        let metrics = Metrics::new(scale, cell, chrome).ok_or(Error::Invalid)?;
        Ok(Self { bounds, metrics })
    }

    pub fn view(self, tree: &Layout) -> View<'_> {
        tree.view(self.bounds, self.metrics)
    }

    pub(super) fn split(
        self,
        tree: &Layout,
        target: PaneId,
        side: Side,
        id: PaneId,
    ) -> Result<Layout> {
        match self
            .view(tree)
            .place(Drag::Tab(&Layout::single(id)), target, side)
        {
            DropResult::Change { layout, .. } => Ok(layout),
            DropResult::NoSpace(_) => Err(Error::NoSpace),
            DropResult::Unchanged => Err(Error::Invalid),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Edit {
    Place {
        view: PaneId,
        tab: bool,
        action: Action,
        frame: Frame,
    },
    Detach {
        view: PaneId,
        at: usize,
    },
    Resize {
        view: PaneId,
        divider: usize,
        delta: i64,
        frame: Frame,
    },
    EqualizePair {
        view: PaneId,
        divider: usize,
        frame: Frame,
    },
    Adjust {
        view: PaneId,
        side: Side,
        frame: Frame,
    },
    Equalize(PaneId),
    Zoom {
        view: PaneId,
        enabled: bool,
    },
    Undo,
}

impl Edit {
    pub(super) fn description(self) -> Value {
        let (kind, view) = match self {
            Self::Place {
                view, tab, action, ..
            } => {
                let kind = match (tab, action.zone) {
                    (true, _) => "merge",
                    (_, Zone::Center) => "swap",
                    _ => "move",
                };
                return json!({"kind":kind, "view":view, "target":action.target});
            }
            Self::Detach { view, .. } => ("detach", view),
            Self::Resize { view, .. } => ("resize", view),
            Self::EqualizePair { view, .. } => ("equalizePair", view),
            Self::Adjust { view, .. } => ("adjust", view),
            Self::Equalize(view) => ("equalize", view),
            Self::Zoom { view, .. } => ("zoom", view),
            Self::Undo => return Value::Null,
        };
        json!({"kind":kind, "view":view})
    }
}

impl Workspace {
    pub(super) fn edited(&self, edit: Edit) -> Result<(Vec<Layout>, Option<PaneId>, Vec<PaneId>)> {
        let mut tabs = self.tabs.clone();
        let mut current = None;
        let mut recipients = Vec::new();
        match edit {
            Edit::Place {
                view,
                tab,
                action,
                frame,
            } => {
                let from = self.index(view)?;
                let to = self.index(action.target)?;
                if view == action.target || (tab && (from == to || action.zone == Zone::Center)) {
                    return Err(Error::Invalid);
                }
                let origin = &self.tabs[from];
                let drag = if tab {
                    Drag::Tab(origin)
                } else if from == to {
                    Drag::Pane(view)
                } else {
                    Drag::FromTab {
                        tab: origin,
                        pane: view,
                    }
                };
                match frame.view(&self.tabs[to]).preview(drag, action) {
                    DropResult::NoSpace(_) => return Err(Error::NoSpace),
                    DropResult::Unchanged => return Err(Error::Unchanged),
                    DropResult::Change { layout, source, .. } => {
                        tabs[to] = layout;
                        if from != to {
                            if let Some(rest) = source {
                                tabs[from] = rest;
                            } else {
                                tabs.remove(from);
                            }
                        }
                    }
                }
                if !tab && action.zone != Zone::Center {
                    recipients = origin.close_with_recipients(view).1;
                }
                current = Some(view);
            }
            Edit::Detach { view, at } => {
                let from = self.index(view)?;
                if at > tabs.len() {
                    return Err(Error::Invalid);
                }
                let (rest, returned) = tabs[from].close_with_recipients(view);
                recipients = returned;
                tabs[from] = rest.ok_or(Error::Invalid)?;
                tabs.insert(at, Layout::single(view));
                current = Some(view);
            }
            Edit::Resize {
                view,
                divider,
                frame,
                ..
            }
            | Edit::EqualizePair {
                view,
                divider,
                frame,
            } => {
                let at = self.index(view)?;
                let measured = frame.view(&self.tabs[at]);
                if divider >= measured.dividers().len() {
                    return Err(Error::Invalid);
                }
                tabs[at] = if let Edit::Resize { delta, .. } = edit {
                    measured.resize(divider, delta)
                } else {
                    measured.equalize_pair(divider)
                };
            }
            Edit::Adjust { view, side, frame } => {
                let at = self.index(view)?;
                tabs[at] = frame.view(&self.tabs[at]).adjust(view, side);
            }
            Edit::Equalize(view) => {
                let at = self.index(view)?;
                tabs[at] = tabs[at].equalize();
            }
            Edit::Zoom { view, enabled } => {
                let at = self.index(view)?;
                if !enabled && tabs[at].zoomed() != Some(view) {
                    return Err(Error::Invalid);
                }
                tabs[at] = tabs[at].zoom(enabled.then_some(view));
                current = Some(view);
            }
            Edit::Undo => return Err(Error::Invalid),
        }
        Ok((tabs, current, recipients))
    }
}
