// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use gdk::Rectangle;
use moke_desktop::layout::query;

pub(super) const STRIP: i32 = 26;

/// Convert shared edges once, so two neighbors round a common edge alike.
pub(super) struct Layout {
    input: Value,
    pub scale: i32,
    pub panes: Vec<(u64, Rectangle)>,
    pub lines: Vec<Rectangle>,
    pub measurements: Value,
}

impl Layout {
    pub fn new(ui: &Window, tab: &sidebar::Tab, covered: bool) -> Option<Self> {
        let area = &ui.deck.as_ref()?.area;
        let scale = area.scale_factor();
        let grid = ui.pane().screen.grid();
        let strip = if ui.window.is_fullscreen() {
            0
        } else {
            STRIP * scale
        };
        let input = json!({"tree":tab.tree,"ask":"geometry","bounds":[0,0,area.width()*scale,area.height()*scale],
            "scale":scale,"cell":[grid.width*scale,grid.height*scale],
            "chrome":[2*PAD*scale,(2*PAD+STRIP)*scale],"strip":strip,"includeCovered":covered});
        let answer = query(&input);
        Self::read(input, answer, scale)
    }

    fn read(input: Value, answer: Value, scale: i32) -> Option<Self> {
        let rect = |r: &Value| -> Option<Rectangle> {
            let [x, y, right, bottom] = serde_json::from_value::<[i32; 4]>(r.clone())
                .ok()?
                .map(|n| (n as f64 / scale as f64).round() as i32);
            Some(Rectangle::new(x, y, right - x, bottom - y))
        };
        let panes = answer["panes"]
            .as_array()?
            .iter()
            .map(|p| Some((p["view"].as_u64()?, rect(&p["rect"])?)))
            .collect::<Option<Vec<_>>>()?;
        let lines = answer["dividers"]
            .as_array()?
            .iter()
            .map(|d| rect(&d["rect"]))
            .collect::<Option<Vec<_>>>()?;
        let measurements = json!({"bounds":answer["bounds"],"cell":input["cell"],"chrome":input["chrome"],"scale":scale});
        Some(Self {
            input,
            scale,
            panes,
            lines,
            measurements,
        })
    }

    pub fn slot(&self, id: u64) -> Option<Rectangle> {
        self.panes
            .iter()
            .find_map(|(k, r)| (*k == id).then_some(*r))
    }

    pub fn body(&self, id: u64) -> Option<Rectangle> {
        let r = self.slot(id)?;
        Some(Rectangle::new(
            r.x(),
            r.y() + STRIP,
            r.width(),
            (r.height() - STRIP).max(0),
        ))
    }

    pub fn size(&self, grid: &crate::paint::Grid, id: u64) -> Option<Size> {
        self.body(id)
            .map(|r| grid.size(r.width(), r.height(), self.scale))
    }

    pub fn ask(&self, mut args: Value) -> Value {
        let mut data = self.input.clone();
        data.as_object_mut()
            .unwrap()
            .append(args.as_object_mut().unwrap());
        query(&data)
    }

    pub fn preview(&self, index: usize, delta: i32) -> Option<Self> {
        Self::read(
            self.input.clone(),
            self.ask(json!({"ask":"resize","divider":index,"delta":delta})),
            self.scale,
        )
    }

    pub fn placement(&self, args: Value) -> Option<Value> {
        let reply = self.ask(args);
        reply["highlight"].as_array()?;
        let mut next = self.measurements.clone();
        next["bounds"] = reply["bounds"].clone();
        Some(next)
    }
}
