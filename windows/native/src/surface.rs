// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One mailbox per panel binding. The apartment owns the panel itself.
use super::*;
use graphics::{Presented, Scene};
#[cfg(test)]
use std::sync::atomic::AtomicU64;

pub(super) struct Panel {
    pub panel: IUnknown,
    pub window: usize,
    pub generation: u64,
    pub size: Size,
    pub surface: Arc<Surface>,
    failed_binding: Option<u64>,
    attached: Option<IDXGISwapChain1>,
}

impl Panel {
    pub fn new(window: usize, panel: IUnknown, generation: u64) -> Self {
        Self {
            window,
            panel,
            generation,
            size: Size::default(),
            surface: Surface::new(generation),
            failed_binding: None,
            attached: None,
        }
    }

    pub fn replace(&mut self, generation: u64, window: usize) {
        let next = Surface::for_panel(self.surface.panel, generation);
        self.surface.retire();
        if let Some((_, drawing)) = self.surface.drawing() {
            next.set_drawing(Some((generation, drawing)));
            self.surface.set_drawing(None);
        }
        self.surface = next;
        self.generation = generation;
        self.window = window;
        self.failed_binding = None;
        self.size = Size::default();
    }

    pub fn attached(&self) -> bool {
        self.attached.is_some()
    }

    pub fn unbind(&mut self) -> windows_core::Result<()> {
        if !self.attached() {
            return Ok(());
        }
        graphics::bind(&self.panel, None)?;
        self.attached = None;
        Ok(())
    }

    pub fn detach(mut self) {
        self.surface.retire();
        self.surface.set_drawing(None);
        let _ = self.unbind();
    }

    pub fn poll(&mut self, view: u64, shared: &Shared) {
        if !self.size.visible() || self.surface.retired.load(Ordering::Acquire) {
            return;
        }
        // COM may pump messages. Leave a chain published during the call alone.
        let Some(chain) = self
            .surface
            .chain
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(generation, _)| *generation == self.generation)
            .map(|(_, chain)| chain.clone())
        else {
            return;
        };
        if self.attached == chain || graphics::bind(&self.panel, chain.as_ref()).is_ok() {
            self.attached = chain.clone();
            if self.failed_binding.take() == Some(self.generation) {
                shared
                    .events
                    .notify(view, "recovered", serde_json::json!("surface"));
            }
            let mut mailbox = self.surface.chain.lock().unwrap_or_else(|e| e.into_inner());
            if mailbox.as_ref().is_some_and(|(generation, pending)| {
                *generation == self.generation && *pending == chain
            }) {
                mailbox.take();
            }
        } else if self.failed_binding.replace(self.generation) != Some(self.generation) {
            shared
                .events
                .notify(view, "error", serde_json::json!("surface"));
        }
    }
}

#[derive(Clone, Default)]
pub(super) enum Picture {
    #[default]
    Hidden,
    Blank {
        view: u64,
        generation: u64,
        paper: Rgb,
    },
    Content(Arc<Scene>),
}

#[derive(Default)]
struct Frames {
    generation: u64,
    serial: u64,
    picture: Picture,
    confirmed: u64,
    // A submitted picture and a free buffer are separate facts. Only
    // the renderer owns the chain; a reset releases this binding's wait.
    capacity: std::sync::Weak<AtomicBool>,
    shown: Presented,
}

#[derive(Default)]
pub(super) struct Surface {
    pub panel: u64,
    pub binding: u64,
    pub retired: AtomicBool,
    frames: Mutex<Frames>,
    pub chain: Mutex<Option<(u64, Option<IDXGISwapChain1>)>>,
    drawing: Mutex<Option<(u64, Arc<graphics::material::Drawing>)>>,
    pub cursor: AtomicU32,
    pub mouse: AtomicU32,
    pub selected: AtomicBool,
    #[cfg(test)]
    pub captures: AtomicU64,
    #[cfg(test)]
    pub submissions: AtomicU64,
}

