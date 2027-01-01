// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The UI can move on while the worker is still drawing. A withdrawn binding
//! must stop delivering pictures immediately, including the one being drawn.
use super::*;

impl Focus {
    pub(super) fn matches(self, other: Self) -> bool {
        self.view == other.view && self.binding == other.binding
    }
}

pub(super) struct Surface {
    pub focus: Focus,
    pub size: Size,
    pub pending: Option<(u64, Option<Drawn>)>,
}

impl Surface {
    pub fn discard<W>(&mut self, shared: &Shared<W>) {
        self.pending = None;
        if let Some(slot) = shared.frames.lock().unwrap().slot(self.focus) {
            slot.clear();
        }
    }
}

/// One delivery slot per binding admitted by the UI.
#[derive(Default)]
pub(super) struct Frames {
    latest: HashMap<u64, Binding>,
    slots: Vec<Slot>,
}

// A busy request may retry the same number. Admission or withdrawal
// closes that number to new requests, independently for each view.
#[derive(Default)]
struct Binding {
    number: u64,
    retry: bool,
}

#[derive(Default)]
struct Slot {
    focus: Focus,
    image: Option<Image>,
    taken: Option<u64>,
    delayed: bool,
}

impl Slot {
    fn clear(&mut self) {
        *self = Self {
            focus: self.focus,
            ..Default::default()
        };
    }
}

impl Frames {
    fn slot(&mut self, focus: Focus) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|s| s.focus.matches(focus))
    }

    pub fn offer(&mut self, focus: Focus, image: Image) -> bool {
        let Some(slot) = self.slot(focus) else {
            return false;
        };
        slot.clear();
        slot.image = Some(image);
        true
    }

    pub fn detach(&mut self, focus: Focus) {
        self.slots.retain(|s| !s.focus.matches(focus));
    }

    // Rejoin the queue behind older pointer events as soon as it has room.
    pub fn retry(&mut self, tx: &mpsc::Sender<Work>) {
        for slot in self.slots.iter_mut().filter(|s| s.delayed) {
            if let Some(serial) = slot.taken
                && tx
                    .try_send(Work::Presented(slot.focus.binding, serial))
                    .is_ok()
            {
                slot.delayed = false;
            }
        }
    }
}

impl<W: Wake + Send + Sync + 'static> Host<W> {
    /// Offer a view before opening its session. A resize keeps the binding.
    pub fn surface(&self, focus: Focus, size: Size) -> i32 {
        if focus.view == 0
            || focus.view >= PREVIEW
            || focus.binding == 0
            || focus.binding >= PREVIEW
            || size.cols < 2
            || size.rows < 2
            || size.cell_width == 0
            || size.cell_height == 0
            || usize::from(size.cols) * usize::from(size.rows) > 1_048_576
        {
            return INVALID;
        }
        let mut frames = self.shared.frames.lock().unwrap();
        if frames.slot(focus).is_some() {
            return self.post(Work::Surface(focus, size));
        }
        let latest = frames.latest.entry(focus.view).or_default();
        if focus.binding < latest.number || (focus.binding == latest.number && !latest.retry) {
            return OK;
        }
        let status = self.post(Work::Surface(focus, size));
        latest.number = focus.binding;
        latest.retry = status == BUSY;
        if status == OK {
            frames.slots.retain(|s| s.focus.view != focus.view);
            frames.slots.push(Slot {
                focus,
                ..Default::default()
            });
            self.shared
                .interrupt(|owner| owner.view == focus.view && !owner.matches(focus));
        }
        status
    }

    /// Remove just this binding. A late release cannot hide its successor.
    pub fn withdraw(&self, focus: Focus) -> i32 {
        let mut frames = self.shared.frames.lock().unwrap();
        if frames.slot(focus).is_none() {
            let latest = frames.latest.entry(focus.view).or_default();
            if focus.binding >= latest.number {
                latest.number = focus.binding;
                latest.retry = false;
            }
            return OK;
        }
        let status = self.post(Work::Withdraw(focus));
        if status == OK {
            frames.detach(focus);
            self.shared.interrupt(|owner| owner.matches(focus));
        }
        status
    }

    /// Only the current binding receives keyboard input and pastes.
    pub fn current(&self, focus: Focus) -> i32 {
        {
            let mut frames = self.shared.frames.lock().unwrap();
            if frames
                .latest
                .get(&focus.view)
                .is_some_and(|last| last.retry && last.number == focus.binding)
            {
                return BUSY;
            }
            if frames.slot(focus).is_none() {
                return OK;
            }
        }
        let status = self.post(Work::Current(focus));
        if status == OK {
            self.shared.interrupt(|owner| !owner.matches(focus));
        }
        status
    }

    pub fn take_frame(&self) -> Option<Image> {
        let mut frames = self.shared.frames.lock().unwrap();
        let slot = frames
            .slots
            .iter_mut()
            .filter(|s| s.image.is_some())
            .min_by_key(|s| s.image.as_ref().map(|i| i.serial))?;
        let image = slot.image.take()?;
        slot.taken = Some(image.serial);
        Some(image)
    }

    pub fn presented(&self, binding: u64, serial: u64) {
        if matches!(
            self.tx.try_send(Work::Presented(binding, serial)),
            Err(mpsc::error::TrySendError::Full(_))
        ) {
            let mut frames = self.shared.frames.lock().unwrap();
            if let Some(slot) = frames
                .slots
                .iter_mut()
                .find(|s| s.focus.binding == binding && s.taken == Some(serial))
            {
                slot.delayed = true;
                let _ = self.tx.try_send(Work::Check);
            }
        }
    }
}

