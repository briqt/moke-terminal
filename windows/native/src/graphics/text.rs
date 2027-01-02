// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Layouts for the text of single cells. Icons and symbols that text fonts
//! lack come from the fonts shipped with the app.
use super::*;
use windows_core::{HSTRING, PCWSTR};

/// Files beside the app, in order of preference. They are not registered with Windows.
const SYMBOL_FONTS: [(&str, PCWSTR); 2] = [
    ("noto_sans_symbols2.ttf", w!("Noto Sans Symbols 2")),
    ("symbols_nerd_font.ttf", w!("Symbols Nerd Font Mono")),
];

fn symbol_fallback(text: &IDWriteFactory) -> Result<IDWriteFontFallback> {
    let folder = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("fonts")))
        .unwrap_or_default();
    unsafe {
        let text: IDWriteFactory5 = text.cast()?;
        let files = text.CreateFontSetBuilder()?;
        for (name, _) in SYMBOL_FONTS {
            let path = HSTRING::from(folder.join(name).as_os_str());
            files.AddFontFile(&text.CreateFontFileReference(&path, None)?)?;
        }
        let fonts = text.CreateFontCollectionFromFontSet(&files.CreateFontSet()?)?;
        let fallback = text.CreateFontFallbackBuilder()?;
        let ranges = [DWRITE_UNICODE_RANGE {
            first: 0x2000,
            last: 0x10ffff,
        }];
        for (_, family) in SYMBOL_FONTS {
            fallback.AddMapping(&ranges, &[family.0], &fonts, None, None, 1.)?;
        }
        fallback.AddMappings(&text.GetSystemFontFallback()?)?;
        fallback.CreateFontFallback()
    }
}

/// The system's gamma and contrast for text. The user can change them while the app runs.
pub fn settings() -> Option<[f32; 3]> {
    unsafe {
        let text: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let now: IDWriteRenderingParams1 = text.CreateRenderingParams().ok()?.cast().ok()?;
        Some([
            now.GetGamma(),
            now.GetEnhancedContrast(),
            now.GetGrayscaleEnhancedContrast(),
        ])
    }
}

/// The room a symbol of one cell may use: its own cell, or a blank one after it as well.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Room {
    Cell,
    Next,
}

#[derive(Clone)]
pub struct Glyph {
    pub layout: IDWriteTextLayout,
    pub x: f32,
}

/// Scale and origin of a symbol. Like the text font, one that fits is not moved.
fn fit(advance: f32, ink: (f32, f32), natural: f32, cell: f32, room: f32) -> (f32, f32) {
    let (left, right) = ink;
    let width = advance.max(right) - left.min(0.);
    if !width.is_finite() || width <= natural.max(cell) {
        return (1., 0.);
    }
    let scale = (room / width).min(1.);
    let centered = (cell - advance * scale) / 2.;
    let x = centered.min(room - right * scale).max(-left * scale);
    (scale, x)
}

#[derive(Default)]
pub struct Layouts {
    rendering: Option<IDWriteRenderingParams>,
    // A bounded cache of short runs. Larger text is transient.
    cells: HashMap<(char, usize, Option<Room>), Glyph>,
    text: Vec<IDWriteTextFormat>,
    symbols: Vec<IDWriteTextFormat>,
    size: f32,
    advance: f32,
    height: f32,
    baseline: f32,
}
impl Layouts {
    pub fn for_size(text: &IDWriteFactory, s: Size) -> Result<Self> {
        unsafe {
            let mut layouts = Layouts {
                rendering: Some(text.CreateRenderingParams()?),
                size: s.half_points() as f32 * s.dpi as f32 / 144.,
                ..Default::default()
            };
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
            let format = |style: usize| -> Result<IDWriteTextFormat> {
                let format = text.CreateTextFormat(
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
                    layouts.size,
                    w!(""),
                )?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                Ok(format)
            };
            layouts.text = (0..4).map(format).collect::<Result<_>>()?;
            // Without the shipped files, symbols use the fonts of the system.
            let fallback = symbol_fallback(text).ok();
            layouts.symbols = (0..4).map(format).collect::<Result<_>>()?;

            // Every symbol sits on the baseline of the text font, whatever its own metrics.
            let sample = text.CreateTextLayout(&[u16::from(b'0')], &layouts.text[0], 0., 0.)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            sample.GetMetrics(&mut metrics)?;
            let mut line = [DWRITE_LINE_METRICS::default()];
            sample.GetLineMetrics(Some(&mut line), &mut 0)?;
            layouts.advance = metrics.widthIncludingTrailingWhitespace;
            (layouts.height, layouts.baseline) = (line[0].height, line[0].baseline);
            for format in &layouts.symbols {
                format.SetLineSpacing(
                    DWRITE_LINE_SPACING_METHOD_UNIFORM,
                    layouts.height,
                    layouts.baseline,
                )?;
                if let Some(fallback) = &fallback {
                    format
                        .cast::<IDWriteTextFormat1>()?
                        .SetFontFallback(fallback)?;
                }
            }
            Ok(layouts)
        }
    }

