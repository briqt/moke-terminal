// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The UI thread owns Host and all apartment-affine objects. Callers of the
//! exported C functions must follow the pointer and lifetime rules in moke.h.
#![allow(clippy::missing_safety_doc)]

mod attachment;
#[cfg(not(test))]
mod clipboard;
mod colors;
// A sequence number can be sampled without opening or waiting on the clipboard.
#[cfg(not(test))]
fn clipboard_sequence() -> u32 {
    unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}
#[cfg(test)]
fn clipboard_sequence() -> u32 {
    1
}
mod control;
mod diagnostics;
mod graphics;
mod image;
mod ime;
mod input;
mod preferences;
mod protocol;
mod selection;
mod session;
mod shell;
mod timing;
mod worker;

use colors::{Colors, Look, Rgb};
#[cfg(test)]
use moke_desktop::protocol::MORE;
use moke_desktop::protocol::{
    BUSY, CLOSED, Destination, EMPTY, FAILED, INVALID, OK, Op, PANIC, PASS, PREVIEW, VERSION,
};
use protocol::{Events, Wake};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr, slice,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
};
use tokio::sync::mpsc;
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows_core::{IUnknown, Interface};

static ACTIVE: AtomicBool = AtomicBool::new(false);
thread_local! {
    static UI_HOST: std::cell::Cell<*mut Host> = const { std::cell::Cell::new(ptr::null_mut()) };
}

