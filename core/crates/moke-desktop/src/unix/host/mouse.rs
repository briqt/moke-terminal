// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pointer input uses only a confirmed image. Drawing, confirmation and
//! copying may all observe different revisions of the same selection.
use super::*;
use crate::pointer::{self, Dispatch, Grid, Motion};
use moke_kernel::{
    rules::Source,
    selection::{self, Granularity, Pointer as Gesture, VtHeld},
    session::Session,
};
use moke_vt::engine::{FrozenFrame, Outcome, VtScrollMode};
use tokio::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Highlight {
    pub row: u16,
    pub start: u16,
    pub end: u16,
    /// Selection, match, focused match, link underline.
    pub kind: u8,
}

type Identity = (u64, u64);

#[derive(Clone)]
pub(super) struct Drawn {
    pub serial: u64,
    pub stamp: VtFrameStamp,
    focus: Focus,
    sample: u64,
    generation: i64,
    epoch: u64,
    pub(super) grid: Grid,
    selection: Option<Identity>,
}

impl Drawn {
    fn event(&self) -> Value {
        json!({"binding":self.focus.binding,"serial":self.serial,
               "attempt":self.focus.attempt,"question":self.focus.question})
    }

    /// Reject alternate-screen and mode transitions in the same turn as
    /// the motion or program write. Mere additional output is harmless.
    fn check(&self, t: &moke_vt::Terminal) -> Result<()> {
        if t.grid_epoch() != self.epoch {
            return Err("stale");
        }
        t.scroll_route(
            &self.stamp,
            self.generation,
            VtScrollMode::Smart,
            false,
            true,
        )
        .map(|_| ())
        .map_err(|_| "stale")
    }
}

#[derive(Clone, Copy)]
struct Edge {
    col: i32,
    direction: i32,
    due: Instant,
    extend: bool,
}

const STEP: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(super) struct Mouse {
    pub(super) shown: Option<Drawn>,
    hover: pointer::links::Hover,
    motion: Motion,
    gesture: u64,
    held: Option<VtHeld>,
    // A character press is an anchor until a drag moves off its cell.
    origin: Option<(i64, i32)>,
    finished: Option<Identity>,
    copied: Option<(u64, Identity)>,
    edge: Option<Edge>,
    pub cropped: i32,
}

impl Mouse {
    pub(super) fn has_base(&self) -> bool {
        self.shown.is_some()
    }
    pub fn reset(&mut self) {
        *self = Self {
            gesture: self.gesture,
            ..Default::default()
        };
    }
    fn stop_drag(&mut self) {
        self.motion.cancel_drag();
        self.motion.cancel_click();
        self.edge = None;
    }
    fn forget(&mut self) {
        self.stop_drag();
        self.held = None;
        self.origin = None;
        self.finished = None;
        self.copied = None;
    }
    fn identity(&self) -> Option<Identity> {
        self.held
            .filter(|_| self.origin.is_none())
            .map(|h| (h.id as u64, h.revision as u64))
    }
    pub fn image(
        &mut self,
        focus: Focus,
        sample: u64,
        serial: u64,
        frame: Frame,
        frozen: Option<FrozenFrame>,
        crop: u16,
    ) -> (Image, Option<Drawn>) {
        let Some(frozen) = frozen else {
            // The rows are shown all the same. Only what points at them has to wait.
            let image = Image {
                view: focus.view,
                binding: focus.binding,
                attempt: focus.attempt,
                serial,
                frame,
                crop,
                selection: None,
                highlights: Vec::new(),
                find_query: None,
                high_contrast: false,
            };
            return (image, None);
        };
        let stamp = frozen.stamp().clone();
        let selection = frozen
            .selection_identity()
            .map(|(id, revision)| (id as u64, revision as u64));
        if let Some(h) = self.held
            && selection != Some((h.id as u64, h.revision as u64))
        {
            self.forget();
        }
        if frame.first == 0 {
            self.cropped = 0;
        }
        let selection = self.identity();
        let mut highlights: Vec<_> = if selection.is_some() {
            frozen
                .selected_cells()
                .map(|s| Highlight {
                    row: s.row as u16,
                    start: s.start,
                    end: s.end,
                    kind: 1,
                })
                .collect()
        } else {
            Vec::new()
        };
        if self.shown.as_ref().is_some_and(|s| {
            s.stamp.text_version == stamp.text_version
                && s.stamp.layout_epoch == stamp.layout_epoch
                && s.stamp.screen_epoch == stamp.screen_epoch
                && s.grid.first == frame.first
                && s.grid.shift == stamp.shift
                && s.sample == sample
        }) {
            highlights.extend(self.hover.spans.iter().filter_map(|span| {
                Some(Highlight {
                    row: (span.row - frame.first).try_into().ok()?,
                    start: span.start,
                    end: span.end,
                    kind: 4,
                })
            }));
        } else {
            self.hover.spans = Default::default();
        }
        let grid = Grid::new(stamp.binding, stamp.frame_id, &frame, crop);
        let drawn = Drawn {
            serial,
            stamp,
            focus,
            sample,
            epoch: frame.epoch,
            grid,
            generation: frozen.input_generation(),
            selection,
        };
        (
            Image {
                view: focus.view,
                binding: focus.binding,
                attempt: focus.attempt,
                serial,
                frame,
                crop,
                selection,
                highlights,
                find_query: None,
                high_contrast: false,
            },
            Some(drawn),
        )
    }

