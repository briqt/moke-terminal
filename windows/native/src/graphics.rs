// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The panel stays in the UI apartment. Only the DXGI chain crosses threads.
#[cfg(debug_assertions)]
mod fault;
mod latency;
pub(super) mod material;
pub(super) mod text;
use super::*;
use crate::surface::Picture;
use moke_vt::{Frame, Point, Width};
use std::{collections::HashMap, time::Duration};
use text::{Layouts, Room};
use windows::Win32::Graphics::Gdi;
use windows::Win32::{
    Foundation::{HMODULE, RECT},
    Graphics::{
        Direct2D::{Common::*, *},
        Direct3D::*,
        Direct3D11::*,
        DirectWrite::*,
        Dxgi::{Common::*, *},
    },
};
use windows_core::{GUID, HRESULT, Result, w};
use windows_numerics::Vector2;

#[derive(Clone)]
pub struct Scene {
    pub frame: Arc<Frame>,
    pub colors: Arc<Colors>,
    /// These, with what the program changed.
    pub table: moke_vt::Palette,
    pub crop: i32,
    pub underline: Arc<[moke_vt::Span]>,
    pub selection: Option<(Point, Point)>,
    pub highlights: moke_desktop::find::Highlights,
    pub size: Size,
    /// Counts the changes of the system's text settings.
    pub text: u32,
    pub generation: u64,
    #[cfg(debug_assertions)]
    pub device: u64,
    pub preedit: String,
    pub focus: bool,
    pub view: u64,
}

// Fine scrolling can present the same frame at several different offsets.
#[derive(Clone, Default)]
pub struct Presented {
    frame: std::sync::Weak<Frame>,
    pub(super) watched: moke_desktop::notice::Watched,
    pub(super) crop: i32,
    pub(super) cell: u16,
    pub(super) size: Size,
    pub(super) generation: u64,
}

impl Presented {
    /// Bottom left of the cursor cell in the picture actually on screen.
    pub(super) fn menu_point(&self, size: Size, generation: u64) -> Option<(i32, i32)> {
        if generation != self.generation || size != self.size || !size.visible() {
            return None;
        }
        let frame = self.frame.upgrade()?;
        let row = frame.cursor.row - frame.first;
        if !frame.visible || row < 0 || row as usize >= frame.rows.len() {
            return None;
        }
        let height = i32::from(frame.size.cell_height);
        let margin = size.px(10) as i32;
        let bottom = (margin + i32::from(frame.size.rows) * height).min(size.height as i32);
        let y = margin + (row + 1) * height - self.crop;
        let x = size.padding() + i32::from(frame.cursor.col) * i32::from(frame.size.cell_width);
        if bottom <= margin || y <= margin || y - height >= bottom || x >= size.width as i32 {
            return None;
        }
        Some((x, y.min(bottom - 1)))
    }

    pub fn matches(&self, frame: &Arc<Frame>, crop: i32, size: Size, generation: u64) -> bool {
        self.generation == generation
            && self.size == size
            && self.crop == crop
            && self.frame.ptr_eq(&Arc::downgrade(frame))
    }
}

impl From<&Scene> for Presented {
    fn from(s: &Scene) -> Self {
        Self {
            frame: Arc::downgrade(&s.frame),
            watched: moke_desktop::notice::Watched::new(&s.frame, s.crop > 0),
            crop: s.crop,
            cell: s.frame.size.cell_height,
            size: s.size,
            generation: s.generation,
        }
    }
}

impl Presented {
    pub(super) fn blank(generation: u64, size: Size) -> Self {
        Self {
            generation,
            size,
            ..Self::default()
        }
    }
}

pub fn bind(panel: &IUnknown, chain: Option<&IDXGISwapChain1>) -> Result<()> {
    // ISwapChainPanelNative, the first method after IUnknown is SetSwapChain.
    const IID: GUID = GUID::from_u128(0x63aad0b8_7c24_40ff_85a8_640d944cc325);
    unsafe {
        let mut raw = ptr::null_mut();
        panel.query(&IID, &mut raw).ok()?;
        let native = IUnknown::from_raw(raw);
        let table = *(raw as *const *const *const c_void);
        let set: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
            std::mem::transmute(*table.add(3));
        let result = set(
            Interface::as_raw(&native),
            chain.map_or(ptr::null_mut(), Interface::as_raw),
        );
        result.ok()
    }
}