// Held from admission through the last field of Host, including unwind.
struct Registration;
impl Drop for Registration {
    fn drop(&mut self) {
        UI_HOST.set(ptr::null_mut());
        ACTIVE.store(false, Ordering::Release);
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Size {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    dpi: u32,
    font: u32,
}
impl Size {
    fn px(self, dip: u32) -> u32 {
        (dip * self.dpi + 48) / 96
    }
    fn padding(self) -> i32 {
        self.px(14) as i32
    }
    fn half_points(self) -> u32 {
        if self.font == 0 { 21 } else { self.font }
    }
    fn grid(self) -> moke_vt::Size {
        let scale = |dip: u32| ((dip * self.half_points() * self.dpi + 1008) / 2016).max(1);
        let w = scale(8);
        let h = scale(18);
        let pad = self.px(14) * 2;
        moke_vt::Size {
            cols: (self.width.saturating_sub(pad) / w).clamp(2, 1024) as u16,
            rows: (self.height.saturating_sub(self.px(20)) / h).clamp(2, 512) as u16,
            cell_width: w as u16,
            cell_height: h as u16,
        }
    }
    fn visible(self) -> bool {
        self.width > 0 && self.height > 0
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Key {
    message: u32,
    vk: u32,
    scan_flags: u32,
    modifiers: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    x: i32,
    y: i32,
    delta: i32,
    action: u32,
    button: u32,
    modifiers: u32,
    clicks: u32,
}

enum Message {
    Bound(Destination, Box<Message>),
    Answer {
        view: u64,
        id: u64,
        attempt: u64,
        ask: u64,
        prompt: moke_desktop::remote::Prompt,
        cancel: Arc<AtomicBool>,
    },
    Surface {
        detached: Arc<AtomicBool>,
        generation: u64,
        window: usize,
        view: u64,
    },
    Size(Size, u64),
    Focus(Option<Arc<AtomicBool>>),
    Key(input::Stroke, u64),
    Text(moke_desktop::remote::InputText, u64),
    Compose(String),
    Pointer(Pointer, u32, graphics::Presented),
    Command(u64, u64, Op, Arc<AtomicBool>, serde_json::Value),
    Link {
        view: u64,
        id: u64,
        point: (i32, i32),
        drawn: graphics::Presented,
    },
    Cancel,
    Shutdown,
    SaveKey(u64, Box<moke_desktop::remote::KeyInput>, Arc<AtomicBool>),
    /// A host whose edit replaces or clears the saved password.
    SaveHost(
        u64,
        serde_json::Value,
        moke_desktop::remote::InputText,
        Arc<AtomicBool>,
    ),
    Activation,
    Appearance(Look),
    NetworkSave(
        u64,
        serde_json::Value,
        moke_desktop::remote::InputText,
        Arc<AtomicBool>,
    ),
}
/// Counts up with every change that an app built for the last one would not survive.
const ABI: u32 = 5;
static SESSION_END: std::sync::LazyLock<moke_desktop::window::Fence> =
    std::sync::LazyLock::new(Default::default);

/// May run inside a nested window procedure. No host borrow or disk I/O.
#[unsafe(no_mangle)]
pub extern "C" fn moke_session_ending(ending: i32) {
    SESSION_END.ending(ending != 0);
}

// The managed host includes saving, surface detachment and final event
// delivery in this budget. It passes the remaining time back at shutdown.
const SHUTDOWN_MS: u32 = 5_000;
const DRAIN_MARGIN_MS: u32 = 250;

struct Shared {
    input_epoch: moke_desktop::transfer::InputEpoch,
    shutdown: tokio::sync::watch::Sender<Option<tokio::time::Instant>>,
    events: Events,
    chain: Mutex<Option<(u64, IDXGISwapChain1)>>,
    drawing: Mutex<Option<(u64, Arc<graphics::material::Drawing>)>>,
    presented: Mutex<graphics::Presented>,
    /// Only the active view knows that it has no picture to present.
    empty_surface: AtomicU64,
    frame_shown: tokio::sync::Notify,
    inactive: Mutex<Arc<AtomicBool>>,
    cursor: AtomicU32,
    text: AtomicU32,
    mouse: AtomicU32,
    selected: AtomicBool,
    direct: AtomicBool,
    auto_copy: AtomicBool,
    retired: Mutex<Vec<u64>>,
}
impl Shared {
    fn deadline(&self) -> tokio::time::Instant {
        self.shutdown.borrow().unwrap_or_else(|| {
            tokio::time::Instant::now() + std::time::Duration::from_millis(SHUTDOWN_MS.into())
        })
    }
    async fn expired(&self) {
        let mut changed = self.shutdown.subscribe();
        let deadline = *changed.wait_for(Option::is_some).await.unwrap();
        tokio::time::sleep_until(deadline.unwrap()).await;
    }

    fn retired(&self) -> std::sync::MutexGuard<'_, Vec<u64>> {
        self.retired.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn window_lease(&self) -> Arc<AtomicBool> {
        self.inactive
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    // Revoke writes synchronously, even if the worker only observes the
    // window after a complete trip to the background and back.
    fn renew_window(&self, active: Option<bool>) -> bool {
        let mut current = self.inactive.lock().unwrap_or_else(|e| e.into_inner());
        let was_active = !current.load(Ordering::Acquire);
        if active == Some(was_active) {
            return false;
        }
        current.store(true, Ordering::Release);
        *current = Arc::new(AtomicBool::new(!active.unwrap_or(was_active)));
        #[cfg(not(test))]
        crate::clipboard::discard_revoked();
        true
    }

    fn presented(&self) -> graphics::Presented {
        self.presented
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn strip(&self, size: Size, generation: u64, reach: u32, was: i32, prefer_bottom: bool) -> i32 {
        use moke_desktop::notice::{Rows, below};
        if !size.visible() {
            return BUSY;
        }
        let shown = if prefer_bottom
            && generation != 0
            && self.empty_surface.load(Ordering::Acquire) == generation
        {
            graphics::Presented::default()
        } else {
            let shown = self.presented();
            if shown.generation != generation || shown.size != size {
                return BUSY;
            }
            shown
        };
        let rows = Rows {
            height: size.height as i32,
            top: size.px(10) as i32 - shown.crop,
            cell: i32::from(shown.cell),
        };
        let was = (was >= 0).then_some(was == 1);
        i32::from(below(shown.watched, rows, reach as i32, was, prefer_bottom))
    }

    fn drawing(&self) -> Option<(u64, Arc<graphics::material::Drawing>)> {
        self.drawing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    fn set_drawing(&self, target: Option<(u64, Arc<graphics::material::Drawing>)>) {
        let old = std::mem::replace(
            &mut *self.drawing.lock().unwrap_or_else(|e| e.into_inner()),
            target,
        );
        // A final COM Release may pump messages.
        drop(old);
    }
    fn new(wake: Wake) -> Arc<Self> {
        Arc::new(Shared {
            input_epoch: Default::default(),
            shutdown: tokio::sync::watch::channel(None).0,
            events: Events::new(wake),
            chain: Mutex::new(None),
            drawing: Mutex::new(None),
            presented: Default::default(),
            empty_surface: Default::default(),
            frame_shown: Default::default(),
            inactive: Default::default(),
            cursor: AtomicU32::new(0),
            text: AtomicU32::new(0),
            mouse: AtomicU32::new(0),
            selected: AtomicBool::new(false),
            direct: AtomicBool::new(false),
            auto_copy: AtomicBool::new(false),
            retired: Mutex::default(),
        })
    }
}

type Sender = mpsc::UnboundedSender<Message>;
pub struct Host {
    shared: Arc<Shared>,
    worker: Option<std::thread::JoinHandle<()>>,
    failed_binding: Option<u64>,
    tx: Sender,
    panel: Option<IUnknown>,
    window: usize,
    generation: u64,
    view: u64,
    size: Size,
    text: Option<[f32; 3]>,
    input_window: Option<ptr::NonNull<c_void>>,
    revoked: Arc<AtomicBool>,
    detached: Arc<AtomicBool>,
    keys: input::Keys,
    ime: Option<ime::Context>,
    registration: Option<Registration>,
}
impl Host {
    fn start(wake: Wake) -> Result<Self, i32> {
        let shared = Shared::new(wake);
        let (tx, rx) = mpsc::unbounded_channel();
        let state = shared.clone();
        let worker = std::thread::Builder::new()
            .name("terminal".into())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(|| worker::run(state.clone(), rx)));
                state.events.stop(result.is_err());
            })
            .map_err(|_| FAILED)?;
        Ok(Self {
            shared,
            worker: Some(worker),
            failed_binding: None,
            tx,
            panel: None,
            window: 0,
            generation: 0,
            view: 0,
            size: Default::default(),
            text: None,
            input_window: None,
            revoked: Default::default(),
            detached: Default::default(),
            keys: Default::default(),
            ime: None,
            registration: None,
        })
    }
    fn bind(&mut self, view: u64) -> bool {
        if view == 0 {
            return false;
        }
        if self.view == 0 {
            self.view = view
        }
        view == self.view
    }
    fn post(&self, m: Message) -> i32 {
        let m = match (&m, self.shared.events.destination(self.view)) {
            (Message::Key(..) | Message::Text(..) | Message::Pointer(..), Some(target)) => {
                Message::Bound(target, Box::new(m))
            }
            _ => m,
        };
        if self.shared.events.closing.load(Ordering::Acquire) || self.tx.send(m).is_err() {
            CLOSED
        } else {
            OK
        }
    }
    // Keyboard focus and the lifetime of a bound terminal are independent.
    // A paste already started belongs to the latter.
    fn renew_focus(&mut self) -> i32 {
        self.revoked.store(true, Ordering::Release);
        self.revoked = Default::default();
        self.post(Message::Focus(
            self.input_window.map(|_| self.revoked.clone()),
        ))
    }
    fn set_focus(&mut self, input: Option<ptr::NonNull<c_void>>) -> i32 {
        self.blur();
        self.input_window = input;
        if let Some(window) = input {
            let target = self.shared.events.destination(self.view);
            self.ime = ime::Context::new(
                window.as_ptr(),
                self.tx.clone(),
                target,
                self.shared.input_epoch.clone(),
            )
            .ok();
            if self.ime.is_none() {
                self.shared
                    .events
                    .notify(self.view, "error", serde_json::json!("ime"));
            }
            self.layout();
        }
        self.renew_focus()
    }
    fn blur(&mut self) {
        self.revoked.store(true, Ordering::Release);
        self.input_window = None;
        self.keys = Default::default();
        if let Some(mut ime) = self.ime.take() {
            ime.blur()
        }
    }
    fn layout(&self) {
        if let Some(ime) = &self.ime {
            ime.layout(
                self.window,
                self.size,
                self.shared.cursor.load(Ordering::Acquire),
            );
        }
    }
    fn command(&mut self, id: u64, data: &[u8]) -> i32 {
        if id == 0 {
            return INVALID;
        }
        let Some(moke_desktop::protocol::Request {
            op,
            view,
            mut args,
            prompt,
            key,
            password,
            network_password,
        }) = moke_desktop::protocol::Request::parse(data)
        else {
            return INVALID;
        };
        if op == Op::Paste {
            args["sequence"] = clipboard_sequence().into();
        }
        if op == Op::NetworkSave {
            let flag = match self.shared.events.accept(id) {
                Ok(f) => f,
                Err(e) => return e,
            };
            if self
                .tx
                .send(Message::NetworkSave(
                    id,
                    args,
                    network_password.unwrap_or_default(),
                    flag,
                ))
                .is_err()
            {
                self.shared.events.finish(id, Err("closed"));
            }
            return OK;
        }
        let flag = match self.shared.events.accept(id) {
            Ok(f) => f,
            Err(e) => return e,
        };
        // The picker and the resulting shell may share an attempt. A paste
        // issued before the ready snapshot was displayed must not cross it.
        if matches!(op, Op::Paste | Op::DropFiles)
            && (self.input_window.is_none()
                || self.view != view
                || self
                    .shared
                    .events
                    .destination(view)
                    .map_or(args.get("attempt").is_some(), |d| !d.permits_paste(&args)))
        {
            self.shared.events.finish(id, Err("stale"));
            return OK;
        }
        let message = match prompt {
            Some(prompt) => Message::Answer {
                view,
                id,
                attempt: args["attempt"].as_u64().unwrap(),
                ask: args["ask"].as_u64().unwrap(),
                prompt,
                cancel: flag,
            },
            None if op == Op::Link => Message::Link {
                view,
                id,
                point: (
                    args["x"].as_i64().unwrap() as i32,
                    args["y"].as_i64().unwrap() as i32,
                ),
                drawn: self.shared.presented(),
            },
            None => match (key, password) {
                (Some(input), _) => Message::SaveKey(id, input, flag),
                (_, Some(password)) => Message::SaveHost(id, args, password, flag),
                _ => Message::Command(view, id, op, flag, args),
            },
        };
        if self.tx.send(message).is_err() {
            self.shared.events.finish(id, Err("closed"));
        }
        OK
    }
    fn shutdown(&mut self) -> i32 {
        self.shutdown_for(SHUTDOWN_MS)
    }
    fn shutdown_for(&mut self, remaining_ms: u32) -> i32 {
        if self.shared.events.closing.swap(true, Ordering::AcqRel) {
            return CLOSED;
        }
        self.detached.store(true, Ordering::Release);
        self.shared.renew_window(Some(false));
        let remaining = remaining_ms
            .min(SHUTDOWN_MS)
            .saturating_sub(DRAIN_MARGIN_MS);
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_millis(remaining.into());
        self.shared.shutdown.send_replace(Some(deadline));
        self.blur();
        self.shared.set_drawing(None);
        if let Some(panel) = self.panel.take() {
            let _ = graphics::bind(&panel, None);
        }
        let _ = self.tx.send(Message::Shutdown);
        OK
    }
}

fn guard(f: impl FnOnce() -> i32) -> i32 {
    // COM may pump messages. Do not borrow a host again from a nested UI callback.
    thread_local! {static ENTERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };}
    ENTERED.with(|active| {
        if active.replace(true) {
            return BUSY;
        }
        let status = catch_unwind(AssertUnwindSafe(f)).unwrap_or(PANIC);
        active.set(false);
        status
    })
}

// Handles are only valid on the creating UI thread and until destroy.
unsafe fn enter(ptr: *mut Host, f: impl FnOnce(&mut Host) -> i32) -> i32 {
    guard(|| {
        if ptr.is_null() || UI_HOST.get() != ptr {
            return INVALID;
        }
        // Only the owning apartment may form a reference, once per call.
        f(unsafe { &mut *ptr })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_create(abi: u32, wake: *mut c_void, out: *mut *mut Host) -> i32 {
    guard(|| {
        if out.is_null() {
            return INVALID;
        }
        unsafe { *out = ptr::null_mut() }
        if abi != ABI {
            return VERSION;
        }
        if wake.is_null() {
            return INVALID;
        }
        if ACTIVE.swap(true, Ordering::AcqRel) {
            return BUSY;
        }
        let registration = Registration;
        let mut host = match Host::start(Wake(wake as usize)) {
            Ok(host) => host,
            Err(code) => return code,
        };
        host.registration = Some(registration);
        let host = Box::into_raw(Box::new(host));
        UI_HOST.set(host);
        unsafe { *out = host };
        OK
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_surface(
    h: *mut Host,
    view: u64,
    window: *mut c_void,
    panel: *mut c_void,
) -> i32 {
    unsafe {
        enter(h, |h| {
            if window.is_null() != panel.is_null()
                || view == 0
                || view > PREVIEW
                || (window.is_null() && h.view != view)
            {
                return INVALID;
            }
            if h.shared.events.closing.load(Ordering::Acquire) {
                return CLOSED;
            }
            h.detached.store(true, Ordering::Release);
            h.detached = Default::default();
            h.shared.renew_window(None);
            if h.input_window.is_some() {
                h.blur();
                let _ = h.post(Message::Focus(None));
            }
            if let Some(old) = h.panel.take() {
                let _ = graphics::bind(&old, None);
            }
            h.shared.set_drawing(None);
            h.shared.show_frame(None);
            h.view = view;
            h.size = Size::default();
            h.shared.mouse.store(0, Ordering::Release);
            h.shared.cursor.store(0, Ordering::Release);
            h.panel = IUnknown::from_raw_borrowed(&panel).cloned();
            h.window = window as usize;
            h.generation += 1;
            h.post(Message::Surface {
                detached: h.detached.clone(),
                generation: h.generation,
                window: h.window,
                view,
            })
        })
    }
}
/// Return the replacement port, or zero to keep the field as entered.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_switched_port(
    data: *const u16,
    units: usize,
    from: i32,
    to: i32,
) -> i32 {
    guard(|| {
        if data.is_null() || units != 2 {
            return 0;
        }
        let Ok(text) = String::from_utf16(unsafe { slice::from_raw_parts(data, units) }) else {
            return 0;
        };
        moke_domain::switched_host_port(&text, from != 0, to != 0).map_or(0, i32::from)
    })
}
pub use moke_desktop::message::moke_message;

/// Copy the second line of a row, so many seconds after its session event. Returns its length in
/// UTF-16 units; if that is more than there is room for, nothing is copied. Zero if the row is not
/// valid. Takes no host and runs on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_detail(
    row: *const u8,
    len: usize,
    elapsed: u64,
    chinese: i32,
    out: *mut u16,
    units: usize,
) -> usize {
    catch_unwind(AssertUnwindSafe(|| {
        if row.is_null() || out.is_null() {
            return 0;
        }
        let (row, out) = unsafe {
            (
                slice::from_raw_parts(row, len),
                slice::from_raw_parts_mut(out, units),
            )
        };
        moke_desktop::session::status::copy_detail(row, elapsed, chinese != 0, out)
    }))
    .unwrap_or(0)
}
/// What closing sessions ends, see `session::closing`. Follows the rule of `moke_detail` for the
/// length. Zero if nothing is lost. Takes no host and runs on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_close_note(
    question: *const u8,
    len: usize,
    chinese: i32,
    out: *mut u16,
    units: usize,
) -> usize {
    catch_unwind(AssertUnwindSafe(|| {
        if question.is_null() || out.is_null() {
            return 0;
        }
        let (question, out) = unsafe {
            (
                slice::from_raw_parts(question, len),
                slice::from_raw_parts_mut(out, units),
            )
        };
        moke_desktop::session::closing::copy_note(question, chinese != 0, out)
    }))
    .unwrap_or(0)
}
/// The session to show when one goes, see `session::list`. Zero for none. Takes no host and runs on
/// any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_neighbor(list: *const u8, len: usize, gone: u64) -> u64 {
    catch_unwind(|| {
        if list.is_null() {
            return 0;
        }
        moke_desktop::session::list::neighbor_in(unsafe { slice::from_raw_parts(list, len) }, gone)
    })
    .unwrap_or(0)
}
/// Where a failure is shown: 0 nowhere, 1 in place, 2 over the page.
/// Takes no host and runs on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_notice(
    place: *const u8,
    place_len: usize,
    code: *const u8,
    code_len: usize,
    attached: i32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        use moke_desktop::notice::{Route, route};
        let read = |data: *const u8, len| {
            if data.is_null() || len > 64 {
                return None;
            }
            std::str::from_utf8(unsafe { slice::from_raw_parts(data, len) }).ok()
        };
        let (Some(place), Some(code)) = (read(place, place_len), read(code, code_len)) else {
            return INVALID;
        };
        match route(place, code, attached != 0) {
            Route::Silent => 0,
            Route::InPlace => 1,
            Route::Float => 2,
        }
    }))
    .unwrap_or(PANIC)
}
fn update_target() -> moke_domain::update::PackageTarget {
    use moke_domain::update::{Arch, PackageKind, PackageTarget, Platform};
    const TARGET: PackageTarget = PackageTarget {
        platform: Platform::Windows,
        arch: if cfg!(target_arch = "aarch64") {
            Arch::Arm64
        } else {
            Arch::X64
        },
        kind: PackageKind::Exe,
    };
    TARGET
}

/// A single caller owns this verifier until moke_download_end, including after an error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_download_begin(
    data: *const u8,
    len: usize,
) -> *mut moke_domain::update::Download {
    catch_unwind(|| {
        if data.is_null() || len > 256 * 1024 {
            return ptr::null_mut();
        }
        serde_json::from_slice(unsafe { slice::from_raw_parts(data, len) })
            .ok()
            .and_then(|q| moke_desktop::update::download(&q, update_target()))
            .map_or(ptr::null_mut(), |d| Box::into_raw(Box::new(d)))
    })
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_download_chunk(
    state: *mut moke_domain::update::Download,
    data: *const u8,
    len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if state.is_null() || data.is_null() || len > 64 * 1024 {
            return INVALID;
        }
        if unsafe { (*state).accept(slice::from_raw_parts(data, len)) } {
            OK
        } else {
            INVALID
        }
    }))
    .unwrap_or(PANIC)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_download_end(state: *mut moke_domain::update::Download) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if !state.is_null() && unsafe { Box::from_raw(state) }.complete() {
            OK
        } else {
            INVALID
        }
    }))
    .unwrap_or(PANIC)
}

