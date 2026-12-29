// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! The panel stays in the UI apartment. Only the DXGI chain crosses threads.
#[cfg(debug_assertions)]
mod fault;
pub(super) mod material;
use super::*;
use moke_vt::{Frame, Point, Width};
use std::{collections::HashMap, time::Duration};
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
    pub palette: moke_domain::colors::Palette,
    pub high_contrast: bool,
    pub crop: i32,
    pub underline: Arc<[moke_vt::Span]>,
    pub selection: Option<(Point, Point)>,
    pub highlights: moke_desktop::find::Highlights,
    pub size: Size,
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
    crop: i32,
    size: Size,
    generation: u64,
}

impl Presented {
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
            crop: s.crop,
            size: s.size,
            generation: s.generation,
        }
    }
}

impl Shared {
    pub(super) fn show_frame(&self, scene: Option<&Scene>) {
        *self.presented.lock().unwrap_or_else(|e| e.into_inner()) =
            scene.map(Presented::from).unwrap_or_default();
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

pub async fn render(shared: Arc<Shared>, mut frames: tokio::sync::watch::Receiver<Option<Scene>>) {
    // Drop the opaque device before the screen thread's COM apartment.
    let mut canvas = material::Renderer::default();
    let mut gpu: Option<Device> = None;
    let mut warned = false;
    'frame: while frames.changed().await.is_ok() {
        let Some(mut next) = frames.borrow_and_update().clone() else {
            shared.show_frame(None);
            gpu = None;
            canvas.reset();
            shared
                .chain
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            continue;
        };
        let mut delay = 50;
        loop {
            if shared.events.closing.load(Ordering::Acquire) || frames.has_changed().is_err() {
                return;
            }

            if let Some((generation, target)) = shared.drawing() {
                if generation != next.generation {
                    continue 'frame;
                }
                gpu = None;
                let first = !canvas.current(&next);
                if canvas.present(&next, &target).is_err() {
                    shared.show_frame(None);
                    if canvas.fail(target.token) {
                        shared.events.notify(
                            next.view,
                            "surfaceFallback",
                            serde_json::json!(target.token),
                        );
                    }
                } else {
                    shared.show_frame(Some(&next));
                    if !first {
                        continue 'frame;
                    }
                    shared.events.notify(
                        next.view,
                        "surfaceReady",
                        serde_json::json!(target.token),
                    );
                    if warned {
                        shared
                            .events
                            .notify(next.view, "recovered", serde_json::json!("render"));
                        warned = false;
                    }
                }
                continue 'frame;
            }
            canvas.reset();
            let result = (|| -> Result<()> {
                #[cfg(debug_assertions)]
                if fault::injected(
                    gpu.as_ref()
                        .and_then(|d| d.last.as_ref())
                        .map(|s| (s.view, s.device)),
                    next.view,
                    next.device,
                ) {
                    return Err(DXGI_ERROR_DEVICE_REMOVED.into());
                }
                let new = gpu.as_ref().is_none_or(|d| d.generation != next.generation);
                if gpu.is_none() {
                    gpu = Some(Device::new(&next)?)
                }
                let device = gpu.as_mut().unwrap();
                if new {
                    device.generation = next.generation;
                    device.last = None;
                }
                device.present(&next)?;
                shared.show_frame(Some(&next));
                if new {
                    *shared.chain.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some((next.generation, device.chain.clone()));
                    shared.events.wake.signal();
                    #[cfg(debug_assertions)]
                    shared
                        .events
                        .notify(next.view, "device", serde_json::json!(next.device));
                }
                Ok(())
            })();
            if result.is_ok() {
                if warned {
                    shared
                        .events
                        .notify(next.view, "recovered", serde_json::json!("render"));
                    warned = false;
                }
                break;
            }
            shared.show_frame(None);
            gpu = None;
            if delay >= 800 && !warned {
                warned = true;
                shared
                    .events
                    .notify(next.view, "error", serde_json::json!("render"));
            }
            // Newer content replaces the pending scene, never the retry deadline.
            let retry = tokio::time::sleep(Duration::from_millis(delay));
            tokio::pin!(retry);
            loop {
                tokio::select! {
                    biased;
                    _ = &mut retry => break,
                    result = frames.changed() => {
                        if result.is_err() { return; }
                        let Some(current) = frames.borrow_and_update().clone() else {
                            shared.chain.lock().unwrap_or_else(|e| e.into_inner()).take();
                            continue 'frame;
                        };
                        next = current;
                    }
                }
            }
            delay = (delay * 2).min(1600);
        }
    }
}

type Rgb = [u8; 3];
fn channels(rgb: u32) -> Rgb {
    let [_, r, g, b] = rgb.to_be_bytes();
    [r, g, b]
}
fn packed([r, g, b]: Rgb) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}
fn system(index: Gdi::SYS_COLOR_INDEX) -> Rgb {
    let [r, g, b, _] = unsafe { Gdi::GetSysColor(index) }.to_le_bytes();
    [r, g, b]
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

// Preserve ANSI entries changed by the terminal program. The seed is the
// shared default, even when this window is showing the light palette.
pub fn display_palette(
    frame: &Frame,
    mut palette: moke_domain::colors::Palette,
) -> moke_domain::colors::Palette {
    let seed = moke_domain::colors::palette("default", "");
    for (index, base) in seed.ansi.into_iter().enumerate() {
        let current = packed(frame.colors[index]);
        if current != base {
            palette.ansi[index] = current;
        }
    }
    palette
}

impl Scene {
    fn paper(&self) -> Rgb {
        if self.size.light == 2 {
            return system(Gdi::COLOR_WINDOW);
        }
        channels(self.palette.bg)
    }
    fn ink(&self) -> Rgb {
        if self.size.light == 2 {
            return system(Gdi::COLOR_WINDOWTEXT);
        }
        channels(self.palette.fg)
    }
    fn palette(&self, index: i32, default: Rgb) -> Rgb {
        if self.size.light == 2 {
            return default;
        }
        match index {
            -1 => default,
            0..=15 => channels(self.palette.ansi[index as usize]),
            16..=255 => self.frame.colors[index as usize],
            _ => [(index >> 16) as u8, (index >> 8) as u8, index as u8],
        }
    }
    fn cursor_line(&self) -> i32 {
        self.frame.cursor.row - self.frame.first
    }
    fn selected(&self, row: i32, col: u16) -> bool {
        self.selection
            .is_some_and(|(a, b)| (a.row, a.col) <= (row, col) && (row, col) <= (b.row, b.col))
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

#[derive(Default)]
struct Layouts {
    // A bounded cache of short runs. Larger text is transient.
    cells: HashMap<(char, usize), IDWriteTextLayout>,
    formats: Vec<IDWriteTextFormat>,
}
impl Layouts {
    fn for_size(text: &IDWriteFactory, s: Size) -> Result<Self> {
        unsafe {
            let mut layouts = Layouts::default();
            let mut fonts = None;
            text.GetSystemFontCollection(&mut fonts, false)?;
            let mut found = windows_core::BOOL::default();
            if let Some(fonts) = fonts {
                let mut index = 0;
                fonts.FindFamilyName(w!("Cascadia Mono"), &mut index, &mut found)?;
            }
            let family = if found.as_bool() {
                w!("Cascadia Mono")
            } else {
                w!("Consolas")
            };
            for style in 0..4 {
                let fmt = text.CreateTextFormat(
                    family,
                    None,
                    if style & 1 != 0 {
                        DWRITE_FONT_WEIGHT_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    if style & 2 != 0 {
                        DWRITE_FONT_STYLE_ITALIC
                    } else {
                        DWRITE_FONT_STYLE_NORMAL
                    },
                    DWRITE_FONT_STRETCH_NORMAL,
                    s.half_points() as f32 * s.dpi as f32 / 144.,
                    w!(""),
                )?;
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                layouts.formats.push(fmt);
            }
            Ok(layouts)
        }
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

struct Device {
    chain: IDXGISwapChain1,
    target: Option<ID2D1RenderTarget>,
    factory: ID2D1Factory,
    text: IDWriteFactory,
    layouts: Layouts,
    size: Size,
    last: Option<Scene>,
    generation: u64,
}
impl Device {
    fn new(scene: &Scene) -> Result<Self> {
        unsafe {
            let d3d = rendering_device()?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            // Bound the queue without delaying the first change after an idle interval.
            dxgi.cast::<IDXGIDevice1>()?.SetMaximumFrameLatency(1)?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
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
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let chain = factory.CreateSwapChainForComposition(&d3d, &desc, None)?;
            Ok(Self {
                chain,
                target: None,
                factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                text: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                layouts: Default::default(),
                size: scene.size,
                last: None,
                generation: scene.generation,
            })
        }
    }
    fn configure(&mut self, s: Size) -> Result<()> {
        unsafe {
            if (s.width, s.height) != (self.size.width, self.size.height) {
                self.target = None;
                self.chain.ResizeBuffers(
                    2,
                    s.width,
                    s.height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            if self.target.is_none() || self.size.dpi != s.dpi || self.size.font != s.font {
                let scale = 96. / s.dpi as f32;
                self.chain
                    .cast::<IDXGISwapChain2>()?
                    .SetMatrixTransform(&DXGI_MATRIX_3X2_F {
                        _11: scale,
                        _22: scale,
                        ..Default::default()
                    })?;
                let surface: IDXGISurface = self.chain.GetBuffer(0)?;
                self.target = Some(self.factory.CreateDxgiSurfaceRenderTarget(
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
                self.layouts = Layouts::for_size(&self.text, s)?;
            }
            self.size = s;
            Ok(())
        }
    }

    fn present(&mut self, scene: &Scene) -> Result<()> {
        self.configure(scene.size)?;
        let f = &scene.frame;
        let full = self.last.as_ref().is_none_or(|old| {
            scene.size.light == 2
                || old.size != scene.size
                || old.crop != scene.crop
                || old.palette != scene.palette
                || old.high_contrast != scene.high_contrast
                || old.frame.colors != f.colors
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
                text: &self.text,
                layouts: &mut self.layouts,
                factory: &self.factory,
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
        w: f32,
        h: f32,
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
            let key = (first, style);
            let cached = if single {
                self.layouts.cells.get(&key)
            } else {
                None
            };
            let layout = match cached {
                Some(layout) => layout.clone(),
                None => {
                    let units = text.encode_utf16().collect::<Vec<_>>();
                    let layout =
                        self.text
                            .CreateTextLayout(&units, &self.layouts.formats[style], w, h)?;
                    if single {
                        if self.layouts.cells.len() >= 4096 {
                            self.layouts.cells.clear()
                        }
                        self.layouts.cells.insert(key, layout.clone());
                    }
                    layout
                }
            };
            self.brush.SetColor(&color(ink, 1.));
            self.target.DrawTextLayout(
                point(x, y),
                &layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
        Ok(())
    }

    fn row(&mut self, s: &Scene, row: &moke_vt::Row, line: i32, y: f32) -> Result<()> {
        if s.high_contrast && s.size.light != 2 {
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
        let cursor = f.visible && line == s.cursor_line() && s.preedit.is_empty();
        // Fill the whole row before drawing ink, so overhangs survive.
        for background in [true, false] {
            let mut run: Option<(f32, f32, Rgb)> = None;
            for c in &row.cells {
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
                if flags & 4 != 0 && s.size.light != 2 {
                    for i in 0..3 {
                        fg[i] = ((fg[i] as u16 + bg[i] as u16) / 2) as u8;
                    }
                }
                let selected = s.selected(line + f.first, c.col);
                if selected {
                    bg = if s.size.light == 2 {
                        fg = system(Gdi::COLOR_HIGHLIGHTTEXT);
                        system(Gdi::COLOR_HIGHLIGHT)
                    } else if s.size.light == 0 {
                        [49, 78, 121]
                    } else {
                        [177, 211, 254]
                    };
                }
                if !selected
                    && let Some(Some(mark)) = s
                        .highlights
                        .get(line as usize)
                        .and_then(|row| row.get(c.col as usize))
                {
                    use moke_vt::engine::Highlight;
                    (fg, bg) = match (mark, s.size.light) {
                        (Highlight::Focus, 2) => (
                            system(Gdi::COLOR_HIGHLIGHTTEXT),
                            system(Gdi::COLOR_HIGHLIGHT),
                        ),
                        (Highlight::Match, 2) => {
                            (system(Gdi::COLOR_WINDOW), system(Gdi::COLOR_WINDOWTEXT))
                        }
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
                let bright =
                    (bg[0] as u32 * 299 + bg[1] as u32 * 587 + bg[2] as u32 * 114) > 128000;
                let caret = if s.size.light == 2 {
                    fg
                } else if bright {
                    [20; 3]
                } else {
                    [246; 3]
                };
                let shape = if s.focus { f.shape } else { 3 };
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
                    self.glyph(&c.text, (flags & 3) as usize, point(x, y), width, h, fg)?;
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
            self.glyph(&s.preedit, 0, point(x, y), width, h, s.ink())?;
            self.fill(rect(x, y + h - 1., width, 1.), s.ink(), 1.);
        }
        Ok(())
    }
}