    async fn gesture(&mut self, session: &Session, at: Option<(i32, i32, Gesture)>) -> Result<()> {
        let grid = self.shown.as_ref().ok_or("stale")?.grid;
        self.gesture += 1;
        self.copied = None;
        self.finished = None;
        let held = match grid.gesture(session, self.gesture, at).await {
            Err(code) => {
                // The engine leaves the previous range intact when a drag
                // touched rows that the acknowledged frame could not prove.
                if matches!(at, None | Some((_, _, Gesture::Start(_)))) {
                    self.forget();
                }
                return Err(code);
            }
            Ok(range) => range.held,
        };
        self.held = Some(held);
        self.origin = match at {
            Some((row, col, Gesture::Start(Granularity::Character))) => {
                Some((grid.shift + i64::from(row), col))
            }
            _ => None,
        };
        Ok(())
    }

    async fn drag(&mut self, session: &Session, col: i32, row: i32) -> Result<()> {
        let shown = self.shown.as_ref().ok_or("stale")?;
        let row = row + shown.grid.first;
        if self.origin == Some((shown.grid.shift + i64::from(row), col)) {
            return Ok(());
        }
        let id = self.held.ok_or("stale")?.id;
        self.gesture(session, Some((row, col, Gesture::Drag { id })))
            .await
    }

    fn edge(&mut self, col: i32, direction: i32) {
        if direction == 0 {
            self.edge = None;
        } else if let Some(edge) = self.edge.as_mut().filter(|e| e.direction == direction) {
            edge.col = col;
        } else {
            self.edge = Some(Edge {
                col,
                direction,
                due: Instant::now() + STEP,
                extend: false,
            });
        }
    }
}

impl Pane {
    pub(super) fn matches_screen(&self, screen: &Drawn, focus: Focus) -> bool {
        screen.focus == focus
            && self.attempt == focus.attempt
            && self.view == focus.view
            && self.context.visible
            && self.context.sample == screen.sample
            && self.link().is_none_or(|link| {
                link.ready_stage() == "ready" && link.pane_sample() == screen.sample
            })
    }
    pub async fn present<W: Wake>(&mut self, screen: Drawn, events: &Events<W>) {
        if !self.matches_screen(&screen, screen.focus) {
            self.mouse.reset();
            return;
        }
        if screen.focus.question != self.question {
            self.mouse.reset();
            self.dirty = true;
            return;
        }
        self.dirty |= self.find.publish(events, self.view);
        let mouse = &mut self.mouse;
        if mouse.shown.as_ref().is_some_and(|s| {
            s.generation != screen.generation
                || s.epoch != screen.epoch
                || s.sample != screen.sample
        }) {
            mouse.motion = Motion::default();
            mouse.edge = None;
        }
        if let Some((id, revision)) = mouse.finished
            && screen.selection == mouse.finished
            && mouse.identity() == mouse.finished
        {
            mouse.finished = None;
            let mut value = screen.event();
            value["selection"] = id.into();
            value["revision"] = revision.into();
            events.notify(self.view, "selectionReady", value);
        }
        let last = screen.grid.rows - 1;
        if let Some(cell) = mouse.hover.point {
            let hit = screen.grid.link(&self.session, cell).await;
            self.dirty |= mouse.hover.update(hit);
        }
        mouse.shown = Some(screen);
        if let Some(edge) = mouse.edge.as_mut()
            && std::mem::take(&mut edge.extend)
        {
            let col = edge.col;
            let row = if edge.direction > 0 { 0 } else { last };
            self.dirty = true;
            let _ = mouse.drag(&self.session, col, row).await;
        }
    }

    async fn scroll(&mut self, units: i32) -> Result<bool> {
        let shown = self.mouse.shown.as_ref().ok_or("stale")?.clone();
        let crop = self.mouse.cropped;
        // Read the current anchor in the session turn. Several deltas can
        // arrive before the next frame is painted.
        let (changed, cropped) = self
            .session
            .turn(move |d| {
                let t = d.terminal();
                shown.check(t)?;
                let first = t.reading().map_or(0, |r| r.row.min(0));
                let history = t.history().map_err(|_| "scroll")?;
                let (lines, cropped) =
                    pointer::advance(first, history, if first == 0 { 0 } else { crop }, units);
                if lines != 0 {
                    let basis = t.cursor_anchor().map_err(|_| "scroll")?.basis;
                    let place = pointer::place(
                        first,
                        history,
                        basis.shift,
                        basis.history_generation,
                        lines,
                    );
                    t.read_from(place).map_err(|_| "scroll")?;
                }
                Ok::<_, &str>((lines != 0 || crop != cropped, cropped))
            })
            .await
            .map_err(|_| "closed")??;
        self.mouse.cropped = cropped;
        self.dirty |= changed;
        Ok(changed)
    }

