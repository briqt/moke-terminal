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
mod session;
mod shell;
mod surface;
use surface::{Panel, Surface};
mod timing;
mod worker;

use colors::{Colors, Look, Rgb};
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
        atomic::{AtomicBool, AtomicU32, Ordering},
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

#[derive(Clone, Copy, Default)]
struct Route {
    view: u64,
    binding: u64,
    destination: Option<Destination>,
}

enum Message {
    Backup(Box<moke_desktop::backup::Command>),
    To(Route, Box<Message>),
    Current(Arc<AtomicBool>),
    Detach(u64),
    Answer {
        view: u64,
        id: u64,
        attempt: u64,
        ask: u64,
        prompt: moke_desktop::remote::Prompt,
        cancel: Arc<AtomicBool>,
    },
    Surface {
        surface: Arc<Surface>,
        window: usize,
        view: u64,
    },
    Size(Size, u64),
    Focus(Option<Arc<AtomicBool>>),
    Key(input::Stroke, u64),
    Text(moke_desktop::remote::InputText, u64),
    /// Where a paste was refused, among the input that waits for it. False once some of the
    /// input behind that was lost.
    Refused(bool),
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
const ABI: u32 = 8;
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
    backups: Arc<moke_desktop::backup::Backups>,
    files: std::sync::OnceLock<worker::FileData>,
    input_epoch: moke_desktop::transfer::InputEpoch,
    shutdown: tokio::sync::watch::Sender<Option<tokio::time::Instant>>,
    events: Events,
    repaint: tokio::sync::Notify,
    frame_shown: tokio::sync::Notify,
    inactive: Mutex<Arc<AtomicBool>>,
    text: AtomicU32,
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