/// What to ask next about an update, or what came of it, as JSON. MORE reports
/// the size that is needed. Takes no host and runs on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_update(
    question: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
    size: *mut usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if question.is_null() || size.is_null() || len > isize::MAX as usize
            || capacity > isize::MAX as usize || (out.is_null() && capacity != 0)
        {
            return INVALID;
        }
        let question = unsafe { slice::from_raw_parts(question, len) };
        let Some(answer) = serde_json::from_slice(question)
            .ok()
            .and_then(|question| moke_desktop::update::answer(&question, update_target()))
        else {
            return INVALID;
        };
        let answer = answer.to_string();
        unsafe { *size = answer.len() };
        if answer.len() > capacity {
            return moke_desktop::protocol::MORE;
        }
        unsafe { ptr::copy_nonoverlapping(answer.as_ptr(), out, answer.len()) };
        OK
    }))
    .unwrap_or(PANIC)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_measure(
    dpi: u32,
    cols: u32,
    rows: u32,
    font: u32,
    out: *mut Size,
) -> i32 {
    guard(|| {
        if out.is_null()
            || !(48..=768).contains(&dpi)
            || !(1..=1024).contains(&cols)
            || (font != 0 && !(12..=72).contains(&font))
            || !(1..=512).contains(&rows)
        {
            return INVALID;
        }
        let mut size = Size {
            dpi,
            font,
            ..Default::default()
        };
        let grid = size.grid();
        size.width = u32::from(grid.cell_width) * cols + size.px(14) * 2;
        size.height = u32::from(grid.cell_height) * rows + size.px(20);
        unsafe { *out = size };
        OK
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_resize(h: *mut Host, view: u64, size: *const Size) -> i32 {
    unsafe { resize(h, view, size, ptr::null_mut(), 100, 0) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_material_device(out: *mut *mut c_void) -> i32 {
    guard(|| unsafe {
        let Some(out) = out.as_mut() else {
            return INVALID;
        };
        *out = ptr::null_mut();
        let Ok(device) = graphics::material::make_device() else {
            return FAILED;
        };
        *out = device.into_raw();
        OK
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_material_resize(
    h: *mut Host,
    view: u64,
    size: *const Size,
    surface: *mut c_void,
    opacity: u32,
    token: u64,
) -> i32 {
    if surface.is_null() || token == 0 || !(10..=100).contains(&opacity) {
        return INVALID;
    }
    unsafe { resize(h, view, size, surface, opacity, token) }
}

unsafe fn resize(
    h: *mut Host,
    view: u64,
    size: *const Size,
    surface: *mut c_void,
    opacity: u32,
    token: u64,
) -> i32 {
    unsafe {
        enter(h, |h| {
            timing::mark("resize");
            if h.shared.events.closing.load(Ordering::Acquire) {
                return CLOSED;
            }
            let Some(&s) = size.as_ref() else {
                return INVALID;
            };
            if (s.font != 0 && !(12..=72).contains(&s.font))
                || !(48..=768).contains(&s.dpi)
                || s.width > 16384
                || s.height > 16384
                || !h.bind(view)
            {
                return INVALID;
            }
            let previous = h.shared.drawing();
            let drawing = if let Some(obj) = IUnknown::from_raw_borrowed(&surface) {
                if !s.visible() {
                    return INVALID;
                }
                let Ok(target) = graphics::material::Drawing::new(
                    obj,
                    opacity,
                    token,
                    previous.as_ref().map(|(_, d)| d.as_ref()),
                    &h.shared,
                ) else {
                    return FAILED;
                };
                Some(Arc::new(target))
            } else {
                None
            };
            let changed = previous.as_ref().map(|(_, d)| d.as_ref()) != drawing.as_deref();
            if !s.visible() && h.size.visible() {
                h.shared.show_frame(None);
                h.shared.renew_window(None);
                h.revoked.store(true, Ordering::Release);
            }
            if changed {
                if drawing.is_some()
                    && previous.is_none()
                    && let Some(panel) = &h.panel
                    && graphics::bind(panel, None).is_err()
                {
                    return FAILED;
                }
                h.generation += 1;
                h.shared.set_drawing(drawing.map(|d| (h.generation, d)));
            } else if !s.visible()
                && h.size.visible()
                && let Some(panel) = &h.panel
            {
                // Even if a rapid restore coalesces away the empty frame,
                // an old chain must not satisfy this new binding.
                h.generation += 1;
                let _ = graphics::bind(panel, None);
            }
            // The app calls this after a system setting changes too. Reading the text
            // settings takes most of a millisecond, too long for each step of a resize.
            let mut restyled = false;
            if s == h.size {
                let text = graphics::text::settings();
                restyled = text != h.text;
                if restyled {
                    h.text = text;
                    h.shared.text.fetch_add(1, Ordering::AcqRel);
                }
            }
            if !changed && !restyled && s == h.size {
                h.layout();
                return OK;
            }
            if s.visible()
                && !h.size.visible()
                && h.shared
                    .chain
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .is_some_and(|(generation, _)| *generation == h.generation)
            {
                h.shared.events.wake.signal();
            }
            if s.visible()
                && !h.size.visible()
                && h.input_window.is_some()
                && h.revoked.load(Ordering::Acquire)
            {
                let _ = h.renew_focus();
            }
            h.size = s;
            h.layout();
            let status = h.post(Message::Size(s, h.generation));
            if status != OK && changed {
                // No scene can adopt a generation that was never posted.
                h.shared.set_drawing(None);
            }
            status
        })
    }
}
/// Keyboard menu anchor, relative to the current panel in physical pixels.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_menu_point(h: *mut Host, view: u64, x: *mut i32, y: *mut i32) -> i32 {
    unsafe {
        enter(h, |h| {
            if view == 0 || view != h.view || x.is_null() || y.is_null() {
                return INVALID;
            }
            let Some(point) = h.shared.presented().menu_point(h.size, h.generation) else {
                return EMPTY;
            };
            (*x, *y) = point;
            OK
        })
    }
}

/// Whether a notice over the panel goes to its bottom, 1, or its top, 0. BUSY
/// until the first presentation or confirmation of an empty end screen.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_strip(
    h: *mut Host,
    view: u64,
    reach: u32,
    was: i32,
    prefer_bottom: i32,
) -> i32 {
    unsafe {
        enter(h, |h| {
            if reach > 16384
                || !(-1..=1).contains(&was)
                || !(0..=1).contains(&prefer_bottom)
                || view != h.view
            {
                return INVALID;
            }
            h.shared
                .strip(h.size, h.generation, reach, was, prefer_bottom != 0)
        })
    }
}
/// How the window looks: 0 dark, 1 light, 2 a contrast theme of the system.
/// Every session is drawn with that, and its programs are told.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_appearance(h: *mut Host, look: u32) -> i32 {
    unsafe {
        enter(h, |h| {
            h.post(Message::Appearance(match look {
                0 => Look::Dark,
                1 => Look::Light,
                2 => Look::Contrast,
                _ => return INVALID,
            }))
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_window_active(h: *mut Host, active: u32) -> i32 {
    unsafe {
        enter(h, |h| {
            if active > 1 {
                return INVALID;
            }
            if h.shared.renew_window(Some(active != 0)) {
                return h.post(Message::Activation);
            }
            OK
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_focus(h: *mut Host, view: u64, window: *mut c_void) -> i32 {
    unsafe {
        enter(h, |h| {
            if view != h.view || h.panel.is_none() {
                return INVALID;
            }
            h.set_focus(ptr::NonNull::new(window))
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_shortcut(h: *mut Host, key: *const Key) -> i32 {
    unsafe {
        enter(h, |h| {
            let Some(&key) = key.as_ref() else {
                return INVALID;
            };
            if h.ime.as_ref().is_some_and(|ime| ime.composing()) || h.keys.alt_gr(key) {
                PASS
            } else {
                OK
            }
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_key(h: *mut Host, view: u64, key: *const Key) -> i32 {
    unsafe {
        enter(h, |h| {
            let Some(&key) = key.as_ref() else {
                return INVALID;
            };
            if !key.up() {
                timing::mark("key")
            }
            if h.input_window.is_none() || h.view != view {
                return PASS;
            }
            let composing = h.ime.as_ref().is_some_and(|ime| ime.composing());
            let Some(key) = h.keys.claim(key, composing) else {
                return PASS;
            };
            h.post(Message::Key(key, h.shared.input_epoch.stamp()))
        })
    }
}
// Each UTF-16 unit needs at most three UTF-8 bytes, including replacements.
// Avoid releasing partially decoded input during a buffer growth.
fn input_text_lossy(units: &[u16]) -> moke_desktop::remote::InputText {
    let mut text = moke_desktop::remote::InputText::new(String::with_capacity(units.len() * 3));
    text.extend(
        char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
    );
    text
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_text(h: *mut Host, view: u64, data: *const u16, units: usize) -> i32 {
    unsafe {
        enter(h, |h| {
            timing::mark("text");
            if h.input_window.is_none() || h.view != view || data.is_null() || units > 1 << 20 {
                return INVALID;
            }
            if h.ime.as_ref().is_some_and(|ime| ime.composing()) {
                return PASS;
            }
            let mut text = moke_desktop::remote::InputText::new(String::with_capacity(units * 3));
            for scalar in char::decode_utf16(slice::from_raw_parts(data, units).iter().copied()) {
                let Ok(c) = scalar else { return INVALID };
                text.push(c);
            }
            h.post(Message::Text(text, h.shared.input_epoch.stamp()))
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_pointer(h: *mut Host, view: u64, event: *const Pointer) -> i32 {
    unsafe {
        enter(h, |h| {
            let Some(&p) = event.as_ref() else {
                return INVALID;
            };
            if view != h.view || p.action > 5 || p.button > 3 {
                return INVALID;
            }
            let mouse = h.shared.mouse.load(Ordering::Acquire);
            if p.button == 3
                && mouse == 0
                && p.modifiers & 4 == 0
                && h.shared.direct.load(Ordering::Acquire)
            {
                return h.post(Message::Pointer(
                    p,
                    if p.action == 1 {
                        clipboard_sequence()
                    } else {
                        0
                    },
                    Default::default(),
                ));
            }
            if (p.button == 3 || p.button == 2) && (mouse == 0 || p.modifiers & 4 != 0) {
                return PASS;
            }
            if p.action == 0 && p.button == 0 && mouse != 1003 {
                return PASS;
            }
            let drawn = if p.action == 1 && p.button == 1 {
                h.shared.presented()
            } else {
                Default::default()
            };
            h.post(Message::Pointer(p, 0, drawn))
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_command(h: *mut Host, id: u64, data: *const u8, bytes: usize) -> i32 {
    unsafe {
        enter(h, |h| {
            if data.is_null() || bytes > 1 << 20 {
                return INVALID;
            }
            h.command(id, slice::from_raw_parts(data, bytes))
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_cancel(h: *mut Host, id: u64) -> i32 {
    unsafe {
        enter(h, |h| {
            let code = h.shared.events.cancel(id);
            if code == OK {
                let _ = h.tx.send(Message::Cancel);
            }
            code
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_poll(
    h: *mut Host,
    buffer: *mut u8,
    capacity: usize,
    bytes: *mut usize,
) -> i32 {
    unsafe {
        enter(h, |h| {
            if bytes.is_null()
                || capacity > isize::MAX as usize
                || (capacity > 0 && buffer.is_null())
            {
                return INVALID;
            }
            let retired = std::mem::take(&mut *h.shared.retired());
            if retired.contains(&h.view) {
                h.detached.store(true, Ordering::Release);
                h.blur();
                if let Some(panel) = h.panel.take() {
                    let _ = graphics::bind(&panel, None);
                }
                h.shared.selected.store(false, Ordering::Release);
                h.shared.mouse.store(0, Ordering::Release);
                h.shared.cursor.store(0, Ordering::Release);
                h.generation += 1;
                h.shared.set_drawing(None);
                h.size = Size::default();
                h.window = 0;
                h.view = 0;
            }
            // COM can pump messages. Never hold the mailbox lock over a
            // panel call or consume another chain published during that call.
            if h.size.visible()
                && let Some(panel) = &h.panel
            {
                let current = h
                    .shared
                    .chain
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .filter(|(generation, _)| *generation == h.generation)
                    .map(|(_, chain)| chain.clone());
                if let Some(chain) = current {
                    if graphics::bind(panel, Some(&chain)).is_ok() {
                        if h.failed_binding.take() == Some(h.generation) {
                            h.shared.events.notify(
                                h.view,
                                "recovered",
                                serde_json::json!("surface"),
                            );
                        }
                        let mut mailbox = h.shared.chain.lock().unwrap_or_else(|e| e.into_inner());
                        if mailbox.as_ref().is_some_and(|(generation, pending)| {
                            *generation == h.generation && *pending == chain
                        }) {
                            mailbox.take();
                        }
                    } else if h.failed_binding.replace(h.generation) != Some(h.generation) {
                        // One notification per generation. Otherwise a failed
                        // poll would enqueue its own next retry forever.
                        h.shared
                            .events
                            .notify(h.view, "error", serde_json::json!("surface"));
                    }
                }
            }
            h.layout();
            let dst = if capacity == 0 {
                &mut []
            } else {
                slice::from_raw_parts_mut(buffer, capacity)
            };
            let before = h.shared.events.destination(h.view);
            let result = h.shared.events.poll(dst, &mut *bytes);
            let after = h.shared.events.destination(h.view);
            if h.input_window.is_some() && before != after {
                let _ = h.set_focus(h.input_window);
            }
            result
        })
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn moke_shutdown_budget_ms() -> u32 {
    SHUTDOWN_MS
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_shutdown_for(h: *mut Host, remaining_ms: u32) -> i32 {
    unsafe { enter(h, |h| h.shutdown_for(remaining_ms)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_shutdown(h: *mut Host) -> i32 {
    unsafe { enter(h, |h| h.shutdown()) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_destroy(h: *mut Host) -> i32 {
    guard(|| {
        if h.is_null() || UI_HOST.get() != h {
            return INVALID;
        }
        if !unsafe { &*h }.shared.events.drained() {
            return BUSY;
        }
        UI_HOST.set(ptr::null_mut());
        let mut host = unsafe { Box::from_raw(h) };
        host.blur();
        if let Some(panel) = host.panel.take() {
            let _ = graphics::bind(&panel, None);
        }
        if let Some(thread) = host.worker.take() {
            let _ = thread.join();
        }
        drop(host);
        timing::finish();
        OK
    })
}

#[cfg(test)]
mod tests;