    async fn report<const N: usize>(&self, inputs: [Input; N]) -> Result<()> {
        let shown = self.mouse.shown.as_ref().ok_or("stale")?.clone();
        let token = self.context.epoch as u64;
        let link = self.link().cloned();
        self.session
            .turn(move |d| {
                shown.check(d.terminal())?;
                if link
                    .is_some_and(|l| l.ready_stage() != "ready" || l.pane_sample() != shown.sample)
                {
                    return Err("stale");
                }
                for input in inputs {
                    match d.typed(0, input, Source::Scroll(token, shown.generation)) {
                        InputResult::Accepted => (),
                        InputResult::Busy => return Err("busy"),
                        _ => return Err("stale"),
                    }
                }
                Ok(())
            })
            .await
            .map_err(|_| "closed")?
    }

    async fn clear(&mut self, binding: u64) -> Result<()> {
        if self.mouse.held.is_none() {
            return Ok(());
        }
        self.mouse.gesture += 1;
        let number = self.mouse.gesture;
        self.mouse.forget();
        self.dirty = true;
        match selection::clear(&self.session, binding as i64, number).await {
            Ok(None) => Ok(()),
            _ => Err("stale"),
        }
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) async fn next_work(&self, rx: &mut mpsc::Receiver<Work>) -> Option<Work> {
        let Some(p) = self
            .panes
            .get(&self.active.view)
            .filter(|_| self.pending.is_none())
        else {
            return rx.recv().await;
        };
        let edge = p.mouse.edge;
        let retry = p.find_retry;
        let wait = async |at: Option<Instant>| match at {
            Some(due) => tokio::time::sleep_until(due).await,
            None => std::future::pending().await,
        };
        tokio::select! {
            biased;
            work=rx.recv()=>work,
            _=wait(edge.map(|edge|edge.due))=>Some(Work::DragTick),
            _=wait(retry)=>Some(Work::FindPage),
            _=tokio::task::yield_now(), if p.find.paging=>Some(Work::FindPage),
        }
    }

    pub(super) async fn drag_tick(&mut self) {
        let Some(p) = self.panes.get_mut(&self.active.view) else {
            return;
        };
        let Some(mut edge) = p.mouse.edge.take() else {
            return;
        };
        let Some(shown) = &p.mouse.shown else { return };
        if shown.focus.binding != self.active.binding
            || !p.matches_screen(shown, shown.focus)
            || p.stage != Stage::Ready
            || !p.mouse.motion.dragging()
            || p.question != 0
        {
            return;
        }
        // Catch up by elapsed time, not by event or display rate. At most
        // one visible screen is traversed after a long interruption.
        let late = Instant::now().saturating_duration_since(edge.due);
        let steps = (1 + late.as_millis() / STEP.as_millis()).min(shown.grid.rows as u128) as i32;
        if p.scroll(edge.direction * steps * 120).await == Ok(true) {
            edge.due = (edge.due + STEP * steps as u32).max(Instant::now());
            edge.extend = true;
            p.mouse.edge = Some(edge);
        }
    }

    pub(super) async fn deselect(&mut self, f: Focus) {
        if let Some(p) = self.panes.get_mut(&f.view) {
            let _ = p.clear(f.binding).await;
        }
    }