impl<W: Wake + Send + Sync + 'static> Window<'_, W> {
    pub(super) fn surface(&self, view: u64) -> Option<&Surface> {
        self.surfaces.iter().find(|s| s.focus.view == view)
    }

    pub(super) fn initial_size(&self, view: u64) -> Size {
        self.surface(view)
            .map(|s| s.size)
            .or_else(|| self.panes.get(&view).map(|p| p.size))
            .unwrap_or(INITIAL_SIZE)
    }

    pub(super) async fn show(&mut self, focus: Focus, size: Size) {
        if self.hidden.contains_key(&focus.view) {
            self.shared.frames.lock().unwrap().detach(focus);
            return;
        }
        if let Some(old) = self.surface(focus.view).map(|s| s.focus)
            && !old.matches(focus)
        {
            self.withdraw(old).await;
        }
        if let Some(s) = self.surfaces.iter_mut().find(|s| s.focus.matches(focus)) {
            if s.size != size {
                s.discard(self.shared);
                s.size = size;
            }
        } else {
            self.surfaces.push(Surface {
                focus,
                size,
                pending: None,
            });
        }
        self.activate(focus.view).await;
        if let Some(p) = self.panes.get_mut(&focus.view) {
            p.show(true, focus.binding, size).await;
        }
    }

    pub(super) async fn leave_current(&mut self) {
        let old = std::mem::take(&mut self.current);
        self.finish_input(old.view, paste::End::Replace).await;
        if let Some(p) = self.panes.get_mut(&old.view) {
            p.session.moved_on();
            p.composing = false;
        }
    }

    pub(super) async fn select(&mut self, focus: Focus) {
        let Some(index) = self.surfaces.iter().position(|s| s.focus.matches(focus)) else {
            return;
        };
        if let Some(tab) = self.workspace.tab(focus.view) {
            if tab.visible(Some(focus.view)) != focus.view {
                return;
            }
            self.layout.selected = Some(focus.view);
        } else if focus.view <= self.high {
            return;
        }
        // A new surface can precede admission. It is not a saved selection yet.
        if self.current.matches(focus) {
            return;
        }
        self.leave_current().await;
        self.surfaces.swap(0, index);
        self.current = focus;
        // Invalidate clipboard escapes begun while another pane had the keyboard.
        if let Some(p) = self.panes.get_mut(&focus.view)
            && p.window_epoch.is_some()
        {
            p.window_epoch = None;
            self.activate(focus.view).await;
        }
    }

    pub(super) async fn withdraw(&mut self, focus: Focus) {
        let Some(i) = self.surfaces.iter().position(|s| s.focus.matches(focus)) else {
            return;
        };
        let s = self.surfaces.remove(i);
        self.shared.frames.lock().unwrap().detach(focus);
        if self.current.matches(focus) {
            self.leave_current().await;
        }
        if let Some(p) = self.panes.get_mut(&focus.view) {
            p.close_find(focus.binding, &self.shared.events).await;
            p.show(false, focus.binding, s.size).await;
        }
    }

    pub(super) async fn hide(&mut self, view: u64) {
        if let Some(latest) = self.shared.frames.lock().unwrap().latest.get_mut(&view) {
            latest.retry = false;
        }
        if let Some(s) = self.surface(view) {
            self.withdraw(s.focus).await;
        }
    }
}