    /// Smooth text like the interface around it. The interface is grayscale, while
    /// Direct2D would use ClearType on an opaque target. Contrast and gamma are the
    /// system's, which include a contrast of their own for grayscale.
    pub fn smooth(&self, target: &ID2D1RenderTarget) {
        unsafe {
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.SetTextRenderingParams(self.rendering.as_ref());
        }
    }

    /// `room` is present for a symbol of one cell.
    pub fn glyph(
        &mut self,
        factory: &IDWriteFactory,
        text: &str,
        style: usize,
        (w, h): (f32, f32),
        room: Option<Room>,
    ) -> Result<Glyph> {
        let mut chars = text.chars();
        let key = chars
            .next()
            .filter(|_| chars.next().is_none())
            .map(|c| (c, style, room));
        if let Some(glyph) = key.and_then(|key| self.cells.get(&key)) {
            return Ok(glyph.clone());
        }
        let units = text.encode_utf16().collect::<Vec<_>>();
        let formats = if room.is_some() {
            &self.symbols
        } else {
            &self.text
        };
        let layout = unsafe { factory.CreateTextLayout(&units, &formats[style], w, h)? };
        let mut x = 0.;
        if let Some(room) = room {
            let width = if room == Room::Next { 2. * w } else { w };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            let scale;
            unsafe {
                layout.GetMetrics(&mut metrics)?;
                let over = layout.GetOverhangMetrics()?;
                (scale, x) = fit(
                    metrics.widthIncludingTrailingWhitespace,
                    (-over.left, w + over.right),
                    self.advance,
                    w,
                    width,
                );
                if scale < 1. {
                    let all = DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: units.len() as u32,
                    };
                    layout.SetFontSize(self.size * scale, all)?;
                    layout.SetLineSpacing(
                        DWRITE_LINE_SPACING_METHOD_UNIFORM,
                        self.height * scale,
                        self.baseline * scale,
                    )?;
                }
            }
        }
        let glyph = Glyph { layout, x };
        if let Some(key) = key {
            if self.cells.len() >= 4096 {
                self.cells.clear()
            }
            self.cells.insert(key, glyph.clone());
        }
        Ok(glyph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(frame: Frame, size: Size) -> Scene {
        Scene {
            colors: Default::default(),
            table: frame.colors,
            crop: 0,
            underline: Default::default(),
            selection: None,
            highlights: Default::default(),
            size,
            text: 0,
            generation: 1,
            #[cfg(debug_assertions)]
            device: 0,
            preedit: String::new(),
            focus: true,
            view: 1,
            frame: Arc::new(frame),
        }
    }

    #[test]
    fn a_picture_uses_the_colors_that_programs_are_told() {
        let size = Size {
            width: 400,
            height: 100,
            dpi: 96,
            ..Default::default()
        };
        let mut terminal = moke_vt::Terminal::new(size.grid(), 100).unwrap();
        let look = |look| Arc::new(Colors::new(&serde_json::Value::Null, look));
        let light = look(Look::Light);
        terminal.set_palette(light.table).unwrap();
        let picture = |terminal: &mut moke_vt::Terminal, colors: &Arc<Colors>| {
            let mut scene = scene(terminal.read_rows(terminal.version(), 0, 1).unwrap(), size);
            scene.table = colors.draw(&scene.frame.colors, &light);
            scene.colors = colors.clone();
            scene
        };
        let s = picture(&mut terminal, &light);
        assert_eq!((s.ink(), s.paper()), (light.table[256], light.table[257]));
        assert_eq!(s.palette(3, s.ink()), light.table[3]);
        assert_eq!(s.palette(0x0a0b0c | 1 << 24, s.ink()), [10, 11, 12]);
        // Black on the light ground, and still seen on a dark cell.
        assert_eq!((s.caret(s.paper()), s.caret([30; 3])), ([0; 3], [255; 3]));

        let change =
            b"\x1b]10;#010203\x07\x1b]11;#fafbfc\x07\x1b]12;#c04000\x07\x1b]4;3;#070809\x07";
        terminal.feed(change).unwrap();
        let s = picture(&mut terminal, &light);
        assert_eq!((s.ink(), s.paper()), ([1, 2, 3], [0xfa, 0xfb, 0xfc]));
        assert_eq!(s.palette(3, s.ink()), [7, 8, 9]);
        assert_eq!(s.caret(s.paper()), [0xc0, 0x40, 0]);
        // A program can change the ground alone, to one as dark as the cursor.
        terminal.feed(b"\x1b]112\x07\x1b]11;#101010\x07").unwrap();
        let s = picture(&mut terminal, &light);
        assert_eq!(s.caret(s.paper()), [255; 3]);

        let system = look(Look::Contrast);
        let s = picture(&mut terminal, &system);
        assert_eq!((s.ink(), s.paper()), (system.table[256], system.table[257]));
        assert_eq!(s.palette(3, s.ink()), s.ink());
    }

    #[test]
    fn symbols_stay_inside_their_room() {
        // An icon as wide as its font size, in cells of 8 pixels.
        assert_eq!(fit(14., (0., 14.), 8.2, 8., 16.), (1., 0.));
        let (scale, x) = fit(14., (0., 14.), 8.2, 8., 8.);
        assert!((scale * 14. - 8.).abs() < 1e-4 && x.abs() < 1e-4);
        // Ink that starts inside its advance moves back to the edge of the cell.
        assert_eq!(fit(14., (2., 12.), 8.2, 8., 16.), (1., -2.));
        // The text font rounds down to a cell. Its glyphs are not resized.
        assert_eq!(fit(8.2, (0.3, 7.9), 8.2, 8., 8.), (1., 0.));
        assert_eq!(fit(14., (f32::MAX, f32::MIN), 8.2, 8., 8.).0, 8. / 14.);
    }

    #[test]
    fn a_symbol_uses_the_blank_after_it_unless_either_is_marked() {
        let size = Size {
            width: 400,
            height: 100,
            dpi: 96,
            ..Default::default()
        };
        let mut terminal = moke_vt::Terminal::new(size.grid(), 16).unwrap();
        terminal
            .feed("\u{f115} a\u{f115}b\u{f115}\x1b[41m \x1b[m中\u{f115} ".as_bytes())
            .unwrap();
        let frame = terminal.read_rows(terminal.version(), 0, 1).unwrap();
        let mut scene = scene(frame, size);
        let room = |scene: &Scene, col: u16| {
            let cells = &scene.frame.rows[0].cells;
            let index = cells.iter().position(|c| c.col == col).unwrap();
            scene.room(&cells[index..], 0, true)
        };
        assert!(room(&scene, 0) == Some(Room::Next));
        assert!(room(&scene, 2).is_none(), "text");
        assert!(room(&scene, 3) == Some(Room::Cell), "text follows");
        assert!(
            room(&scene, 5) == Some(Room::Cell),
            "another background follows"
        );
        assert!(room(&scene, 7).is_none(), "wide character");
        assert!(room(&scene, 9) == Some(Room::Next));
        let at = |col| Point {
            row: scene.frame.first,
            col,
        };
        let (from, to) = (at(1), at(1));
        scene.selection = Some((from, to));
        assert!(room(&scene, 0) == Some(Room::Cell), "selected");
        scene.selection = None;
        Arc::get_mut(&mut scene.frame).unwrap().cursor.col = 1;
        assert!(room(&scene, 0) == Some(Room::Cell), "cursor");
    }

    #[test]
    fn shipped_fonts_draw_symbols_on_the_text_baseline() {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let size = Size {
                dpi: 96,
                font: 24,
                ..Default::default()
            };
            symbol_fallback(&factory).expect("fonts beside the test program");
            let mut layouts = Layouts::for_size(&factory, size).unwrap();
            let mut measure = |text: &str, room| {
                let glyph = layouts.glyph(&factory, text, 0, (100., 40.), room).unwrap();
                let mut metrics = DWRITE_TEXT_METRICS::default();
                glyph.layout.GetMetrics(&mut metrics).unwrap();
                let mut line = [DWRITE_LINE_METRICS::default()];
                glyph
                    .layout
                    .GetLineMetrics(Some(&mut line), &mut 0)
                    .unwrap();
                (
                    metrics.widthIncludingTrailingWhitespace / 16.,
                    metrics.top + line[0].baseline,
                )
            };
            let (advance, baseline) = measure("x", None);
            assert!(advance < 0.62);
            // Advances of the shipped files, in font sizes. No text font has these.
            for (symbol, width) in [
                ("\u{f115}", 1.),
                ("\u{e725}", 1.),
                ("\u{f0001}", 1.),
                ("\u{2714}", 0.93),
            ] {
                let (advance, line) = measure(symbol, Some(Room::Cell));
                assert!((advance - width).abs() < 0.01, "{symbol:?} {advance}");
                assert!(
                    (line - baseline).abs() < 0.01,
                    "{symbol:?} {line} {baseline}"
                );
            }
        }
    }

