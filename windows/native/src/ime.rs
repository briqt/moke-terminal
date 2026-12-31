// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A transient UTF-16 text store. The system owns edits while a document
//! lock is granted. Only a completed edit leaves the UI apartment.
use super::{Message, Route, Sender, Size};
use moke_desktop::transfer::InputEpoch;
use moke_desktop::windows::Composition;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ClientToScreen,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, FORMATETC, IDataObject},
        UI::TextServices::*,
    },
    core::*,
};

struct State {
    input_epoch: InputEpoch,
    window: HWND,
    tx: Sender,
    route: Route,
    sink: RefCell<Option<Rc<ITextStoreACPSink>>>,
    text: RefCell<Composition>,
    selection: Cell<(i32, i32)>,
    lock: Cell<u32>,
    pending: Cell<u32>,
    notifying: Cell<bool>,
    retiring: RefCell<Option<Binding>>,
    draining: Cell<bool>,
    depth: Cell<u32>,
    active: Cell<bool>,
    caret: Cell<RECT>,
    screen: Cell<RECT>,
}

impl State {
    fn new(
        window: *mut c_void,
        tx: Sender,
        route: Route,
        input_epoch: InputEpoch,
    ) -> Rc<Self> {
        Rc::new(State {
            input_epoch,
            window: HWND(window),
            tx,
            route,
            sink: Default::default(),
            text: Default::default(),
            selection: Default::default(),
            lock: Cell::new(0),
            pending: Cell::new(0),
            notifying: Cell::new(false),
            retiring: Default::default(),
            draining: Cell::new(false),
            depth: Cell::new(0),
            active: Cell::new(true),
            caret: Default::default(),
            screen: Default::default(),
        })
    }
    fn sink(&self) -> Option<Rc<ITextStoreACPSink>> {
        self.sink.borrow().clone()
    }
    fn writable(&self) -> Result<()> {
        if !self.active.get() || self.lock.get() != TS_LF_READWRITE.0 {
            return Err(TS_E_NOLOCK.into());
        }
        Ok(())
    }
    fn range(&self, a: i32, b: i32) -> Result<(usize, usize)> {
        let n = self.text.borrow().len() as i32;
        let b = if b == -1 { n } else { b };
        if !(0..=n).contains(&a) || !(a..=n).contains(&b) {
            return Err(TS_E_INVALIDPOS.into());
        }
        Ok((a as usize, b as usize))
    }
    fn send(&self, msg: Message) {
        let _ = self.tx.send(Message::To(self.route, Box::new(msg)));
    }
    fn update(&self) {
        // A server may have requested hidden input. Keep composition only
        // in the system text store until it commits, never in a preview.
        if !self.active.get() || self.route.destination.is_some_and(|d| d.question != 0) {
            return;
        }
        let text = String::from_utf16_lossy(&self.text.borrow());
        self.send(Message::Compose(text));
    }
    fn grant(&self, sink: &ITextStoreACPSink, mode: u32) -> Result<()> {
        self.lock.set(mode);
        let result = unsafe { sink.OnLockGranted(TEXT_STORE_LOCK_FLAGS(mode)) };
        self.lock.set(0);
        result
    }
    fn flush(&self) {
        if self.lock.get() != 0 || self.draining.replace(true) {
            return;
        }
        loop {
            while self.pending.get() != 0 {
                let next = self.pending.replace(0);
                if let Some(sink) = self.sink() {
                    let _ = self.grant(&sink, next);
                }
            }
            self.commit();
            if self.pending.get() != 0 {
                continue;
            }
            // A blur inside a granted edit retires the document only after
            // the lock and any queued upgrades have been released.
            let retiring = self.retiring.take();
            if let Some(binding) = retiring {
                binding.detach(self);
            }
            if self.pending.get() == 0 {
                break;
            }
        }
        self.draining.set(false);
    }
    fn commit(&self) {
        if self.depth.get() != 0 || self.lock.get() != 0 || !self.active.get() {
            return;
        }
        let text = self.text.take();
        if text.is_empty() {
            return;
        }
        self.selection.set((0, 0));
        let value = crate::input_text_lossy(&text);
        let units = text.len();
        drop(text);
        self.send(Message::Text(value, self.input_epoch.stamp()));
        if let Some(sink) = self.sink() {
            let change = TS_TEXTCHANGE {
                acpStart: 0,
                acpOldEnd: units as i32,
                acpNewEnd: 0,
            };
            unsafe {
                self.notifying.set(true);
                let _ = sink.OnTextChange(TEXT_STORE_TEXT_CHANGE_FLAGS(0), &change);
                let _ = sink.OnSelectionChange();
                self.notifying.set(false);
            }
        }
    }
}

