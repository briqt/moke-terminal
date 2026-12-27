// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::control::Desktop as Kernel;
use crate::{
    graphics::Scene,
    session::{Result, Shell},
};
use moke_kernel::session::{Input, Snapshot};
use moke_vt::{Frame, Point, engine::VtInput};
use serde_json::json;
use tokio::sync::watch;

#[cfg(test)]
mod tests;
mod transfer;
#[cfg(not(test))]
use crate::clipboard::exchange;
#[cfg(test)]
use tests::exchange;

pub fn run(shared: Arc<Shared>, rx: mpsc::UnboundedReceiver<Message>) {
    let kernel = Kernel::new();
    let (draw, frames) = watch::channel(None);
    let runtime = kernel.handle().clone();
    let renderer = shared.clone();
    let (failed, fault) = tokio::sync::oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("screen".into())
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                runtime.block_on(graphics::render(renderer, frames))
            }));
            if let Err(payload) = result {
                let _ = failed.send(());
                std::panic::resume_unwind(payload);
            }
        })
        .expect("renderer");
    let mut view = View::new(shared, draw);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        kernel.handle().block_on(async {
            tokio::select! {
                _ = view.run(&kernel, rx) => {}
                _ = fault => {
                    view.error("render");
                    view.close(&kernel).await;
                }
            }
        })
    }));
    if outcome.is_err() {
        kernel.handle().block_on(view.close(&kernel))
    }
    drop(view.draw);
    if let Err(panic) = thread.join() {
        std::panic::resume_unwind(panic);
    }
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Mark {
    row: i64,
    col: u16,
}
impl Mark {
    fn point(self, f: &Frame) -> Point {
        Point {
            row: (self.row - f.shift as i64).clamp(-(f.history as i64), i64::from(f.size.rows) - 1)
                as i32,
            col: self.col.min(f.size.cols - 1),
        }
    }
}
struct View {
    shared: Arc<Shared>,
    draw: watch::Sender<Option<Scene>>,
    window: usize,
    generation: u64,
    id: u64,
    size: Size,
    frame_due: tokio::time::Instant,
    period: std::time::Duration,
    dirty: bool,
    shell: Option<Shell>,
    opened: bool,
    opening: Option<(u64, Arc<AtomicBool>)>,
    transfer: Option<transfer::Transfer>,
    early: Vec<Message>,
    frame: Option<Arc<Frame>>,
    title: String,
    typed: bool,
    focus: bool,
    preedit: String,
    anchor: Option<Mark>,
    end: Option<Mark>,
    selected_text: Option<String>,
    drag: bool,
    mouse_button: u32,
    wheel: i32,
    // Hidden part of the top row, measured in 120ths. Retain subpixel motion.
    cropped: i32,
    #[cfg(debug_assertions)]
    device: u64,
    consumed: std::collections::HashSet<u32>,
}