pub fn refresh_period() -> Duration {
    unsafe {
        let dc = Gdi::GetDC(None);
        let hz = Gdi::GetDeviceCaps(Some(dc), Gdi::VREFRESH);
        Gdi::ReleaseDC(None, dc);
        Duration::from_secs_f64(1. / if hz > 1 { hz as f64 } else { 60. })
    }
}

#[derive(Default)]
struct Output {
    serial: u64,
    opaque: Option<Target>,
    canvas: material::Renderer,
    retry: Option<tokio::time::Instant>,
    delay: u64,
    warned: bool,
    check_device: bool,
}

impl Output {
    // An empty or failed session has no first frame. Erase the old
    // contents on the panel itself without handing the old grid to it.
    fn clear(
        &mut self,
        shared: &Shared,
        surface: &Surface,
        view: u64,
        generation: u64,
        paper: Rgb,
    ) -> bool {
        if let Some((id, target)) = surface.drawing() {
            if id != generation {
                return true;
            }
            self.opaque = None;
            if self.canvas.clear(&target, paper).is_err() && self.canvas.fail(target.token) {
                shared
                    .events
                    .notify(view, "surfaceFallback", serde_json::json!(target.token));
            }
        } else if self.opaque.as_ref().is_some_and(|d| !d.latency.ready()) {
            return false;
        } else if self
            .opaque
            .as_mut()
            .is_none_or(|output| output.clear(paper).is_err())
        {
            self.check_device = self.opaque.is_some();
            self.opaque = None;
            *surface.chain.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, None));
            shared.events.wake.signal();
        }
        true
    }

    fn draw(
        &mut self,
        shared: &Arc<Shared>,
        surface: &Surface,
        gpu: &mut Option<Device>,
        fonts: &mut Fonts,
    ) {
        // A surface can be hidden or switch to a material while its
        // previous chain is still pending. Those changes never wait.
        let Some((serial, picture)) = surface.latest(self.serial) else {
            return;
        };
        if surface.retired.load(Ordering::Acquire) {
            self.retry = None;
            return;
        }
        let next = match picture {
            Picture::Hidden => {
                *self = Self {
                    serial,
                    ..Default::default()
                };
                return;
            }
            Picture::Blank {
                view,
                generation,
                paper,
            } => {
                self.retry = None;
                if self.clear(shared, surface, view, generation, paper) {
                    self.serial = serial;
                }
                return;
            }
            Picture::Content(next) => next,
        };
        if let Some((generation, target)) = surface.drawing() {
            if generation != next.generation {
                self.retry = None;
                return;
            }
            self.opaque = None;
            self.retry = None;
            self.serial = serial;
            let first = !self.canvas.current(&next);
            if self.canvas.present(&next, &target, fonts).is_err() {
                if self.canvas.fail(target.token) {
                    shared.events.notify(
                        next.view,
                        "surfaceFallback",
                        serde_json::json!(target.token),
                    );
                }
                return;
            }
            if first {
                shared
                    .events
                    .notify(next.view, "surfaceReady", serde_json::json!(target.token));
            }
        } else {
            self.canvas.reset();
            if self
                .retry
                .is_some_and(|at| at > tokio::time::Instant::now())
            {
                return;
            }
            self.retry = None;
            let result = (|| -> Result<bool> {
                #[cfg(debug_assertions)]
                if fault::injected(
                    self.opaque
                        .as_ref()
                        .and_then(|d| d.last.as_ref())
                        .map(|s| (s.view, s.device)),
                    next.view,
                    next.device,
                ) {
                    return Err(DXGI_ERROR_DEVICE_REMOVED.into());
                }
                if gpu.is_none() {
                    *gpu = Some(Device::new()?);
                }
                let device = gpu.as_mut().unwrap();
                let publish = self
                    .opaque
                    .as_ref()
                    .is_none_or(|d| d.generation != next.generation);
                if self.opaque.is_none() {
                    self.opaque = Some(Target::new(device, &next, shared)?);
                }
                let output = self.opaque.as_mut().unwrap();
                if !output.latency.ready() {
                    return Ok(false);
                }
                output.present(device, fonts, &next)?;
                output.generation = next.generation;
                if publish && !surface.retired.load(Ordering::Acquire) {
                    *surface.chain.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some((next.generation, Some(output.chain.clone())));
                    shared.events.wake.signal();
                    #[cfg(debug_assertions)]
                    shared
                        .events
                        .notify(next.view, "device", serde_json::json!(next.device));
                }
                Ok(true)
            })();
            if matches!(result, Ok(false)) {
                return;
            }
            if result.is_err() {
                self.check_device = true;
                self.opaque = None;
                self.delay = (self.delay * 2).clamp(50, 1600);
                self.retry = Some(tokio::time::Instant::now() + Duration::from_millis(self.delay));
                if self.delay >= 800 && !self.warned {
                    self.warned = true;
                    shared
                        .events
                        .notify(next.view, "error", serde_json::json!("render"));
                }
                return;
            }
        }
        self.serial = serial;
        self.retry = None;
        self.delay = 0;
        let capacity = self
            .opaque
            .as_ref()
            .map(|t| t.latency.capacity())
            .unwrap_or_default();
        surface.confirm(shared, serial, &next, capacity);
        if std::mem::take(&mut self.warned) {
            shared
                .events
                .notify(next.view, "recovered", serde_json::json!("render"));
        }
    }
}