    fn new(wake: Wake) -> Arc<Self> {
        Arc::new(Shared {
            files: Default::default(),
            backups: Default::default(),
            input_epoch: Default::default(),
            shutdown: tokio::sync::watch::channel(None).0,
            events: Events::new(wake),
            repaint: Default::default(),
            frame_shown: Default::default(),
            inactive: Default::default(),
            text: AtomicU32::new(0),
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
    tx: Sender,
    panels: std::collections::HashMap<u64, Panel>,
    outputs: tokio::sync::watch::Sender<Vec<Arc<Surface>>>,
    generation: u64,
    material_high: u64,
    current: u64,
    text: Option<[f32; 3]>,
    input_window: Option<ptr::NonNull<c_void>>,
    revoked: Arc<AtomicBool>,
    departed: Arc<AtomicBool>,
    keys: input::Keys,
    ime: Option<ime::Context>,
    registration: Option<Registration>,
}
impl Host {
    fn start(wake: Wake) -> Result<Self, i32> {
        let shared = Shared::new(wake);
        let (tx, rx) = mpsc::unbounded_channel();
        let state = shared.clone();
        let (outputs, roster) = tokio::sync::watch::channel(Vec::new());
        let worker = std::thread::Builder::new()
            .name("terminal".into())
            .spawn(move || {
                let result =
                    catch_unwind(AssertUnwindSafe(|| worker::run(state.clone(), rx, roster)));
                state.events.stop(result.is_err());
            })
            .map_err(|_| FAILED)?;
        Ok(Self {
            shared,
            worker: Some(worker),
            tx,
            panels: Default::default(),
            outputs,
            generation: 0,
            material_high: 0,
            current: 0,
            text: None,
            input_window: None,
            revoked: Default::default(),
            departed: Default::default(),
            keys: Default::default(),
            ime: None,
            registration: None,
        })
    }
    fn route(&self, view: u64) -> Route {
        Route {
            view,
            binding: self.panels[&view].surface.binding,
            destination: self.shared.events.destination(view),
        }
    }
    fn send(&self, view: u64, msg: Message) -> i32 {
        self.post(Message::To(self.route(view), Box::new(msg)))
    }
    fn post(&self, m: Message) -> i32 {
        if self.shared.events.closing.load(Ordering::Acquire) || self.tx.send(m).is_err() {
            CLOSED
        } else {
            OK
        }
    }
    // Menus and minimization can take keyboard focus without taking
    // the current terminal's paste with them.
    fn renew_focus(&mut self) -> i32 {
        self.revoked.store(true, Ordering::Release);
        self.revoked = Default::default();
        self.send(
            self.current,
            Message::Focus(self.input_window.map(|_| self.revoked.clone())),
        )
    }
    fn leave(&mut self) {
        self.departed.store(true, Ordering::Release);
        self.shared.renew_window(None);
        self.blur();
        self.current = 0;
    }
    // Physical panels live on the UI thread. A view can end before the
    // window has chosen the next occupant of its panel.
    fn publish_panels(&self) {
        let mut outputs = Vec::with_capacity(self.panels.len());
        for (&view, panel) in &self.panels {
            outputs.push(panel.surface.clone());
            if view == self.current {
                let index = outputs.len() - 1;
                outputs.swap(0, index);
            }
        }
        self.outputs.send_replace(outputs);
    }

    fn detach(&mut self, view: u64) {
        if self.current == view {
            self.leave();
        }
        if let Some(panel) = self.panels.remove(&view) {
            panel.detach();
        }
    }
    fn set_focus(&mut self, view: u64, input: Option<ptr::NonNull<c_void>>) -> i32 {
        if self.current != view {
            self.leave();
            self.current = view;
            self.publish_panels();
            self.departed = Default::default();
            let result = self.send(view, Message::Current(self.departed.clone()));
            if result != OK {
                return result;
            }
        } else {
            self.blur();
        }
        self.input_window = input;
        if let Some(window) = input {
            let target = self.route(view);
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
                    .notify(view, "error", serde_json::json!("ime"));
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
        if let Some(ime) = &self.ime
            && let Some(panel) = self.panels.get(&self.current)
        {
            ime.layout(
                panel.window,
                panel.size,
                panel.surface.cursor.load(Ordering::Acquire),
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
            backup,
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
        if let Some(secrets) = backup {
            if self
                .tx
                .send(Message::Backup(Box::new(moke_desktop::backup::Command {
                    id,
                    args,
                    secrets,
                    cancel: flag,
                })))
                .is_err()
            {
                self.shared.events.finish(id, Err("closed"));
            }
            return OK;
        }
        // The picker and the resulting shell may share an attempt. A paste
        // issued before the ready snapshot was displayed must not cross it.
        if matches!(op, Op::Paste | Op::DropFiles)
            && (self.input_window.is_none()
                || self.current != view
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
                drawn: self
                    .panels
                    .get(&view)
                    .map(|p| p.surface.presented())
                    .unwrap_or_default(),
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
        self.departed.store(true, Ordering::Release);
        self.shared.renew_window(Some(false));
        let remaining = remaining_ms
            .min(SHUTDOWN_MS)
            .saturating_sub(DRAIN_MARGIN_MS);
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_millis(remaining.into());
        self.shared.shutdown.send_replace(Some(deadline));
        self.blur();
        for (_, panel) in self.panels.drain() {
            panel.detach();
        }
        self.publish_panels();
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
            if window.is_null() != panel.is_null() || view == 0 || view > PREVIEW {
                return INVALID;
            }
            if h.shared.events.closing.load(Ordering::Acquire) {
                return CLOSED;
            }
            // Retirement may have reached poll before the view's exit event.
            if window.is_null() {
                if !h.panels.contains_key(&view) {
                    return OK;
                }
                h.detach(view);
                h.publish_panels();
                return h.post(Message::Detach(view));
            }
            let panel = IUnknown::from_raw_borrowed(&panel).unwrap().clone();
            let window = window as usize;
            let occupant = h
                .panels
                .iter()
                .find(|(_, p)| p.panel == panel)
                .map(|(&id, _)| id);
            if occupant != Some(view) {
                h.detach(view);
            }
            h.generation += 1;
            let replacement = if let Some(old) = occupant {
                if h.current == old {
                    h.leave();
                }
                let mut previous = h.panels.remove(&old).unwrap();
                previous.replace(h.generation, window);
                if old != view {
                    let _ = h.post(Message::Detach(old));
                }
                previous
            } else {
                Panel::new(window, panel, h.generation)
            };
            let surface = replacement.surface.clone();
            h.panels.insert(view, replacement);
            h.publish_panels();
            h.post(Message::Surface {
                surface,
                window,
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
    unsafe {
        moke_desktop::protocol::json_answer(question, len, out, capacity, size, |q| {
            moke_desktop::update::answer(q, update_target())
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_layout(
    question: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
    size: *mut usize,
) -> i32 {
    unsafe {
        moke_desktop::protocol::json_answer(question, len, out, capacity, size, |q| {
            Some(moke_desktop::layout::query(q))
        })
    }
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
            {
                return INVALID;
            }
            let Some(p) = h.panels.get_mut(&view) else {
                return INVALID;
            };
            let previous = p.surface.drawing();
            let drawing = if let Some(obj) = IUnknown::from_raw_borrowed(&surface) {
                // A token belongs to one panel and one surface for its entire
                // lifetime. Only that panel may continue an existing lease.
                if !s.visible()
                    || (token <= h.material_high
                        && previous.as_ref().is_none_or(|(_, d)| d.token != token))
                {
                    return INVALID;
                }
                let Ok(target) = graphics::material::Drawing::new(
                    obj,
                    opacity,
                    token,
                    previous.as_ref().map(|(_, d)| d.as_ref()),
                    &h.shared,
                    || p.unbind(),
                ) else {
                    return FAILED;
                };
                h.material_high = h.material_high.max(token);
                Some(Arc::new(target))
            } else {
                None
            };
            let changed = previous.as_ref().map(|(_, d)| d.as_ref()) != drawing.as_deref();
            let hidden = !s.visible() && (p.size.visible() || p.attached());
            if hidden && h.current == view {
                h.shared.renew_window(None);
                h.revoked.store(true, Ordering::Release);
            }
            if changed || hidden {
                h.generation += 1;
                p.generation = h.generation;
                p.surface.reset(p.generation);
                p.surface.set_drawing(drawing.map(|d| (p.generation, d)));
                if hidden && !changed {
                    let _ = p.unbind();
                }
            }
            // The app calls this after a system setting changes too. Reading the text
            // settings takes most of a millisecond, too long for each step of a resize.
            let mut restyled = false;
            if s == p.size {
                let text = graphics::text::settings();
                restyled = text != h.text;
                if restyled {
                    h.text = text;
                    h.shared.text.fetch_add(1, Ordering::AcqRel);
                }
            }
            if !changed && !restyled && s == p.size {
                h.layout();
                return OK;
            }
            let restore = s.visible()
                && !p.size.visible()
                && h.current == view
                && h.input_window.is_some()
                && h.revoked.load(Ordering::Acquire);
            p.size = s;
            let generation = p.generation;
            if restore {
                let _ = h.renew_focus();
            }
            h.layout();
            let status = h.send(view, Message::Size(s, generation));
            if status != OK && changed {
                h.panels[&view].surface.set_drawing(None);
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
            if x.is_null() || y.is_null() {
                return INVALID;
            }
            let Some(p) = h.panels.get(&view) else {
                return INVALID;
            };
            let Some(point) = p.surface.presented().menu_point(p.size, p.generation) else {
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
            if reach > 16384 || !(-1..=1).contains(&was) || !(0..=1).contains(&prefer_bottom) {
                return INVALID;
            }
            let Some(p) = h.panels.get(&view) else {
                return INVALID;
            };
            p.surface
                .strip(p.size, p.generation, reach, was, prefer_bottom != 0)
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
            if view == PREVIEW || !h.panels.contains_key(&view) {
                return INVALID;
            }
            if h.panels[&view].surface.retired.load(Ordering::Acquire) {
                return if window.is_null() { OK } else { INVALID };
            }
            h.set_focus(view, ptr::NonNull::new(window))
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
            if h.input_window.is_none() || h.current != view {
                return PASS;
            }
            let composing = h.ime.as_ref().is_some_and(|ime| ime.composing());
            let Some(key) = h.keys.claim(key, composing) else {
                return PASS;
            };
            h.send(view, Message::Key(key, h.shared.input_epoch.stamp()))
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
            if h.input_window.is_none() || h.current != view || data.is_null() || units > 1 << 20 {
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
            h.send(view, Message::Text(text, h.shared.input_epoch.stamp()))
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
            if p.action > 5 || p.button > 3 {
                return INVALID;
            }
            let Some(panel) = h.panels.get(&view) else {
                return INVALID;
            };
            let direct =
                p.button == 3 && p.modifiers & 4 == 0 && h.shared.direct.load(Ordering::Acquire);
            // A local menu needs no grid. Do not capture a press on a
            // different view's pixels or deliver it after the first frame.
            if !panel.surface.has_picture(panel.generation) {
                return match (p.action, p.button) {
                    (0, 0) | (_, 2) => PASS,
                    (_, 3) if !direct => PASS,
                    (1, _) => EMPTY,
                    _ => OK,
                };
            }
            let mouse = panel.surface.mouse.load(Ordering::Acquire);
            if direct && mouse == 0 {
                return h.send(
                    view,
                    Message::Pointer(
                        p,
                        if p.action == 1 {
                            clipboard_sequence()
                        } else {
                            0
                        },
                        Default::default(),
                    ),
                );
            }
            if (p.button == 3 || p.button == 2) && (mouse == 0 || p.modifiers & 4 != 0) {
                return PASS;
            }
            if p.action == 0 && p.button == 0 && mouse != 1003 {
                return PASS;
            }
            let drawn = if p.action == 1 && p.button == 1 {
                panel.surface.presented()
            } else {
                Default::default()
            };
            h.send(view, Message::Pointer(p, 0, drawn))
        })
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_command(h: *mut Host, id: u64, data: *const u8, bytes: usize) -> i32 {
    unsafe {
        enter(h, |h| {
            if data.is_null() {
                return INVALID;
            }
            if bytes > moke_desktop::protocol::COMMAND_LIMIT {
                return h.shared.events.oversized(id);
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
pub extern "C" fn moke_image_pixels() -> usize {
    moke_desktop::paste::MAX_PIXELS
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_file_bytes(
    h: *mut Host,
    view: u64,
    id: u64,
    launch: u32,
    buffer: *mut u8,
    capacity: usize,
    bytes: *mut usize,
    path: *mut u32,
) -> i32 {
    unsafe {
        enter(h, |h| {
            if launch > 1
                || bytes.is_null()
                || path.is_null()
                || capacity > isize::MAX as usize
                || (capacity != 0 && buffer.is_null())
            {
                return INVALID;
            }
            let Some((data, is_path)) = h
                .shared
                .files
                .get()
                .and_then(|f| f.content(view, id, launch == 1))
            else {
                return EMPTY;
            };
            *bytes = data.len();
            *path = is_path.into();
            if data.len() > capacity {
                return MORE;
            }
            if !data.is_empty() {
                ptr::copy_nonoverlapping(data.as_ptr(), buffer, data.len());
            }
            OK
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
            // Retirement invalidates input and the old picture. The window
            // still owns the physical panel until it removes or reassigns it.
            for view in retired {
                if h.current == view {
                    h.leave();
                }
                if let Some(panel) = h.panels.get(&view) {
                    panel.surface.retire();
                }
            }
            for (&view, panel) in &mut h.panels {
                panel.poll(view, &h.shared);
            }
            h.layout();
            let dst = if capacity == 0 {
                &mut []
            } else {
                slice::from_raw_parts_mut(buffer, capacity)
            };
            let before = h.shared.events.destination(h.current);
            let result = h.shared.events.poll(dst, &mut *bytes);
            let after = h.shared.events.destination(h.current);
            if h.input_window.is_some() && before != after {
                let _ = h.set_focus(h.current, h.input_window);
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
        for (_, panel) in host.panels.drain() {
            panel.detach();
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

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_backup_bytes(
    app: *mut Host,
    request: u64,
    part: u32,
    out: *mut u8,
    cap: usize,
    size: *mut usize,
) -> i32 {
    // SAFETY: the native caller owns the buffers for the duration of this call.
    unsafe {
        enter(app, |h| {
            h.shared.backups.http.copy(request, part, out, cap, size)
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn moke_backup_reply(
    app: *mut Host,
    request: u64,
    meta: *const u8,
    len: usize,
    body: *const u8,
    bytes: usize,
) -> i32 {
    // SAFETY: the native caller owns the buffers for the duration of this call.
    unsafe {
        enter(app, |h| {
            h.shared
                .backups
                .http
                .receive(request, meta, len, body, bytes)
        })
    }
}