impl Surface {
    pub fn new(binding: u64) -> Arc<Self> {
        Self::for_panel(binding, binding)
    }
    pub fn for_panel(panel: u64, binding: u64) -> Arc<Self> {
        Arc::new(Self {
            panel,
            binding,
            frames: Mutex::new(Frames {
                generation: binding,
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    fn frames(&self) -> std::sync::MutexGuard<'_, Frames> {
        self.frames.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn reset(&self, generation: u64) {
        let mut frames = self.frames();
        *frames = Frames {
            generation,
            serial: frames.serial + 1,
            ..Default::default()
        };
        drop(frames);
        self.chain.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    pub fn retire(&self) {
        self.retired.store(true, Ordering::Release);
        self.reset(0);
    }

    pub fn clear(&self, shared: &Shared, view: u64, generation: u64, size: Size, paper: Rgb) {
        let mut frames = self.frames();
        if frames.generation != generation || self.retired.load(Ordering::Acquire) {
            return;
        }
        frames.serial += 1;
        frames.picture = if size.visible() {
            Picture::Blank {
                view,
                generation,
                paper,
            }
        } else {
            Picture::Hidden
        };
        frames.shown = Presented::blank(generation, size);
        frames.confirmed = frames.serial;
        drop(frames);
        shared.repaint.notify_one();
        if size.visible() {
            shared.events.wake.signal();
        }
    }

    pub fn submit(&self, shared: &Shared, scene: Scene) {
        let mut frames = self.frames();
        if frames.generation != scene.generation || self.retired.load(Ordering::Acquire) {
            return;
        }
        frames.serial += 1;
        if frames.shown.cell == 0 {
            frames.shown = Presented::default();
        }
        #[cfg(test)]
        self.submissions.fetch_add(1, Ordering::Relaxed);
        frames.picture = Picture::Content(Arc::new(scene));
        drop(frames);
        shared.repaint.notify_one();
    }

    pub fn latest(&self, after: u64) -> Option<(u64, Picture)> {
        let frames = self.frames();
        (frames.serial != after).then(|| (frames.serial, frames.picture.clone()))
    }

    pub fn waiting(&self) -> bool {
        let frames = self.frames();
        matches!(frames.picture, Picture::Content(_))
            && (frames.confirmed != frames.serial
                || frames
                    .capacity
                    .upgrade()
                    .is_some_and(|ready| !ready.load(Ordering::Acquire)))
    }

    pub fn has_picture(&self, generation: u64) -> bool {
        let frames = self.frames();
        !self.retired.load(Ordering::Acquire)
            && frames.shown.generation == generation
            && frames.shown.cell != 0
    }

    pub fn presented(&self) -> Presented {
        self.frames().shown.clone()
    }

    pub fn confirm(
        &self,
        shared: &Shared,
        serial: u64,
        scene: &Scene,
        capacity: std::sync::Weak<AtomicBool>,
    ) -> bool {
        let next = Presented::from(scene);
        let mut frames = self.frames();
        if frames.generation != scene.generation
            || serial == frames.confirmed
            || serial != frames.serial
            || !matches!(&frames.picture, Picture::Content(s) if std::ptr::eq(s.as_ref(), scene))
            || self.retired.load(Ordering::Acquire)
        {
            return false;
        }
        let shown = &frames.shown;
        let moved = shown.watched != next.watched
            || shown.crop != next.crop
            || shown.size != next.size
            || shown.cell != next.cell
            || shown.generation != next.generation;
        frames.shown = next;
        frames.confirmed = serial;
        frames.capacity = capacity;
        drop(frames);
        shared.frame_shown.notify_one();
        if moved {
            shared.events.wake.signal();
        }
        true
    }

    pub fn strip(
        &self,
        size: Size,
        generation: u64,
        reach: u32,
        was: i32,
        prefer_bottom: bool,
    ) -> i32 {
        use moke_desktop::notice::{Rows, below};
        let shown = self.presented();
        if !size.visible()
            || shown.generation != generation
            || shown.size != size
            || (shown.cell == 0 && !prefer_bottom)
        {
            return BUSY;
        }
        let rows = Rows {
            height: size.height as i32,
            top: size.px(10) as i32 - shown.crop,
            cell: i32::from(shown.cell),
        };
        let was = (was >= 0).then_some(was == 1);
        i32::from(below(shown.watched, rows, reach as i32, was, prefer_bottom))
    }
    pub fn drawing(&self) -> Option<(u64, Arc<graphics::material::Drawing>)> {
        self.drawing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn set_drawing(&self, target: Option<(u64, Arc<graphics::material::Drawing>)>) {
        let old = std::mem::replace(
            &mut *self.drawing.lock().unwrap_or_else(|e| e.into_inner()),
            target,
        );
        // A final COM Release may pump messages.
        drop(old);
    }
}

#[cfg(test)]
impl Surface {
    pub fn scene(&self) -> Arc<Scene> {
        let Picture::Content(scene) = self.frames().picture.clone() else {
            panic!("missing scene")
        };
        scene
    }

    pub fn show(&self, shared: &Shared) {
        let (serial, Picture::Content(scene)) = self.latest(0).unwrap() else {
            panic!("missing scene")
        };
        assert!(self.confirm(shared, serial, &scene, Default::default()));
    }
}
