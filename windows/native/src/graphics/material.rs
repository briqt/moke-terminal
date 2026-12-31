// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Draw directly into an agile composition surface. XAML and its visual tree
//! stay with the UI thread. The screen thread alone enters a drawing session.
use super::*;
use windows::Win32::{
    Foundation::POINT,
    System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, IAgileObject},
};

pub(crate) fn make_device() -> Result<ID2D1Device> {
    let device: IDXGIDevice = rendering_device()?.cast()?;
    unsafe {
        D2D1CreateDevice(
            &device,
            Some(&D2D1_CREATION_PROPERTIES {
                threadingMode: D2D1_THREADING_MODE_MULTI_THREADED,
                ..Default::default()
            }),
        )
    }
}

struct Lease {
    owner: std::sync::Weak<Shared>,
    token: u64,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(shared) = self.owner.upgrade() {
            shared
                .events
                .notify(0, "surfaceReleased", serde_json::json!(self.token));
        }
    }
}

pub(crate) struct Drawing {
    surface: IUnknown,
    opacity: u32,
    pub token: u64,
    lease: Arc<Lease>,
}
impl PartialEq for Drawing {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.lease, &other.lease) && self.opacity == other.opacity
    }
}
// SAFETY: only Drawing::new can construct a Drawing. It requires IAgileObject,
// and only the single screen thread calls BeginDraw/EndDraw.
unsafe impl Send for Drawing {}
unsafe impl Sync for Drawing {}