pub async fn render(
    shared: Arc<Shared>,
    mut roster: tokio::sync::watch::Receiver<Vec<Arc<Surface>>>,
) {
    let mut outputs = Vec::<(Arc<Surface>, Output)>::new();
    let mut gpu: Option<Device> = None;
    let mut fonts = Fonts::default();
    loop {
        let deadline = outputs.iter().filter_map(|(_, o)| o.retry).min();
        tokio::select! {
            biased;
            changed = roster.changed() => {
                if changed.is_err() { return; }
                // The window lists the current view first. A panel change
                // releases the target, a binding change only resets delivery.
                let visible = roster.borrow_and_update().clone();
                outputs = visible.into_iter().map(|surface| {
                    let output = outputs.iter().position(|(s, _)| s.panel == surface.panel)
                        .map(|i| {
                            let (old, mut output) = outputs.swap_remove(i);
                            if old.binding != surface.binding {
                                output.serial = 0;
                                output.retry = None;
                                output.delay = 0;
                                output.warned = false;
                            }
                            output
                        }).unwrap_or_default();
                    (surface, output)
                }).collect();
            }
            _ = shared.repaint.notified() => {}
            _ = tokio::time::sleep_until(deadline.unwrap_or_else(tokio::time::Instant::now)), if deadline.is_some() => {}
        }
        let mut lost = false;
        for (surface, output) in &mut outputs {
            if shared.events.closing.load(Ordering::Acquire) {
                return;
            }
            output.draw(&shared, surface, &mut gpu, &mut fonts);
            if std::mem::take(&mut output.check_device)
                && gpu
                    .as_ref()
                    .is_some_and(|d| unsafe { d.d3d.GetDeviceRemovedReason().is_err() })
            {
                lost = true;
                break;
            }
        }
        // Lost devices invalidate even the idle panels. Their latest scenes
        // are retained by their own mailboxes and can be replayed immediately.
        if lost {
            for (_, output) in &mut outputs {
                if output.opaque.take().is_some() {
                    output.serial = 0;
                }
            }
            gpu = None;
            shared.repaint.notify_one();
        }
    }
}