    #[test]
    #[ignore = "requires a session with desktop composition"]
    fn opaque_text_stays_grayscale_after_a_new_target() {
        let mut size = Size {
            width: 400,
            height: 100,
            dpi: 96,
            ..Default::default()
        };
        let mut terminal = moke_vt::Terminal::new(size.grid(), 16).unwrap();
        terminal.feed(b"text").unwrap();
        let mut frame = || terminal.read_rows(terminal.version(), 0, 1).unwrap();
        let gpu = Device::new().unwrap();
        let mut fonts = Fonts::default();
        let shared = Shared::new(Wake(0));
        let mut device = Target::new(&gpu, &scene(frame(), size), &shared).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let wait = |device: &Target| {
            runtime.block_on(async {
                tokio::time::timeout(Duration::from_secs(5), async {
                    while !device.latency.ready() {
                        shared.repaint.notified().await;
                    }
                })
                .await
                .unwrap();
            });
            let chain: IDXGISwapChain2 = device.chain.cast().unwrap();
            assert_eq!(unsafe { chain.GetMaximumFrameLatency() }.unwrap(), 1);
        };
        for width in [400, 500] {
            size.width = width;
            wait(&device);
            device
                .present(&gpu, &mut fonts, &Arc::new(scene(frame(), size)))
                .unwrap();
            let target = device.target.as_ref().unwrap();
            assert_eq!(
                unsafe { target.GetTextAntialiasMode() },
                D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
            );
        }

        // The system's text settings are read again only after they change.
        let mut applied = |change, blank| {
            if blank {
                wait(&device);
                device.clear([0; 3]).unwrap();
            }
            let mut scene = scene(frame(), size);
            scene.text = change;
            wait(&device);
            device.present(&gpu, &mut fonts, &Arc::new(scene)).unwrap();
            unsafe { device.target.as_ref().unwrap().GetTextRenderingParams() }.unwrap()
        };
        let before = applied(0, false);
        assert_eq!(applied(0, false), before);
        assert_ne!(applied(1, true), before);
    }
}