impl Drawing {
    pub(crate) fn new(
        surface: &IUnknown,
        opacity: u32,
        token: u64,
        old: Option<&Self>,
        owner: &Arc<Shared>,
        unbind: impl FnOnce() -> Result<()>,
    ) -> Result<Self> {
        surface.cast::<IAgileObject>()?;
        const IID: GUID = GUID::from_u128(0x2d6355c2_ad57_4eae_92e4_4c3eff65d578);
        let mut raw = ptr::null_mut();
        unsafe {
            surface.query(&IID, &mut raw).ok()?;
            let surface = IUnknown::from_raw(raw);
            let lease = if let Some(prev) = old.filter(|prev| prev.token == token) {
                if prev.surface != surface {
                    return Err(windows::Win32::Foundation::E_INVALIDARG.into());
                }
                prev.lease.clone()
            } else {
                if old.is_some_and(|prev| prev.surface == surface) {
                    return Err(windows::Win32::Foundation::E_INVALIDARG.into());
                }
                // No release event for a submission that failed admission.
                unbind()?;
                Arc::new(Lease {
                    owner: Arc::downgrade(owner),
                    token,
                })
            };
            Ok(Self {
                surface,
                opacity,
                token,
                lease,
            })
        }
    }
    fn draw(
        &self,
        area: Option<RECT>,
        paint: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
    ) -> Result<()> {
        // ICompositionDrawingSurfaceInterop. The returned context is already
        // drawing and may address an atlas, even for a full update.
        unsafe {
            let raw = self.surface.as_raw();
            let table = *(raw as *const *const *const c_void);
            let begin: unsafe extern "system" fn(
                *mut c_void,
                *const RECT,
                *const GUID,
                *mut *mut c_void,
                *mut POINT,
            ) -> HRESULT = std::mem::transmute(*table.add(3));
            let end: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                std::mem::transmute(*table.add(4));
            let mut offset = POINT::default();
            let mut ctx = ptr::null_mut();
            begin(
                raw,
                area.as_ref().map_or(ptr::null(), ptr::from_ref),
                &ID2D1DeviceContext::IID,
                &mut ctx,
                &mut offset,
            )
            .ok()?;
            let outcome = catch_unwind(AssertUnwindSafe(|| {
                let target = ID2D1DeviceContext::from_raw(ctx);
                let bounds = area.unwrap_or_default();
                target.SetDpi(96., 96.);
                target.SetTransform(&windows_numerics::Matrix3x2::translation(
                    (offset.x - bounds.left) as f32,
                    (offset.y - bounds.top) as f32,
                ));
                paint(&target)
            }));
            let ended = end(raw).ok();
            match outcome {
                Ok(result) => result.and(ended),
                Err(e) => std::panic::resume_unwind(e),
            }
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
#[derive(Default)]
pub(super) struct Renderer {
    last: Option<Arc<Scene>>,
    failed: Option<u64>,
    apartment: Option<Apartment>,
}
impl Renderer {
    pub(super) fn current(&self, scene: &Scene) -> bool {
        self.last
            .as_ref()
            .is_some_and(|s| s.generation == scene.generation)
    }
    pub(super) fn reset(&mut self) {
        self.last = None;
        self.failed = None;
    }
    pub(super) fn fail(&mut self, token: u64) -> bool {
        self.last = None;
        self.failed.replace(token) != Some(token)
    }
    fn initialize(&mut self) -> Result<()> {
        if self.apartment.is_none() {
            unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            }
            self.apartment = Some(Apartment);
        }
        Ok(())
    }
    pub(super) fn clear(&mut self, target: &Drawing, paper: Rgb) -> Result<()> {
        self.initialize()?;
        self.last = None;
        target.draw(None, |ctx| unsafe {
            ctx.Clear(Some(&color(paper, target.opacity as f32 / 100.)));
            Ok(())
        })
    }

    pub(super) fn present(
        &mut self,
        scene: &Arc<Scene>,
        target: &Drawing,
        fonts: &mut Fonts,
    ) -> Result<()> {
        #[cfg(debug_assertions)]
        if fault::injected(
            self.last.as_ref().map(|old| (old.view, old.device)),
            scene.view,
            scene.device,
        ) {
            return Err(DXGI_ERROR_DEVICE_REMOVED.into());
        }
        if self.failed == Some(target.token) {
            return Err(DXGI_ERROR_DEVICE_REMOVED.into());
        }
        self.initialize()?;
        let size = scene.size;
        let frame = &scene.frame;
        let cell = i32::from(frame.size.cell_height);
        let margin = size.px(10) as i32;
        let bottom = (margin + cell * i32::from(frame.size.rows)).min(size.height as i32);
        let previous = self.last.as_ref().filter(|old| {
            old.generation == scene.generation
                && old.view == scene.view
                && old.size == size
                && old.text == scene.text
                && old.crop == scene.crop
                && old.colors == scene.colors
                && old.table == scene.table
                && old.frame.size == frame.size
                && old.frame.modes.reverse == frame.modes.reverse
        });
        let update = if let Some(old) = previous {
            let mut changed = (0..frame.rows.len()).filter(|&i| scene.changed(old, i));
            let Some(first) = changed.next() else {
                return Ok(());
            };
            let last = changed.next_back().unwrap_or(first);
            let top = (margin + first as i32 * cell - scene.crop).max(margin);
            let end = (margin + (last as i32 + 1) * cell - scene.crop).min(bottom);
            if top >= end {
                return Ok(());
            }
            Some(RECT {
                left: 0,
                top,
                right: size.width as i32,
                bottom: end,
            })
        } else {
            None
        };
        let (text, layouts) = fonts.for_scene(scene)?;
        target.draw(update, |ctx| unsafe {
            let brush = ctx.CreateSolidColorBrush(&color(scene.ink(), 1.), None)?;
            let factory = ctx.GetFactory()?;
            layouts.smooth(ctx);
            let mut painter = Painter {
                target: ctx,
                brush,
                text,
                layouts,
                factory: &factory,
            };
            // BeginDraw owns the entire updated rectangle. Clear replaces the
            // previous pixels instead of layering another translucent coat.
            if let Some(r) = update {
                ctx.PushAxisAlignedClip(
                    &rect(
                        0.,
                        r.top as f32,
                        size.width as f32,
                        (r.bottom - r.top) as f32,
                    ),
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            ctx.Clear(Some(&color(scene.paper(), target.opacity as f32 / 100.)));
            if update.is_some() {
                ctx.PopAxisAlignedClip();
            }
            let (top, end) = update.map_or((margin, bottom), |r| (r.top, r.bottom));
            if top >= end {
                return Ok(());
            }
            ctx.PushAxisAlignedClip(
                &rect(0., top as f32, size.width as f32, (end - top) as f32),
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            let paint = frame.rows.iter().enumerate().try_for_each(|(i, row)| {
                let y = margin + cell * i as i32 - scene.crop;
                if y < end && y + cell > top {
                    painter.row(scene, row, i as i32, y as f32)?;
                }
                Ok(())
            });
            ctx.PopAxisAlignedClip();
            paint
        })?;
        self.last = Some(scene.clone());
        Ok(())
    }
}

pub(super) fn solid(bg: Rgb, paper: Rgb, reversed: bool, selected: bool, block: bool) -> bool {
    bg != paper || reversed || selected || block
}

#[test]
fn only_plain_paper_can_show_the_material() {
    let paper = [0; 3];
    assert!(!solid(paper, paper, false, false, false));
    assert!(solid([1, 2, 3], paper, false, false, false));
    assert!(solid(paper, paper, true, false, false));
    assert!(solid(paper, paper, false, true, false));
    assert!(solid(paper, paper, false, false, true));
}

#[test]
fn release_follows_the_last_in_flight_drawing_reference() {
    let shared = Shared::new(Wake(0));
    let binding = Arc::new(Lease {
        owner: Arc::downgrade(&shared),
        token: 31,
    });
    let renderer = binding.clone();
    drop(binding);
    assert!(crate::tests::drain(&shared.events).is_empty());
    drop(renderer);
    assert_eq!(
        crate::tests::drain(&shared.events),
        [serde_json::json!({
            "event":"surfaceReleased", "view":0, "value":31
        })]
    );
}