fn channels(rgb: u32) -> Rgb {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r, g, b]
}
fn packed([r, g, b]: Rgb) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}
fn color([r, g, b]: Rgb, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a,
    }
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn bright([r, g, b]: Rgb) -> bool {
    r as u32 * 299 + g as u32 * 587 + b as u32 * 114 > 128000
}

impl Scene {
    fn contrast(&self) -> bool {
        self.colors.look == Look::Contrast
    }
    fn paper(&self) -> Rgb {
        self.table[257]
    }
    fn ink(&self) -> Rgb {
        self.table[256]
    }
    fn palette(&self, index: i32, default: Rgb) -> Rgb {
        if self.contrast() {
            return default;
        }
        match index {
            -1 => default,
            0..=255 => self.table[index as usize],
            _ => [(index >> 16) as u8, (index >> 8) as u8, index as u8],
        }
    }
    /// The cursor, or a neutral one where its cell would hide it.
    fn caret(&self, ground: Rgb) -> Rgb {
        let own = self.table[258];
        if bright(ground) != bright(own) {
            own
        } else if bright(own) {
            [0; 3]
        } else {
            [255; 3]
        }
    }
    fn cursor_line(&self) -> i32 {
        self.frame.cursor.row - self.frame.first
    }
    fn selected(&self, row: i32, col: u16) -> bool {
        self.selection
            .is_some_and(|(a, b)| (a.row, a.col) <= (row, col) && (row, col) <= (b.row, b.col))
    }
    fn highlight(&self, line: i32, col: u16) -> Option<moke_vt::engine::Highlight> {
        *self.highlights.get(line as usize)?.get(col as usize)?
    }
    /// The room of a symbol of one cell. Text and wide characters have none.
    fn room(&self, cells: &[moke_vt::Cell], line: i32, cursor: bool) -> Option<Room> {
        use moke_vt::engine::{Borrow, symbol};
        let cell = cells.first()?;
        let mut chars = cell.text.chars();
        if cell.width != Width::Single
            || !chars.next().is_some_and(|c| symbol(c as u32))
            || chars.next().is_some()
        {
            return None;
        }
        let side = |c: &moke_vt::Cell| {
            let reversed = self.frame.modes.reverse ^ (c.style.flags & 16 != 0);
            Borrow {
                style: c.style,
                background: packed(if reversed {
                    self.palette(c.style.fg, self.ink())
                } else {
                    self.palette(c.style.bg, self.paper())
                }),
                covered: self.selected(line + self.frame.first, c.col)
                    || self.highlight(line, c.col).is_some(),
                cursor: cursor && c.col == self.frame.cursor.col,
            }
        };
        let blank = cells.get(1).filter(|next| match next.width {
            Width::Padding => true,
            Width::Single => matches!(next.text.as_str(), "" | " "),
            _ => false,
        });
        Some(match blank {
            Some(next) if side(cell).mask(side(next)) == 3 => Room::Next,
            _ => Room::Cell,
        })
    }
    fn changed(&self, old: &Self, line: usize) -> bool {
        let n = line as i32;
        self.frame.rows.get(line) != old.frame.rows.get(line)
            || self.highlights.get(line) != old.highlights.get(line)
            || ((n == self.cursor_line() || n == old.cursor_line())
                && (self.frame.cursor != old.frame.cursor
                    || self.frame.first != old.frame.first
                    || self.frame.shape != old.frame.shape
                    || self.frame.visible != old.frame.visible
                    || self.preedit != old.preedit
                    || self.focus != old.focus))
            || (self.underline.as_ref(), self.frame.first)
                != (old.underline.as_ref(), old.frame.first)
                && [self, old]
                    .iter()
                    .any(|s| s.underline.iter().any(|span| span.row == n + s.frame.first))
            || (self.selection, self.frame.first) != (old.selection, old.frame.first)
                && [self, old].iter().any(|s| {
                    s.selection
                        .is_some_and(|(a, b)| (a.row..=b.row).contains(&(n + s.frame.first)))
                })
    }
}

fn rendering_device() -> Result<ID3D11Device> {
    unsafe {
        let mut d3d = None;
        let mut create = |driver| {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )
        };
        create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
        Ok(d3d.unwrap())
    }
}