struct Thread(ITfThreadMgr);
impl Drop for Thread {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Deactivate();
        }
    }
}

pub struct Context {
    state: Rc<State>,
    binding: Option<Binding>,
}
struct Binding {
    thread: Thread,
    document: ITfDocumentMgr,
    context: ITfContext,
    previous: Option<ITfDocumentMgr>,
}

/// What a window had before the document that it has now. An edit may move the
/// focus, so a binding can still be waiting for the end of that edit when the
/// next one takes the window. What it then gives back is no longer its own.
struct Held {
    window: HWND,
    document: ITfDocumentMgr,
    previous: Option<ITfDocumentMgr>,
}
thread_local! {
    static HELD: RefCell<Option<Rc<Held>>> = const { RefCell::new(None) };
}

/// Returns what the window goes back to once `document` lets go of it, given
/// that it had `before` until now.
fn take_window(
    window: HWND,
    document: &ITfDocumentMgr,
    before: Option<ITfDocumentMgr>,
) -> Option<ITfDocumentMgr> {
    // AddRef and Release can pump messages. Only borrow the slot to copy
    // an Rc or exchange its contents, never while calling the document.
    let old = HELD.with_borrow(Clone::clone);
    let previous = match old.as_deref() {
        Some(h) if h.window == window && before.as_ref() == Some(&h.document) => h.previous.clone(),
        _ => before,
    };
    HELD.replace(Some(Rc::new(Held {
        window,
        document: document.clone(),
        previous: previous.clone(),
    })));
    previous
}

/// Whether `document` still has the window, which it gives up with this.
fn release_window(window: HWND, document: &ITfDocumentMgr) -> bool {
    let old = HELD.with_borrow(Clone::clone);
    let Some(old) = old.filter(|h| h.window == window && h.document == *document) else {
        return false;
    };
    HELD.with_borrow_mut(|held| held.take_if(|h| Rc::ptr_eq(h, &old)))
        .is_some()
}
impl Context {
    pub fn new(
        window: *mut c_void,
        tx: Sender,
        route: Route,
        input_epoch: InputEpoch,
    ) -> Result<Self> {
        let state = State::new(window, tx, route, input_epoch);
        unsafe {
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            let client = manager.Activate()?;
            let thread = Thread(manager);
            let document = thread.0.CreateDocumentMgr()?;
            let store: ITextStoreACP = Store(state.clone()).into();
            let mut context = None;
            let mut cookie = 0;
            document.CreateContext(client, 0, &store, &mut context, &mut cookie)?;
            let context = context.ok_or(Error::from(E_FAIL))?;
            document.Push(&context)?;
            // A null previous manager is a normal initial association.
            let before = thread.0.AssociateFocus(state.window, &document).ok();
            let previous = take_window(state.window, &document, before);
            let binding = Binding {
                thread,
                document,
                context,
                previous,
            };
            let result = binding.thread.0.SetFocus(&binding.document);
            let this = Self {
                state,
                binding: Some(binding),
            };
            result?;
            Ok(this)
        }
    }
    pub fn composing(&self) -> bool {
        self.state.depth.get() != 0
    }
    pub fn layout(&self, window: usize, size: Size, cursor: u32) {
        let mut origin = POINT {
            x: size.x,
            y: size.y,
        };
        if !unsafe { ClientToScreen(HWND(window as _), &mut origin) }.as_bool() {
            return;
        }
        let grid = size.grid();
        let x = origin.x + size.padding() + i32::from(grid.cell_width) * ((cursor & 65535) as i32);
        let y =
            origin.y + size.px(10) as i32 + i32::from(grid.cell_height) * ((cursor >> 16) as i32);
        let caret = RECT {
            left: x,
            top: y,
            right: x + grid.cell_width as i32,
            bottom: y + grid.cell_height as i32,
        };
        let screen = RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + size.width as i32,
            bottom: origin.y + size.height as i32,
        };
        let moved = self.state.caret.replace(caret) != caret;
        if (self.state.screen.replace(screen) != screen || moved)
            && let Some(sink) = self.state.sink()
        {
            unsafe {
                let _ = sink.OnLayoutChange(TS_LC_CHANGE, 1);
            }
        }
    }
    pub fn blur(&mut self) {
        if !self.state.active.replace(false) {
            return;
        }
        drop(self.state.text.take());
        self.state.selection.set((0, 0));
        self.state.send(Message::Compose(String::new()));
        self.state.retiring.replace(self.binding.take());
        self.state.flush();
    }
}
impl Binding {
    fn detach(self, state: &State) {
        unsafe {
            if state.depth.get() > 0
                && let Ok(service) = self.context.cast::<ITfContextOwnerCompositionServices>()
            {
                let _ = service.TerminateComposition(None);
            }
            if release_window(state.window, &self.document) {
                let _ = self
                    .thread
                    .0
                    .AssociateFocus(state.window, self.previous.as_ref());
            }
            if self
                .thread
                .0
                .GetFocus()
                .is_ok_and(|doc| doc == self.document)
            {
                let _ = self.thread.0.SetFocus(self.previous.as_ref());
            }
            let _ = self.document.Pop(TF_POPF_ALL);
            state.sink.take();
        }
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        self.blur();
    }
}