    pub(super) async fn point(&mut self, f: Focus, serial: u64, event: Pointer) -> Result<()> {
        if f.question != 0 {
            return Err("stale");
        }
        self.target(f)?;
        let p = self.panes.get_mut(&f.view).ok_or("stale")?;
        if p.mouse.hover.consume(event.action, event.button) {
            return Ok(());
        }
        if event.action == PointerAction::Hover && event.modifiers == 0 {
            p.mouse.hover.point = None;
            p.dirty |= p.mouse.hover.update(None);
            return Ok(());
        }
        let screen = p.mouse.shown.as_ref().ok_or("stale")?;
        if p.transfer.is_some() || !p.matches_screen(screen, f) || screen.serial != serial {
            if matches!(event.action, PointerAction::Up | PointerAction::Lost) {
                p.mouse.stop_drag();
            }
            return Err("stale");
        }
        let grid = screen.grid;
        let cell = (event.col, event.row);
        if event.action == PointerAction::Hover {
            if p.mouse.hover.point != Some(cell) {
                p.mouse.hover.point = Some(cell);
                p.dirty |= p.mouse.hover.update(grid.link(&p.session, cell).await);
            }
            return Ok(());
        }
        if event.action == PointerAction::Down
            && event.button == 1
            && event.modifiers == if cfg!(target_os = "macos") { 16 } else { 4 }
        {
            let hit = grid.link(&p.session, cell).await;
            if !p.matches_screen(screen, f) {
                return Err("stale");
            }
            if let Some(url) = p.mouse.hover.press(hit) {
                let mut value = screen.event();
                value["url"] = url.into();
                self.shared.events.notify(f.view, "openLink", value);
                return Ok(());
            }
        }
        let pane = p
            .link()
            .and_then(|link| link.mouse_pane(screen.sample, std::time::Instant::now()));
        let (x, y) = grid.clamp(event);
        if matches!(
            event.action,
            PointerAction::Up | PointerAction::Lost | PointerAction::Down
        ) {
            p.mouse.edge = None;
        }
        match p.mouse.motion.route(grid, event, pane, p.mouse.held, || 1) {
            Dispatch::History(units) => {
                p.scroll(units).await?;
            }
            Dispatch::Report(input) | Dispatch::Arrows(input) => p.report([input]).await?,
            Dispatch::Click(inputs) => p.report(inputs).await?,
            Dispatch::Begin(action) => {
                p.dirty = true;
                p.mouse
                    .gesture(&p.session, Some((y + grid.first, x, action)))
                    .await?;
            }
            Dispatch::Drag => {
                let direction = if event.row < 0 {
                    1
                } else if event.row >= grid.rows {
                    -1
                } else {
                    0
                };
                p.mouse.edge(x, direction);
                p.dirty = true;
                p.mouse.drag(&p.session, x, y).await?;
            }
            Dispatch::Finish => {
                p.mouse.finished = p.mouse.identity();
                if p.mouse.finished.is_some()
                    && self
                        .pending
                        .as_ref()
                        .and_then(|(_, screen)| screen.as_ref())
                        .is_none_or(|screen| screen.selection != p.mouse.finished)
                {
                    p.dirty = true;
                }
            }
            #[cfg(target_os = "linux")]
            Dispatch::Local(2) => self
                .shared
                .events
                .notify(f.view, "primaryPaste", screen.event()),
            Dispatch::Local(_) | Dispatch::Ignore => (),
        }
        Ok(())
    }

    pub(super) async fn copy_command(&mut self, c: &Command) -> Result<Option<Value>> {
        let get = |key: &str| c.args[key].as_u64().ok_or("invalid");
        let f = Focus {
            view: c.view,
            binding: get("binding")?,
            attempt: get("attempt")?,
            question: get("question")?,
        };
        if f.question != 0 {
            return Err("stale");
        }
        self.target(f)?;
        let p = self.panes.get_mut(&f.view).ok_or("stale")?;
        let screen = p.mouse.shown.as_ref().ok_or("stale")?;
        let serial = get("serial")?;
        if !p.matches_screen(screen, f) || c.op != Op::CopyDone && serial != screen.serial {
            return Err("stale");
        }
        if c.op == Op::SelectAll {
            p.mouse.stop_drag();
            p.dirty = true;
            p.mouse.gesture(&p.session, None).await?;
            p.mouse.finished = p.mouse.identity();
            return Ok(None);
        }
        let id = screen.selection.ok_or("stale")?;
        if p.mouse.identity() != Some(id)
            || (c.args.get("selection").is_some() || c.args.get("revision").is_some())
                && (get("selection")?, get("revision")?) != id
        {
            return Err("stale");
        }
        let held = p.mouse.held.ok_or("stale")?;
        if c.op == Op::Copy {
            let text = pointer::selected(&p.session, f.binding as i64, held).await?;
            if c.cancel.load(Ordering::Acquire) {
                return Err("cancelled");
            }
            if !p.matches_screen(screen, f) {
                return Err("stale");
            }
            p.mouse.copied = Some((serial, id));
            return Ok(Some(json!({"text":text,"selection":id.0,"revision":id.1})));
        }
        if p.mouse.copied != Some((serial, id)) {
            return Err("stale");
        }
        let binding = f.binding as i64;
        p.mouse.gesture += 1;
        let number = p.mouse.gesture;
        p.session
            .turn(move |d| {
                let t = d.terminal();
                if !matches!(
                    t.selection_spans(binding, held.id, held.revision),
                    Ok(Outcome::Done(_))
                ) || !matches!(t.clear_selection(binding, number), Ok(Outcome::Done(())))
                {
                    return Err("stale");
                }
                Ok(())
            })
            .await
            .map_err(|_| "closed")??;
        p.mouse.forget();
        p.dirty = true;
        Ok(None)
    }
}