#[derive(Default)]
struct Fonts {
    text: Option<IDWriteFactory>,
    layouts: Layouts,
    style: Option<(u32, u32, u32)>,
}

impl Fonts {
    fn for_scene(&mut self, scene: &Scene) -> Result<(&IDWriteFactory, &mut Layouts)> {
        if self.text.is_none() {
            self.text = Some(unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? });
        }
        let text = self.text.as_ref().unwrap();
        let style = (scene.size.font, scene.size.dpi, scene.text);
        if self.style != Some(style) {
            self.layouts = Layouts::for_size(text, scene.size)?;
            self.style = Some(style);
        }
        Ok((text, &mut self.layouts))
    }
}

struct Device {
    d3d: ID3D11Device,
    chains: IDXGIFactory2,
    factory: ID2D1Factory,
}
impl Device {
    fn new() -> Result<Self> {
        unsafe {
            let d3d = rendering_device()?;
            let dxgi: IDXGIDevice1 = d3d.cast()?;
            let chains = dxgi.GetAdapter()?.GetParent()?;
            Ok(Self {
                d3d,
                chains,
                factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
            })
        }
    }
}

struct Target {
    latency: latency::Latency,
    chain: IDXGISwapChain1,
    target: Option<ID2D1RenderTarget>,
    size: Size,
    last: Option<Arc<Scene>>,
    text: u32,
    generation: u64,
}
impl Target {
    fn new(device: &Device, scene: &Scene, shared: &Arc<Shared>) -> Result<Self> {
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: scene.size.width,
                Height: scene.size.height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let chain = device
                .chains
                .CreateSwapChainForComposition(&device.d3d, &desc, None)?;
            Ok(Self {
                latency: latency::Latency::new(&chain, shared)?,
                chain,
                target: None,
                size: scene.size,
                last: None,
                text: scene.text,
                generation: 0, // published after the first successful draw
            })
        }
    }
    fn clear(&mut self, paper: Rgb) -> Result<()> {
        debug_assert!(self.latency.ready());
        let Some(target) = &self.target else {
            return Ok(());
        };
        self.last = None;
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&color(paper, 1.)));
            target.EndDraw(None, None)?;
            self.chain
                .Present1(0, DXGI_PRESENT(0), &DXGI_PRESENT_PARAMETERS::default())
                .ok()?;
            self.latency.arm();
            Ok(())
        }
    }

    fn configure(&mut self, device: &Device, layouts: &Layouts, scene: &Scene) -> Result<()> {
        let s = scene.size;
        let text = self.text != scene.text;
        unsafe {
            if (s.width, s.height) != (self.size.width, self.size.height) {
                self.target = None;
                self.chain.ResizeBuffers(
                    2,
                    s.width,
                    s.height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
                )?;
            }
            if text || self.target.is_none() || self.size.dpi != s.dpi || self.size.font != s.font {
                let scale = 96. / s.dpi as f32;
                self.chain
                    .cast::<IDXGISwapChain2>()?
                    .SetMatrixTransform(&DXGI_MATRIX_3X2_F {
                        _11: scale,
                        _22: scale,
                        ..Default::default()
                    })?;
                let surface: IDXGISurface = self.chain.GetBuffer(0)?;
                self.target = Some(device.factory.CreateDxgiSurfaceRenderTarget(
                    &surface,
                    &D2D1_RENDER_TARGET_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_IGNORE,
                        },
                        dpiX: 96.,
                        dpiY: 96.,
                        ..Default::default()
                    },
                )?);
                layouts.smooth(self.target.as_ref().unwrap());
                self.text = scene.text;
            }
            self.size = s;
            Ok(())
        }
    }

    fn present(&mut self, device: &Device, fonts: &mut Fonts, scene: &Arc<Scene>) -> Result<()> {
        debug_assert!(self.latency.ready());
        let (text, layouts) = fonts.for_scene(scene)?;
        self.configure(device, layouts, scene)?;
        let f = &scene.frame;
        let full = self.last.as_ref().is_none_or(|old| {
            old.generation != scene.generation
                || old.size != scene.size
                || old.text != scene.text
                || old.crop != scene.crop
                || old.colors != scene.colors
                || old.table != scene.table
                || old.frame.size != f.size
                || old.frame.modes.reverse != f.modes.reverse
        });
        let s = scene.size;
        let h = i32::from(f.size.cell_height);
        let margin = s.px(10) as i32;
        let mut dirty = Vec::new();
        unsafe {
            let target = self.target.as_ref().unwrap();
            if !full
                && self.last.as_ref().is_some_and(|old| {
                    Arc::ptr_eq(&old.frame, &scene.frame)
                        && old.selection == scene.selection
                        && old.highlights == scene.highlights
                        && old.underline == scene.underline
                        && old.preedit == scene.preedit
                        && old.focus == scene.focus
                })
            {
                return Ok(());
            }
            let brush = target.CreateSolidColorBrush(&color(scene.ink(), 1.), None)?;
            let mut painter = Painter {
                target,
                brush,
                text,
                layouts,
                factory: &device.factory,
            };
            target.BeginDraw();
            if full {
                target.Clear(Some(&color(scene.paper(), 1.)))
            }
            let bottom = (margin + i32::from(f.size.rows) * h).min(s.height as i32);
            let clip = rect(
                0.,
                margin as f32,
                s.width as f32,
                (bottom - margin).max(0) as f32,
            );
            target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            for (i, row) in f.rows.iter().enumerate() {
                if !full && !scene.changed(self.last.as_ref().unwrap(), i) {
                    continue;
                }
                let top = margin + h * i as i32 - scene.crop;
                if top >= bottom {
                    break;
                }
                let start = top.max(margin);
                let end = (top + h).min(bottom);
                if start >= end {
                    continue;
                }
                dirty.push(RECT {
                    left: 0,
                    top: start,
                    right: s.width as i32,
                    bottom: end,
                });
                if !full {
                    painter.fill(
                        rect(0., top as f32, s.width as f32, h as f32),
                        scene.paper(),
                        1.,
                    );
                }
                painter.row(scene, row, i as i32, top as f32)?;
            }
            target.PopAxisAlignedClip();
            target.EndDraw(None, None)?;
            if full || !dirty.is_empty() {
                let mut params = DXGI_PRESENT_PARAMETERS::default();
                if !full {
                    params.DirtyRectsCount = dirty.len() as u32;
                    params.pDirtyRects = dirty.as_mut_ptr();
                }
                timing::mark("present.begin");
                self.chain.Present1(0, DXGI_PRESENT(0), &params).ok()?;
                timing::mark("present.end");
                self.latency.arm();
            }
        }
        self.last = Some(scene.clone());
        Ok(())
    }
}
struct Painter<'a> {
    target: &'a ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    text: &'a IDWriteFactory,
    layouts: &'a mut Layouts,
    factory: &'a ID2D1Factory,
}
impl Painter<'_> {
    fn fill(&self, rect: D2D_RECT_F, c: Rgb, a: f32) {
        unsafe {
            self.brush.SetColor(&color(c, a));
            self.target.FillRectangle(&rect, &self.brush);
        }
    }
    fn glyph(
        &mut self,
        text: &str,
        style: usize,
        origin: Vector2,
        (w, h): (f32, f32),
        room: Option<Room>,
        ink: Rgb,
    ) -> Result<()> {
        let (x, y) = (origin.X, origin.Y);
        let mut chars = text.chars();
        let Some(first) = chars.next() else {
            return Ok(());
        };
        let single = chars.next().is_none();
        if single && first == ' ' {
            return Ok(());
        }
        unsafe {
            if single && moke_glyph::classify(first as u32) {
                let cell = moke_glyph::Cell {
                    w: w as _,
                    h: h as _,
                    light: (h / 16.).round().max(1.) as _,
                };
                for op in moke_glyph::geometry(first as u32, cell).prims {
                    use moke_glyph::{Op, Prim};
                    match op {
                        Prim::Rect {
                            x0,
                            y0,
                            x1,
                            y1,
                            alpha,
                        } => self.fill(
                            rect(
                                x + x0 as f32,
                                y + y0 as f32,
                                (x1 - x0) as f32,
                                (y1 - y0) as f32,
                            ),
                            ink,
                            alpha as f32 / 255.,
                        ),
                        Prim::Fill(path) => {
                            let geometry = self.factory.CreatePathGeometry()?;
                            let sink = geometry.Open()?;
                            for part in path {
                                match part {
                                    Op::Move(a, b) => sink
                                        .BeginFigure(point(x + a, y + b), D2D1_FIGURE_BEGIN_FILLED),
                                    Op::Line(a, b) => sink.AddLine(point(x + a, y + b)),
                                    Op::Cubic(a, b, c, d, e, f) => {
                                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                                            point1: point(x + a, y + b),
                                            point2: point(x + c, y + d),
                                            point3: point(x + e, y + f),
                                        })
                                    }
                                    Op::Close => sink.EndFigure(D2D1_FIGURE_END_CLOSED),
                                }
                            }
                            sink.Close()?;
                            self.brush.SetColor(&color(ink, 1.));
                            self.target.FillGeometry(&geometry, &self.brush, None);
                        }
                    }
                }
                return Ok(());
            }
            let glyph = self.layouts.glyph(self.text, text, style, (w, h), room)?;
            self.brush.SetColor(&color(ink, 1.));
            self.target.DrawTextLayout(
                point(x + glyph.x, y),
                &glyph.layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
        Ok(())
    }

    fn row(&mut self, s: &Scene, row: &moke_vt::Row, line: i32, y: f32) -> Result<()> {
        if s.colors.high {
            self.draw_row::<true>(s, row, line, y)
        } else {
            self.draw_row::<false>(s, row, line, y)
        }
    }

    fn draw_row<const HIGH: bool>(
        &mut self,
        s: &Scene,
        row: &moke_vt::Row,
        line: i32,
        y: f32,
    ) -> Result<()> {
        let f = &s.frame;
        let w = f.size.cell_width as f32;
        let h = f.size.cell_height as f32;
        let left = s.size.padding() as f32;
        let shape = moke_desktop::session::cursor_shape(f.visible, f.shape, s.focus);
        let cursor = shape.is_some() && line == s.cursor_line() && s.preedit.is_empty();
        let shape = shape.unwrap_or_default();
        // Fill the whole row before drawing ink, so overhangs survive.
        for background in [true, false] {
            let mut run: Option<(f32, f32, Rgb)> = None;
            for (index, c) in row.cells.iter().enumerate() {
                if matches!(c.width, Width::Tail | Width::Padding) {
                    continue;
                }
                let x = left + c.col as f32 * w;
                let width = if c.width == Width::Double { 2. * w } else { w };
                let style = c.style;
                let flags = style.flags;
                let mut fg = s.palette(style.fg, s.ink());
                let mut bg = s.palette(style.bg, s.paper());
                let reversed = f.modes.reverse ^ (flags & 16 != 0);
                if reversed {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if flags & 4 != 0 && !s.contrast() {
                    for i in 0..3 {
                        fg[i] = ((fg[i] as u16 + bg[i] as u16) / 2) as u8;
                    }
                }
                let selected = s.selected(line + f.first, c.col);
                if selected {
                    fg = s.colors.selected.0.unwrap_or(fg);
                    bg = s.colors.selected.1;
                }
                if !selected && let Some(mark) = s.highlight(line, c.col) {
                    use moke_vt::engine::Highlight;
                    (fg, bg) = match (mark, s.contrast()) {
                        (Highlight::Focus, true) => {
                            (s.colors.selected.0.unwrap_or(fg), s.colors.selected.1)
                        }
                        (Highlight::Match, true) => (s.paper(), s.ink()),
                        (Highlight::Focus, _) => ([35, 26, 11], [255, 188, 62]),
                        (Highlight::Match, _) => (
                            fg,
                            std::array::from_fn(|i| {
                                ((u16::from(bg[i]) * 2 + [255, 188, 62][i]) / 3) as u8
                            }),
                        ),
                    };
                }
                let here = cursor
                    && (c.col == f.cursor.col
                        || (c.width == Width::Double && c.col + 1 == f.cursor.col));
                let caret = if here && !s.contrast() {
                    s.caret(bg)
                } else {
                    fg
                };
                if here && shape == 1 {
                    fg = bg;
                    bg = caret;
                }
                if background {
                    let solid =
                        material::solid(bg, s.paper(), reversed, selected, here && shape == 1);
                    if solid
                        && let Some((_, end, old)) = &mut run
                        && *end == x
                        && *old == bg
                    {
                        *end += width;
                        continue;
                    }
                    if let Some((start, end, old)) = run.take() {
                        self.fill(rect(start, y, end - start, h), old, 1.);
                    }
                    if solid {
                        run = Some((x, x + width, bg));
                    }
                    continue;
                }
                if flags & 32 == 0 {
                    if HIGH {
                        fg = channels(moke_vt::engine::high_contrast(
                            style,
                            &c.text,
                            packed(fg),
                            packed(bg),
                        ));
                    }
                    let room = s.room(&row.cells[index..], line, cursor);
                    let origin = point(x, y);
                    self.glyph(&c.text, (flags & 3) as usize, origin, (width, h), room, fg)?;
                    if flags & 64 != 0 {
                        self.fill(rect(x, y + (h / 2.).round(), width, 1.), fg, 1.)
                    }
                    if flags & 128 != 0 {
                        self.fill(rect(x, y, width, 1.), fg, 1.)
                    }
                    let line_color = s.palette(style.underline, fg);
                    let base = y + h - 2.;
                    match (flags >> 8) & 7 {
                        1 => self.fill(rect(x, base, width, 1.), line_color, 1.),
                        2 => {
                            for dy in [0., -2.] {
                                self.fill(rect(x, base + dy, width, 1.), line_color, 1.)
                            }
                        }
                        3..=5 => {
                            for i in 0..width as usize {
                                let dx = i as f32;
                                let phase = (x + dx) as usize;
                                let dy = match (flags >> 8) & 7 {
                                    3 => [0., -1., -2., -1.][phase % 4],
                                    4 if phase.is_multiple_of(3) => 0.,
                                    5 if phase % 8 < 5 => 0.,
                                    _ => continue,
                                };
                                self.fill(rect(x + dx, base + dy, 1., 1.), line_color, 1.);
                            }
                        }
                        _ if s.underline.iter().any(|span| {
                            span.row == line + f.first && (span.start..span.end).contains(&c.col)
                        }) =>
                        {
                            self.fill(rect(x, base, width, 1.), fg, 1.)
                        }
                        _ => {}
                    }
                }
                if here {
                    match shape {
                        0 => self.fill(rect(x, y, 2., h), caret, 1.),
                        2 => self.fill(rect(x, y + h - 2., width, 2.), caret, 1.),
                        3 => {
                            for r in [
                                rect(x, y, width, 1.),
                                rect(x, y + h - 1., width, 1.),
                                rect(x, y, 1., h),
                                rect(x + width - 1., y, 1., h),
                            ] {
                                self.fill(r, caret, 1.)
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some((start, end, old)) = run {
                self.fill(rect(start, y, end - start, h), old, 1.);
            }
        }
        if line == s.cursor_line() && !s.preedit.is_empty() {
            let x = left + f.cursor.col as f32 * w;
            let width = s
                .preedit
                .chars()
                .map(|c| if c.is_ascii() { w } else { 2. * w })
                .sum::<f32>();
            self.fill(rect(x, y, width, h), s.paper(), 1.);
            self.glyph(&s.preedit, 0, point(x, y), (width, h), None, s.ink())?;
            self.fill(rect(x, y + h - 1., width, 1.), s.ink(), 1.);
        }
        Ok(())
    }
}