impl View {
    fn new(shared: Arc<Shared>, draw: watch::Sender<Option<Scene>>) -> Self {
        Self {
            shared,
            draw,
            window: 0,
            generation: 0,
            id: 0,
            size: Size::default(),
            frame_due: tokio::time::Instant::now(),
            period: graphics::refresh_period(),
            dirty: false,
            shell: None,
            opened: false,
            opening: None,
            transfer: None,
            early: Vec::new(),
            frame: None,
            title: String::new(),
            typed: false,
            focus: false,
            preedit: String::new(),
            anchor: None,
            end: None,
            selected_text: None,
            drag: false,
            mouse_button: 0,
            wheel: 0,
            cropped: 0,
            #[cfg(debug_assertions)]
            device: 0,
            consumed: Default::default(),
        }
    }
    async fn run(&mut self, kernel: &Kernel, mut rx: mpsc::UnboundedReceiver<Message>) {
        // Keep the in-flight snapshot future across input: cancelling it after
        // the kernel drained effects would lose one-shot directory reports.
        let mut update = Box::pin(session::next(None));
        loop {
            tokio::select! {
                result = transfer::next(&mut self.transfer) => {
                    self.finish_transfer(result).await;
                    if !matches!(result,Err("cancelled" | "closed")) {
                        for msg in std::mem::take(&mut self.early) {
                            if let Err(code) = self.action(kernel, msg).await {
                                self.error(code);
                            }
                        }
                    } else {
                        self.early.clear();
                    }
                }
                message = rx.recv() => {
                    if self.shared.events.closing.load(Ordering::Acquire) { break; }
                    let Some(msg) = message else { break };
                    if matches!(msg, Message::Shutdown) { break; }
                    let was_open = self.shell.is_some();
                    if let Err(code) = self.action(kernel, msg).await {
                        self.error(code);
                    }
                    if self.shell.is_some() != was_open {
                        update.set(session::next(self.shell.as_ref()));
                    }
                }
                _ = tokio::time::sleep_until(self.frame_due), if self.dirty => {
                    self.dirty = false;
                    self.frame_due = tokio::time::Instant::now() + self.period;
                    if self.window != 0 && self.size.visible()
                        && let Err(code) = self.refresh().await
                    {
                        self.error(code);
                    }
                }
                snapshot = &mut update => {
                    match snapshot {
                        Ok(s) => self.update(kernel, s).await,
                        Err(code) => {
                            self.error(code);
                            self.close(kernel).await;
                        }
                    }
                    update.set(session::next(self.shell.as_ref()));
                }
            }
            if let Some((_, flag)) = &self.opening
                && flag.load(Ordering::Acquire)
            {
                self.close(kernel).await;
                update.set(session::next(None));
            }
        }
        self.close(kernel).await;
    }
    fn error(&self, code: &str) {
        self.shared.events.notify(self.id, "error", json!(code));
    }
    fn finish_open(&mut self, result: Result<()>) {
        if let Some((id, _)) = self.opening.take() {
            self.shared.events.finish(id, result)
        }
    }
    async fn close(&mut self, kernel: &Kernel) {
        let reason = if self.shared.events.closing.load(Ordering::Acquire) {
            "closed"
        } else {
            "cancelled"
        };
        self.finish_transfer(Err(reason)).await;
        self.early.clear();
        self.finish_open(Err(reason));
        if let Some(shell) = self.shell.take() {
            shell.close(kernel).await;
        }
    }
    async fn update(&mut self, kernel: &Kernel, snapshot: Snapshot) {
        let shell = self.shell.as_mut().unwrap();
        shell.through = snapshot.through;
        shell.encoding_revision = snapshot.update.encoding_revision;
        shell.history_generation = snapshot.update.history_generation;
        if session::ready(&snapshot) && shell.control.is_none() {
            shell.control = shell
                .session
                .extension()
                .await
                .and_then(|ext| ext.downcast::<moke_pty::Control>().ok());
        }
        for e in &snapshot.update.events {
            if let moke_vt::engine::EngineEffect::Directory { uri, .. } = &e.effect
                && let Some(marker) = shell.directory_token.as_deref()
                && let Some(path) = crate::shell::reported_directory(uri, marker)
                && shell
                    .control
                    .as_ref()
                    .is_some_and(|c| !input::other_foreground(c.process_id()))
            {
                self.shared.events.notify(self.id, "directory", json!(path));
            }
        }
        let leaf = snapshot.title.rsplit(['/', '\\']).next().unwrap_or("");
        let title = if snapshot.title.is_empty()
            || matches!(
                leaf.to_ascii_lowercase().as_str(),
                "pwsh.exe" | "powershell.exe" | "cmd.exe"
            ) {
            shell.name.as_str()
        } else {
            &snapshot.title
        };
        if title != self.title {
            self.title = title
                .chars()
                .filter(|c| !c.is_control())
                .take(256)
                .collect();
            self.shared
                .events
                .notify(self.id, "title", json!(self.title));
        }
        self.shared
            .mouse
            .store(snapshot.update.mouse_mode.into(), Ordering::Release);
        if session::ready(&snapshot) && self.opening.is_some() {
            self.finish_open(Ok(()));
            for msg in std::mem::take(&mut self.early) {
                if let Err(code) = self.action(kernel, msg).await {
                    self.error(code);
                }
            }
        }
        if self.window != 0 && self.size.visible() {
            let now = tokio::time::Instant::now();
            if now >= self.frame_due || snapshot.stage.terminal() {
                self.dirty = false;
                self.frame_due = now + self.period;
                if let Err(code) = self.refresh().await {
                    self.error(code);
                }
            } else {
                self.dirty = true;
            }
        }
        if snapshot.stage.terminal() {
            self.finish_open(Err("start"));
            if self.typed
                && !matches!(
                    snapshot.exit,
                    Some(0xc0000005 | 0xc000001d | 0xc0000094 | 0xc00000fd | 0xc0000409)
                )
            {
                self.shared
                    .events
                    .notify(self.id, "exit", json!(snapshot.exit));
            } else {
                self.error("start")
            }
            self.close(kernel).await;
        }
    }
    async fn action(&mut self, kernel: &Kernel, msg: Message) -> Result<()> {
        // Keep Enter and typed text behind the paste. Interrupt and shutdown
        // must remain responsive even while waiting for clipboard data.
        let interrupt = matches!(&msg, Message::Key(k)
            if !k.up() && k.ctrl() && !k.alt() && !k.shift() && k.letter == Some('C'));
        if (self.opening.is_some() || self.pasting() && !interrupt)
            && matches!(msg, Message::Key(_) | Message::Text(_))
        {
            if self.early.len() >= 256 {
                return Err("busy");
            }
            self.early.push(msg);
            return Ok(());
        }
        match msg {
            Message::Command(view, id, op, cancel) => {
                if view != 0 {
                    self.id = view;
                }
                let result = if cancel.load(Ordering::Acquire) {
                    Err("cancelled")
                } else {
                    match op {
                        Op::Info => {
                            self.shared
                                .events
                                .complete(id, Ok(Some(json!({"abi":ABI}))));
                            return Ok(());
                        }
                        Op::Open if self.opened => Err("already_open"),
                        Op::Open => {
                            self.opened = true;
                            let size = if self.size.visible() {
                                self.size.grid()
                            } else {
                                moke_vt::Size {
                                    rows: 24,
                                    cols: 80,
                                    cell_width: 8,
                                    cell_height: 18,
                                }
                            };
                            match crate::shell::default_program() {
                                Ok(launch) => {
                                    let initial = launch.options.program.directory.clone();
                                    if let Some(path) = initial {
                                        self.shared.events.notify(
                                            view,
                                            "directory",
                                            json!(path.to_string_lossy()),
                                        )
                                    }
                                    match Shell::launch(kernel, view, size, launch).await {
                                        Ok(mut shell) => {
                                            let _ = shell.visibility(self.focus).await;
                                            self.shell = Some(shell);
                                            self.opening = Some((id, cancel));
                                            return Ok(());
                                        }
                                        Err(e) => Err(e),
                                    }
                                }
                                Err(e) => Err(e),
                            }
                        }
                        Op::Close => {
                            self.close(kernel).await;
                            self.frame = None;
                            self.paint();
                            Ok(())
                        }
                        Op::Copy if self.end.is_none() => Ok(()),
                        Op::Copy | Op::Paste => {
                            match self.start_transfer(op == Op::Copy, id, cancel).await {
                                Ok(()) => return Ok(()),
                                Err(code) => Err(code),
                            }
                        }
                        #[cfg(debug_assertions)]
                        Op::ResetDevice | Op::FailDevice => {
                            self.device = if op == Op::FailDevice {
                                u64::MAX
                            } else {
                                self.device.wrapping_add(1)
                            };
                            self.paint();
                            Ok(())
                        }
                        #[cfg(debug_assertions)]
                        Op::Panic => panic!("test panic"),
                    }
                };
                self.shared.events.finish(id, result);
            }
            Message::Size(s, generation) => {
                self.generation = generation;
                if self.size.dpi != s.dpi {
                    self.period = graphics::refresh_period();
                }
                self.size = s;
                if s.visible()
                    && let Some(shell) = &mut self.shell
                {
                    shell.resize(s.grid()).await?;
                    self.refresh().await?;
                } else {
                    self.paint()
                }
            }
            Message::Surface {
                generation,
                window,
                view,
            } => {
                self.generation = generation;
                self.finish_transfer(Err("cancelled")).await;
                self.early.clear();
                self.consumed.clear();
                self.window = window;
                self.id = view;
                if window != 0 && self.shell.is_some() && self.size.visible() {
                    self.refresh().await?
                } else {
                    self.paint()
                }
            }
            Message::Pointer(p) => self.pointer(p).await?,
            Message::Key(k) => self.key(k).await?,
            Message::Text(text) if !text.is_empty() => {
                let input = if text.contains(['\r', '\n']) {
                    Input::Encode(VtInput::Paste { text }, 1)
                } else {
                    Input::Bytes(text.into_bytes())
                };
                self.write(input).await?;
            }
            Message::Compose(s) => {
                if !s.is_empty() && self.frame.as_ref().is_some_and(|f| f.first != 0) {
                    self.scroll(i32::MIN).await?;
                }
                self.preedit = s;
                self.paint();
            }
            Message::Focus(on) => {
                self.focus = on;
                if !on {
                    if self.pasting() {
                        self.finish_transfer(Err("cancelled")).await;
                        self.early.clear();
                    }
                    self.consumed.clear();
                }
                if let Some(s) = &mut self.shell {
                    s.visibility(on).await?;
                }
                self.paint();
            }
            Message::Shutdown | Message::Cancel | Message::Text(_) => {}
        }
        Ok(())
    }
    fn range(&self) -> Option<(Point, Point)> {
        let f = self.frame.as_ref()?;
        let a = self.anchor?.point(f);
        let b = self.end?.point(f);
        Some(if (a.row, a.col) <= (b.row, b.col) {
            (a, b)
        } else {
            (b, a)
        })
    }
    fn select(&mut self, active: bool) {
        if !active {
            self.anchor = None;
            self.end = None;
            self.selected_text = None;
            self.drag = false;
        }
        if self.shared.selected.swap(active, Ordering::AcqRel) != active {
            self.shared
                .events
                .notify(self.id, "selection", json!(active));
        }
    }
    async fn refresh(&mut self) -> Result<()> {
        let Some(shell) = &self.shell else {
            return Ok(());
        };
        let frame = Arc::new(shell.frame().await?);
        let changed = self
            .frame
            .as_ref()
            .is_some_and(|old| old.epoch != frame.epoch || old.size != frame.size);
        if frame.first == 0 {
            self.cropped = 0;
        }
        self.frame = Some(frame);
        if changed {
            self.select(false)
        } else if let Some((a, b)) = self.range()
            && let Some(old) = self.selected_text.as_ref()
        {
            let text = self
                .shell
                .as_ref()
                .unwrap()
                .selected(self.frame.as_ref().unwrap().clone(), a, b)
                .await;
            if text.as_ref().ok() != Some(old) {
                self.select(false)
            }
        }
        self.paint();
        Ok(())
    }
    fn paint(&self) {
        if self.window == 0 || !self.size.visible() || self.frame.is_none() {
            self.draw.send_replace(None);
            return;
        }
        let frame = self.frame.as_ref().unwrap().clone();
        let cursor = ((frame.cursor.row - frame.first) as u32) << 16 | u32::from(frame.cursor.col);
        if self.shared.cursor.swap(cursor, Ordering::AcqRel) != cursor {
            self.shared.events.wake.signal()
        }
        self.draw.send_replace(Some(Scene {
            crop: self.cropped * i32::from(frame.size.cell_height) / 120,
            frame,
            selection: self.range(),
            size: self.size,
            generation: self.generation,
            #[cfg(debug_assertions)]
            device: self.device,
            preedit: self.preedit.clone(),
            focus: self.focus,
            view: self.id,
        }));
    }
    async fn write(&mut self, input: Input) -> Result<()> {
        let Some(shell) = &self.shell else {
            return Ok(());
        };
        let history = self.frame.as_ref().is_some_and(|f| f.first != 0);
        shell.write(input, true).await?;
        self.typed = true;
        self.select(false);
        if history {
            self.refresh().await?
        } else {
            self.paint()
        }
        Ok(())
    }
    async fn key(&mut self, k: input::Stroke) -> Result<()> {
        if k.up() && self.consumed.remove(&k.vk) {
            return Ok(());
        }
        // Once a copy has cleared the selection, repeats of the same press
        // must not turn into an interrupt. A new press after release can.
        if !k.up() && k.letter == Some('C') && self.consumed.contains(&k.vk) {
            return Ok(());
        }
        use moke_domain::keyboard::{TerminalShortcut::*, windows_shortcut};
        let shortcut = windows_shortcut(
            k.letter,
            k.ctrl(),
            k.shift(),
            k.alt(),
            self.end.is_some() && !self.pasting(),
        );
        if !k.up() && shortcut == Some(Interrupt) && self.pasting() {
            self.finish_transfer(Err("cancelled")).await;
            self.early.clear();
            self.consumed.clear();
            self.select(false);
        }
        if !k.up()
            && k.vk == 13
            && k.shift()
            && !k.ctrl()
            && !k.alt()
            && self
                .shell
                .as_ref()
                .and_then(|s| s.control.as_ref())
                .is_some_and(|c| input::other_foreground(c.process_id()))
        {
            self.consumed.insert(k.vk);
            return self.write(Input::Bytes(vec![10])).await;
        }
        if !k.up() && shortcut == Some(Copy) {
            self.consumed.insert(k.vk);
            if self.end.is_none() {
                return Ok(());
            }
            return self.start_transfer(true, 0, Default::default()).await;
        }
        if !k.up()
            && (shortcut == Some(Paste) || (k.shift() && !k.ctrl() && !k.alt() && k.vk == 45))
        {
            self.consumed.insert(k.vk);
            return self.start_transfer(false, 0, Default::default()).await;
        }
        if !k.up() && k.shift() && !k.ctrl() && !k.alt() && matches!(k.vk, 33 | 34) {
            self.consumed.insert(k.vk);
            return self
                .scroll((i32::from(self.size.grid().rows) - 1) * if k.vk == 33 { 1 } else { -1 })
                .await;
        }
        let input = input::encode(k);
        if k.up() || matches!(k.vk, 16..=18) {
            if let Some(s) = &self.shell {
                s.write(input, false).await?
            }
            return Ok(());
        }
        self.write(input).await
    }
    async fn scroll(&mut self, lines: i32) -> Result<()> {
        if let (Some(shell), Some(frame)) = (&self.shell, &self.frame) {
            shell.scroll(lines, frame).await?;
            self.cropped = 0;
            self.refresh().await?;
        }
        Ok(())
    }
    async fn pointer(&mut self, p: Pointer) -> Result<()> {
        let Some(f) = self.frame.as_ref() else {
            return Ok(());
        };
        let g = f.size;
        let x =
            ((p.x - self.size.padding()) / i32::from(g.cell_width)).clamp(0, i32::from(g.cols) - 1);
        let crop = self.cropped * i32::from(g.cell_height) / 120;
        let y = ((p.y - self.size.px(10) as i32 + crop) / i32::from(g.cell_height))
            .clamp(0, i32::from(g.rows) - 1 + i32::from(crop > 0));
        let shift = p.modifiers & input::SHIFT != 0;
        let mouse = f.modes.mouse && (!shift || self.mouse_button != 0) && !self.drag;
        if !f.modes.mouse {
            self.mouse_button = 0;
        }
        let mut steps = 1;
        if p.action == 3 {
            let factor = if mouse { 1 } else { input::wheel_lines(g.rows) };
            if !mouse && (!f.alternate || shift) {
                self.wheel = 0;
                let (lines, cropped) = advance(
                    f.first,
                    f.history,
                    self.cropped,
                    p.delta.saturating_mul(factor),
                );
                if lines != 0 {
                    let Some(shell) = &self.shell else {
                        return Ok(());
                    };
                    shell.scroll(lines, f).await?;
                    self.cropped = cropped;
                    self.refresh().await?;
                } else if self.cropped != cropped {
                    self.cropped = cropped;
                    self.paint();
                }
                return Ok(());
            }
            self.wheel = self.wheel.saturating_add(p.delta.saturating_mul(factor));
            let lines = (self.wheel / 120).clamp(-1024, 1024);
            self.wheel %= 120;
            if lines == 0 {
                return Ok(());
            }
            steps = lines.unsigned_abs() as usize;
            if !mouse {
                if f.alternate && !shift {
                    let key = if lines > 0 { "DPAD_UP" } else { "DPAD_DOWN" };
                    return self
                        .write(Input::Encode(
                            VtInput::Physical {
                                key: key.into(),
                                modifiers: 0,
                            },
                            steps,
                        ))
                        .await;
                }
                return self.scroll(lines).await;
            }
        }
        if mouse {
            let button = match p.action {
                3 => {
                    if p.delta > 0 {
                        64
                    } else {
                        65
                    }
                }
                1 => {
                    self.mouse_button = p.button;
                    p.button.saturating_sub(1)
                }
                2 | 4 if self.mouse_button != 0 => std::mem::take(&mut self.mouse_button) - 1,
                0 if f.modes.any_motion || (self.mouse_button != 0 && f.modes.button_motion) => {
                    32 + if self.mouse_button == 0 {
                        3
                    } else {
                        self.mouse_button - 1
                    }
                }
                _ => return Ok(()),
            };
            let code = button
                | if p.modifiers & 8 != 0 { 16 } else { 0 }
                | if p.modifiers & 16 != 0 { 8 } else { 0 };
            if let Some(shell) = &self.shell {
                shell
                    .write(
                        Input::Encode(
                            VtInput::Mouse {
                                button: code as u8,
                                x: x + 1,
                                y: y + 1,
                                pressed: !matches!(p.action, 2 | 4),
                            },
                            steps,
                        ),
                        false,
                    )
                    .await?;
            }
            return Ok(());
        }
        if p.action == 1 && p.button == 1 {
            let mark = Mark {
                row: i64::from(y + f.first) + f.shift as i64,
                col: x as u16,
            };
            self.select(false);
            self.anchor = Some(mark);
            self.drag = true;
            self.paint();
        } else if self.drag && p.action == 0 {
            if p.y < 0 || p.y >= self.size.height as i32 {
                self.scroll(if p.y < 0 { 1 } else { -1 }).await?;
            }
            let f = self.frame.as_ref().unwrap();
            let mark = Mark {
                row: i64::from(y + f.first) + f.shift as i64,
                col: x as u16,
            };
            if self.end.is_none() && self.anchor == Some(mark) {
                return Ok(());
            }
            self.end = Some(mark);
            self.select(true);
            self.paint();
        } else if self.drag && matches!(p.action, 2 | 4) {
            self.drag = false;
            if let Some((a, b)) = self.range()
                && let Some(s) = &self.shell
            {
                match s.selected(f.clone(), a, b).await {
                    Ok(text) => self.selected_text = Some(text),
                    Err(_) => {
                        self.select(false);
                        self.paint();
                    }
                }
            }
        }
        Ok(())
    }
}

// The engine holds a content anchor at the first partially visible line.
// The renderer only needs to translate the grid within that line.
fn advance(first: i32, history: usize, cropped: i32, units: i32) -> (i32, i32) {
    let from_bottom = (-first * 120 - cropped)
        .saturating_add(units)
        .clamp(0, history as i32 * 120);
    let rows = (from_bottom + 119) / 120;
    (first + rows, rows * 120 - from_bottom)
}

#[test]
fn fine_scroll_keeps_the_fraction_when_changing_direction() {
    assert_eq!(advance(0, 10, 0, 8), (1, 112));
    assert_eq!(advance(-1, 10, 112, -4), (0, 116));
    assert_eq!(advance(-1, 10, 116, -8), (-1, 0));
    assert_eq!(advance(-1, 10, 112, 112), (0, 0));
    assert_eq!(advance(-9, 10, 0, 240), (1, 0));
}