#[implement(ITextStoreACP, ITfContextOwnerCompositionSink)]
struct Store(Rc<State>);

fn callback<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

impl ITfContextOwnerCompositionSink_Impl for Store_Impl {
    fn OnStartComposition(&self, _: Ref<ITfCompositionView>) -> Result<BOOL> {
        callback(|| {
            if !self.0.active.get() {
                return Ok(false.into());
            }
            self.0.depth.set(self.0.depth.get().saturating_add(1));
            Ok(true.into())
        })
    }
    fn OnUpdateComposition(&self, _: Ref<ITfCompositionView>, _: Ref<ITfRange>) -> Result<()> {
        callback(|| {
            self.0.update();
            Ok(())
        })
    }
    fn OnEndComposition(&self, _: Ref<ITfCompositionView>) -> Result<()> {
        callback(|| {
            self.0.depth.set(self.0.depth.get().saturating_sub(1));
            if self.0.depth.get() == 0 && self.0.active.get() {
                self.0.send(Message::Compose(String::new()));
                self.0.flush();
            }
            Ok(())
        })
    }
}

impl ITextStoreACP_Impl for Store_Impl {
    fn AdviseSink(&self, iid: *const GUID, obj: Ref<IUnknown>, _: u32) -> Result<()> {
        callback(|| {
            if iid.is_null() || unsafe { *iid } != ITextStoreACPSink::IID {
                return Err(E_INVALIDARG.into());
            }
            let sink = obj.ok()?.cast::<ITextStoreACPSink>()?;
            self.0.sink.replace(Some(Rc::new(sink)));
            Ok(())
        })
    }
    fn UnadviseSink(&self, _: Ref<IUnknown>) -> Result<()> {
        callback(|| {
            self.0.sink.take();
            Ok(())
        })
    }
    fn RequestLock(&self, flags: u32) -> Result<HRESULT> {
        callback(|| {
            let s = &self.0;
            let sink = s.sink().ok_or(Error::from(E_UNEXPECTED))?;
            let requested = flags & TS_LF_READWRITE.0;
            if s.lock.get() != 0 || s.notifying.get() {
                if flags & TS_LF_SYNC != 0 {
                    return Ok(TS_E_SYNCHRONOUS);
                }
                s.pending.set(s.pending.get() | requested);
                return Ok(TS_S_ASYNC);
            }
            if requested == 0 {
                return Err(E_INVALIDARG.into());
            }
            let result = s.grant(&sink, requested);
            s.flush();
            Ok(result.err().map_or(S_OK, |e| e.code()))
        })
    }
    fn GetStatus(&self) -> Result<TS_STATUS> {
        Ok(TS_STATUS {
            dwDynamicFlags: 0,
            dwStaticFlags: TS_SS_NOHIDDENTEXT,
        })
    }
    fn QueryInsert(&self, a: i32, b: i32, _: u32, start: *mut i32, end: *mut i32) -> Result<()> {
        callback(|| {
            if start.is_null() || end.is_null() {
                return Err(E_POINTER.into());
            }
            let (a, b) = self.0.range(a, b)?;
            unsafe {
                *start = a as i32;
                *end = b as i32;
            }
            Ok(())
        })
    }
    fn GetSelection(
        &self,
        index: u32,
        count: u32,
        out: *mut TS_SELECTION_ACP,
        n: *mut u32,
    ) -> Result<()> {
        callback(|| {
            if self.0.lock.get() == 0 {
                return Err(TS_E_NOLOCK.into());
            }
            if n.is_null() || (count != 0 && out.is_null()) {
                return Err(E_POINTER.into());
            }
            let (a, b) = self.0.selection.get();
            unsafe {
                *n = 0;
                if count != 0 && (index == 0 || index == u32::MAX) {
                    *out = TS_SELECTION_ACP {
                        acpStart: a,
                        acpEnd: b,
                        style: TS_SELECTIONSTYLE {
                            ase: TS_AE_END,
                            fInterimChar: false.into(),
                        },
                    };
                    *n = 1;
                }
            }
            Ok(())
        })
    }
    fn SetSelection(&self, count: u32, selection: *const TS_SELECTION_ACP) -> Result<()> {
        callback(|| {
            self.0.writable()?;
            if count != 0 {
                if selection.is_null() {
                    return Err(E_POINTER.into());
                }
                let item = unsafe { *selection };
                let (a, b) = self.0.range(item.acpStart, item.acpEnd)?;
                self.0.selection.set((a as i32, b as i32));
            }
            Ok(())
        })
    }
    fn GetText(
        &self,
        a: i32,
        b: i32,
        out: PWSTR,
        capacity: u32,
        used: *mut u32,
        run: *mut TS_RUNINFO,
        runs: u32,
        got: *mut u32,
        next: *mut i32,
    ) -> Result<()> {
        callback(|| {
            if self.0.lock.get() == 0 {
                return Err(TS_E_NOLOCK.into());
            }
            let (start, end) = self.0.range(a, b)?;
            if next.is_null()
                || (capacity > 0 && (out.is_null() || used.is_null()))
                || (runs > 0 && (run.is_null() || got.is_null()))
            {
                return Err(E_POINTER.into());
            }
            let text = self.0.text.borrow();
            let mut n = if capacity == 0 && runs == 0 {
                0
            } else {
                end - start
            };
            unsafe {
                if !used.is_null() {
                    *used = 0
                }
                if !got.is_null() {
                    *got = 0
                }
                if capacity != 0 && !out.is_null() {
                    n = n.min(capacity as usize);
                    out.0.copy_from_nonoverlapping(text.as_ptr().add(start), n);
                    if !used.is_null() {
                        *used = n as u32;
                    }
                }
                if n > 0 && runs > 0 && !run.is_null() {
                    *run = TS_RUNINFO {
                        uCount: n as u32,
                        r#type: TS_RT_PLAIN,
                    };
                    if !got.is_null() {
                        *got = 1;
                    }
                }
                *next = a + n as i32;
            }
            Ok(())
        })
    }
    fn SetText(&self, _: u32, a: i32, b: i32, src: &PCWSTR, count: u32) -> Result<TS_TEXTCHANGE> {
        callback(|| {
            self.0.writable()?;
            let (start, end) = self.0.range(a, b)?;
            let data = if count == 0 {
                &[][..]
            } else {
                if src.is_null() || count > 1 << 20 {
                    return Err(E_INVALIDARG.into());
                }
                unsafe { std::slice::from_raw_parts(src.0, count as usize) }
            };
            {
                let mut text = self.0.text.borrow_mut();
                let len = text.len() - (end - start) + data.len();
                if len > 1 << 20 {
                    return Err(E_INVALIDARG.into());
                }
                // A realloc or shortening splice would leave the old text
                // behind. Replace the whole protected allocation instead.
                let mut next = Composition::new(Vec::with_capacity(len));
                next.extend_from_slice(&text[..start]);
                next.extend_from_slice(data);
                next.extend_from_slice(&text[end..]);
                *text = next;
            }
            let pos = a + count as i32;
            self.0.selection.set((pos, pos));
            if self.0.depth.get() > 0 {
                self.0.update();
            }
            Ok(TS_TEXTCHANGE {
                acpStart: a,
                acpOldEnd: end as i32,
                acpNewEnd: pos,
            })
        })
    }
    fn InsertTextAtSelection(
        &self,
        flags: u32,
        text: &PCWSTR,
        n: u32,
        a: *mut i32,
        b: *mut i32,
        change: *mut TS_TEXTCHANGE,
    ) -> Result<()> {
        callback(|| {
            self.0.writable()?;
            let (start, end) = self.0.selection.get();
            let mut finish = end;
            if flags & TS_IAS_QUERYONLY == 0 {
                let c = self.SetText(0, start, end, text, n)?;
                finish = c.acpNewEnd;
                if !change.is_null() {
                    unsafe { *change = c }
                }
            }
            unsafe {
                if !a.is_null() {
                    *a = start
                }
                if !b.is_null() {
                    *b = finish
                }
            }
            Ok(())
        })
    }
    fn GetEndACP(&self) -> Result<i32> {
        callback(|| Ok(self.0.text.borrow().len() as i32))
    }
    fn GetActiveView(&self) -> Result<u32> {
        Ok(1)
    }
    fn GetACPFromPoint(&self, _: u32, _: *const POINT, _: u32) -> Result<i32> {
        callback(|| Ok(self.0.selection.get().1))
    }
    fn GetTextExt(
        &self,
        _: u32,
        _: i32,
        _: i32,
        rect: *mut RECT,
        clipped: *mut BOOL,
    ) -> Result<()> {
        callback(|| {
            if rect.is_null() || clipped.is_null() {
                return Err(E_POINTER.into());
            }
            unsafe {
                *rect = self.0.caret.get();
                *clipped = false.into();
            }
            Ok(())
        })
    }
    fn GetScreenExt(&self, _: u32) -> Result<RECT> {
        callback(|| Ok(self.0.screen.get()))
    }
    fn GetWnd(&self, _: u32) -> Result<HWND> {
        callback(|| Ok(self.0.window))
    }
    fn GetFormattedText(&self, _: i32, _: i32) -> Result<IDataObject> {
        Err(E_NOTIMPL.into())
    }
    fn GetEmbedded(&self, _: i32, _: *const GUID, _: *const GUID) -> Result<IUnknown> {
        Err(TS_E_NOOBJECT.into())
    }
    fn QueryInsertEmbedded(&self, _: *const GUID, _: *const FORMATETC) -> Result<BOOL> {
        Ok(false.into())
    }
    fn InsertEmbedded(&self, _: u32, _: i32, _: i32, _: Ref<IDataObject>) -> Result<TS_TEXTCHANGE> {
        Err(E_NOTIMPL.into())
    }
    fn InsertEmbeddedAtSelection(
        &self,
        _: u32,
        _: Ref<IDataObject>,
        _: *mut i32,
        _: *mut i32,
        _: *mut TS_TEXTCHANGE,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn RequestSupportedAttrs(&self, _: u32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn RequestAttrsAtPosition(&self, _: i32, _: u32, _: *const GUID, _: u32) -> Result<()> {
        Ok(())
    }
    fn RequestAttrsTransitioningAtPosition(
        &self,
        _: i32,
        _: u32,
        _: *const GUID,
        _: u32,
    ) -> Result<()> {
        Ok(())
    }
    fn FindNextAttrTransition(
        &self,
        _: i32,
        halt: i32,
        _: u32,
        _: *const GUID,
        _: u32,
        next: *mut i32,
        found: *mut BOOL,
        offset: *mut i32,
    ) -> Result<()> {
        callback(|| {
            if next.is_null() || found.is_null() || offset.is_null() {
                return Err(E_POINTER.into());
            }
            unsafe {
                *next = halt;
                *found = false.into();
                *offset = 0;
            }
            Ok(())
        })
    }
    fn RetrieveRequestedAttrs(&self, _: u32, _: *mut TS_ATTRVAL, fetched: *mut u32) -> Result<()> {
        callback(|| {
            if fetched.is_null() {
                return Err(E_POINTER.into());
            }
            unsafe { *fetched = 0 };
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[implement(ITextStoreACPSink)]
    struct Sink(ITextStoreACP, Rc<RefCell<String>>);
    impl ITextStoreACPSink_Impl for Sink_Impl {
        fn OnLockGranted(&self, _: TEXT_STORE_LOCK_FLAGS) -> Result<()> {
            self.1.borrow_mut().push('L');
            if self.1.borrow().len() == 1 {
                unsafe {
                    self.0.RequestLock(TS_LF_READWRITE.0)?.ok()?;
                }
            }
            Ok(())
        }
        fn OnTextChange(
            &self,
            _: TEXT_STORE_TEXT_CHANGE_FLAGS,
            _: *const TS_TEXTCHANGE,
        ) -> Result<()> {
            self.1.borrow_mut().push('T');
            unsafe {
                self.0.RequestLock(TS_LF_READ.0)?.ok()?;
            }
            Ok(())
        }
        fn OnSelectionChange(&self) -> Result<()> {
            self.1.borrow_mut().push('S');
            Ok(())
        }
        fn OnLayoutChange(&self, _: TsLayoutCode, _: u32) -> Result<()> {
            Ok(())
        }
        fn OnStatusChange(&self, _: u32) -> Result<()> {
            Ok(())
        }
        fn OnAttrsChange(&self, _: i32, _: i32, _: u32, _: *const GUID) -> Result<()> {
            Ok(())
        }
        fn OnStartEditTransaction(&self) -> Result<()> {
            Ok(())
        }
        fn OnEndEditTransaction(&self) -> Result<()> {
            Ok(())
        }
    }
    #[test]
    fn text_store_checks_outputs_before_writing() -> Result<()> {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let state = State::new(std::ptr::null_mut(), tx, Route::default(), Default::default());
        state.text.replace(vec![65, 66].into());
        let store: ITextStoreACP = Store(state.clone()).into();
        unsafe {
            let (mut a, mut b) = (0, 0);
            store.QueryInsert(1, -1, 2, &mut a, &mut b)?;
            assert_eq!((a, b), (1, 2));
            let error = store
                .QueryInsert(0, 1, 1, &mut a, std::ptr::null_mut())
                .unwrap_err();
            assert_eq!(error.code(), E_POINTER);
            assert_eq!(a, 1);
            // A reentrant operation must not unwind across the system callback.
            let _borrow = state.text.borrow_mut();
            assert_eq!(store.GetEndACP().unwrap_err().code(), E_UNEXPECTED);
        }
        Ok(())
    }

    #[test]
    fn blur_erases_an_unfinished_private_composition() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let state = State::new(
            std::ptr::null_mut(),
            tx,
            Route {
                destination: Some(crate::Destination {
                    view: 1,
                    attempt: 1,
                    question: 2,
                    sample: 0,
                    allowed: true,
                }),
                ..Default::default()
            },
            Default::default(),
        );
        let mut context = Context {
            state: state.clone(),
            binding: None,
        };
        state.depth.set(1);
        state.text.replace(vec![65, 66].into());
        state.selection.set((2, 2));
        context.blur();
        assert!(state.text.borrow().is_empty());
        assert_eq!(state.selection.get(), (0, 0));
        assert!(
            matches!(rx.try_recv(), Ok(Message::To(_, m)) if matches!(*m, Message::Compose(ref s) if s.is_empty()))
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn private_questions_commit_once_without_a_preview() {
        use super::super::Destination;
        let question = Destination {
            view: 4,
            attempt: 5,
            sample: 0,
            question: 7,
            allowed: true,
        };
        let ready = Destination {
            question: 0,
            ..question
        };
        for dest in [None, Some(ready), Some(question)] {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let state = State::new(
                std::ptr::null_mut(),
                tx,
                Route {
                    destination: dest,
                    ..Default::default()
                },
                Default::default(),
            );
            state.depth.set(1);
            let sample = String::from("文字");
            state
                .text
                .replace(sample.encode_utf16().collect::<Vec<_>>().into());
            state.update();
            let preview = rx.try_recv().ok();
            if dest == Some(question) {
                assert!(preview.is_none());
            } else {
                let msg = match preview {
                    Some(Message::To(d, m)) if d.destination == dest => *m,
                    _ => panic!("wrong preview route"),
                };
                assert!(matches!(msg,Message::Compose(s) if s==sample));
            }
            state.depth.set(0);
            state.flush();
            let msg = match rx.try_recv().unwrap() {
                Message::To(d, m) if d.destination == dest => *m,
                _ => panic!("wrong commit route"),
            };
            assert!(matches!(msg,Message::Text(text, _) if *text==sample));
            assert!(state.text.borrow().is_empty() && rx.try_recv().is_err());
        }
    }

    #[test]
    fn polling_a_new_destination_keeps_the_input_child() -> Result<()> {
        use crate::{Host, OK, Wake, moke_focus, moke_poll};
        use windows::Win32::{
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, WS_CHILD, WS_OVERLAPPEDWINDOW,
            },
        };
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let window = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                None,
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                80,
                24,
                None,
                None,
                None,
                None,
            )?;
            let input = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                None,
                WS_CHILD,
                0,
                0,
                80,
                24,
                Some(window),
                None,
                None,
                None,
            )?;
            let mut host = Host::start(Wake(0)).unwrap();
            crate::UI_HOST.set(std::ptr::from_mut(&mut host));
            // A zero-sized surface only needs an IUnknown to accept focus.
            let panel: ITextStoreACP =
                Store(State::new(input.0, host.tx.clone(), Route::default(), host.shared.input_epoch.clone())).into();
            host.panels.insert(
                2,
                crate::Panel {
                    panel: panel.cast()?,
                    window: window.0 as usize,
                    generation: 1,
                    surface: crate::Surface::new(1),
                    size: Default::default(),
                    failed_binding: None,
                },
            );
            assert_eq!(moke_focus(&mut host, 2, input.0), OK);
            for (stage, question, sample) in [
                ("asking", 1, 0),
                ("asking", 2, 0),
                ("ready", 0, 1),
                ("ready", 0, 2),
            ] {
                let old = host.revoked.clone();
                host.shared.events.notify(
                    2,
                    "session",
                    serde_json::json!({
                        "source":"saved", "attempt":3, "stage":stage,
                        "question":question, "paneSample":sample
                    }),
                );
                let mut data = [0; 512];
                assert_eq!(
                    moke_poll(&mut host, data.as_mut_ptr(), data.len(), &mut 0),
                    OK
                );
                let state = &host.ime.as_ref().unwrap().state;
                assert_eq!(state.window, input);
                assert!(state.route.destination == host.shared.events.destination(2));
                assert!(old.load(std::sync::atomic::Ordering::Acquire));
            }
            host.shutdown();
            host.worker.take().unwrap().join().unwrap();
            crate::UI_HOST.set(std::ptr::null_mut());
            drop(panel);
            DestroyWindow(window)?;
            CoUninitialize();
        }
        Ok(())
    }

    #[test]
    fn a_binding_that_lets_go_late_leaves_the_window_to_the_next() -> Result<()> {
        use windows::Win32::{
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
            },
        };
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                80,
                24,
                None,
                None,
                None,
                None,
            )?;
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            let had = |c: &Context| {
                let b = c.binding.as_ref().unwrap();
                b.thread.0.AssociateFocus(window, &b.document).ok() == Some(b.document.clone())
            };
            let mut first = Context::new(window.0, tx.clone(), Route::default(), Default::default())?;
            assert!(had(&first));
            let before = first.binding.as_ref().unwrap().previous.clone();
            // An edit is still under way as the focus goes and comes back.
            first.state.draining.set(true);
            first.blur();
            let mut second = Context::new(window.0, tx, Route::default(), Default::default())?;
            first.state.draining.set(false);
            first.state.flush();
            assert!(first.state.retiring.borrow().is_none());
            assert!(had(&second));
            assert!(second.binding.as_ref().unwrap().previous == before);
            second.blur();
            assert!(HELD.with_borrow(|held| held.is_none()));
            DestroyWindow(window)?;
        }
        Ok(())
    }

    #[test]
    fn nested_requests_wait_for_the_whole_notification() -> Result<()> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let state = State::new(std::ptr::null_mut(), tx, Route::default(), Default::default());
        let store: ITextStoreACP = Store(state.clone()).into();
        let trace = Rc::new(RefCell::new(String::new()));
        state
            .sink
            .replace(Some(Rc::new(Sink(store.clone(), trace.clone()).into())));
        state
            .text
            .replace("中文".encode_utf16().collect::<Vec<_>>().into());
        state.lock.set(TS_LF_READWRITE.0);
        unsafe {
            store.SetSelection(&[TS_SELECTION_ACP {
                acpStart: 1,
                acpEnd: -1,
                ..Default::default()
            }])?;
            assert_eq!(state.selection.get(), (1, 2));
            let (mut used, mut got, mut next) = (1, 1, 0);
            store.GetText(1, -1, &mut [], &mut used, &mut [], &mut got, &mut next)?;
            assert_eq!((used, got, next), (0, 0, 1));
            state.lock.set(0);
            store.RequestLock(TS_LF_READ.0)?.ok()?;
        }
        state.sink.take();
        assert_eq!(trace.borrow().as_str(), "LLTSL");
        assert!(
            matches!(rx.try_recv(),Ok(Message::To(_, m)) if matches!(*m,Message::Text(ref s, _) if **s=="中文"))
        );
        assert!(rx.try_recv().is_err());
        Ok(())
    }
}
