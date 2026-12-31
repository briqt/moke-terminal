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
    pub failed_binding: Option<u64>,
}

impl Panel {
    pub fn detach(self) {
        self.surface.retire();
        let _ = graphics::bind(&self.panel, None);
    }

    pub fn poll(&mut self, view: u64, shared: &Shared) {
        if !self.size.visible() {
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
        if graphics::bind(&self.panel, Some(&chain)).is_ok() {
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

#[derive(Default)]
struct Frames {
    generation: u64,
    serial: u64,
    scene: Option<Arc<Scene>>,
    confirmed: u64,
    shown: Presented,
}

#[derive(Default)]
pub(super) struct Surface {
    pub binding: u64,
    pub retired: AtomicBool,
    frames: Mutex<Frames>,
    pub chain: Mutex<Option<(u64, IDXGISwapChain1)>>,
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
        Arc::new(Self {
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
        self.set_drawing(None);
    }

    pub fn submit(&self, shared: &Shared, generation: u64, size: Size, scene: Option<Scene>) {
        let mut frames = self.frames();
        if frames.generation != generation || self.retired.load(Ordering::Acquire) {
            return;
        }
        frames.serial += 1;
        let empty = scene.is_none();
        if empty {
            // An ended session with no saved rows has no presentation to wait for.
            frames.shown = Presented::blank(generation, size);
            frames.confirmed = frames.serial;
        } else {
            if frames.shown.cell == 0 {
                frames.shown = Presented::default();
            }
            #[cfg(test)]
            self.submissions.fetch_add(1, Ordering::Relaxed);
        }
        frames.scene = scene.map(Arc::new);
        drop(frames);
        shared.repaint.notify_one();
        if empty && size.visible() {
            shared.events.wake.signal();
        }
    }

    pub fn latest(&self, after: u64) -> Option<(u64, Option<Arc<Scene>>)> {
        let frames = self.frames();
        (frames.serial != after).then(|| (frames.serial, frames.scene.clone()))
    }

    pub fn waiting(&self) -> bool {
        let frames = self.frames();
        frames.scene.is_some() && frames.confirmed != frames.serial
    }

    pub fn presented(&self) -> Presented {
        self.frames().shown.clone()
    }

    pub fn confirm(&self, shared: &Shared, serial: u64, scene: &Scene) -> bool {
        let next = Presented::from(scene);
        let mut frames = self.frames();
        if frames.generation != scene.generation
            || serial == frames.confirmed
            || serial != frames.serial
            || !frames
                .scene
                .as_ref()
                .is_some_and(|s| std::ptr::eq(s.as_ref(), scene))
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
        self.frames().scene.clone().expect("queued scene")
    }

    pub fn show(&self, shared: &Shared) {
        let (serial, scene) = self.latest(0).unwrap();
        assert!(self.confirm(shared, serial, &scene.unwrap()));
    }
}
