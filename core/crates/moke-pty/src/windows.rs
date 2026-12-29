// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! ConPTY. A console host sits between the program and the two pipes.
mod directory;
mod environment;
mod lifetime;
use super::{Control, Program, Size};
pub use environment::user_environment;
use std::{
    ffi::{OsStr, c_void},
    io, mem,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    pin::pin,
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll, Waker},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions},
    sync::{mpsc, watch},
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_SHARE_NONE, OPEN_EXISTING, SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
        },
        System::{
            Console::{
                COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
                SetConsoleCtrlHandler,
            },
            LibraryLoader::{
                GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
                LoadLibraryExW,
            },
            Threading::{
                CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
                EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE,
                InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
                RegisterWaitForSingleObject, STARTF_USESTDHANDLES, STARTUPINFOEXW,
                UnregisterWaitEx, UpdateProcThreadAttribute, WT_EXECUTEONLYONCE,
            },
        },
    },
    core::HRESULT,
};

const PIPE: u32 = 128 << 10;

type Create = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> HRESULT;
type Resize = unsafe extern "system" fn(HPCON, COORD) -> HRESULT;
type Close = unsafe extern "system" fn(HPCON);
#[derive(Clone, Copy)]
struct Host {
    create: Create,
    flags: u32,
    resize: Resize,
    close: Close,
}
impl Host {
    const SYSTEM: Self = Self {
        create: CreatePseudoConsole,
        flags: 0,
        resize: ResizePseudoConsole,
        close: ClosePseudoConsole,
    };
    /// Loaded once and never unloaded: consoles may outlive any session.
    fn current() -> Self {
        static HOST: OnceLock<Host> = OnceLock::new();
        *HOST.get_or_init(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| {
                    let dir = exe.parent()?.join("conpty");
                    if !dir.join("OpenConsole.exe").is_file() {
                        return None;
                    }
                    Self::load(&dir.join("conpty.dll"))
                })
                .unwrap_or(Self::SYSTEM)
        })
    }
    fn load(library: &Path) -> Option<Self> {
        let path = wide(library.as_os_str());
        // SAFETY: a full path, so that no other directory is searched. The
        // signatures are the documented ones of this library.
        unsafe {
            let module = LoadLibraryExW(
                path.as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return None;
            }
            type Proc = unsafe extern "system" fn() -> isize;
            let find = |name: &[u8]| GetProcAddress(module, name.as_ptr());
            // Widths by code point, as the terminal here counts, and not by
            // cluster. Both then agree on where the cursor is.
            const GLYPH_WIDTH_WCSWIDTH: u32 = 0x10;
            Some(Self {
                flags: GLYPH_WIDTH_WCSWIDTH,
                create: mem::transmute::<Proc, Create>(find(b"ConptyCreatePseudoConsole\0")?),
                resize: mem::transmute::<Proc, Resize>(find(b"ConptyResizePseudoConsole\0")?),
                close: mem::transmute::<Proc, Close>(find(b"ConptyClosePseudoConsole\0")?),
            })
        }
    }
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}
fn coord(size: Size) -> COORD {
    COORD {
        X: size.cols.clamp(1, i16::MAX as u16) as i16,
        Y: size.rows.clamp(1, i16::MAX as u16) as i16,
    }
}
fn check(result: HRESULT) -> io::Result<()> {
    if result >= 0 {
        return Ok(());
    }
    // The system's own code when the result wraps one.
    let code = if result as u32 >> 16 == 0x8007 {
        result & 0xffff
    } else {
        result
    };
    Err(io::Error::from_raw_os_error(code))
}

/// Our end of one pipe is asynchronous, the console's end is not: a console
/// host accepts only synchronous handles.
fn pipe(ours_reads: bool) -> io::Result<(NamedPipeServer, OwnedHandle)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        r"\\.\pipe\moke-pty-{}-{}-{:x}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        // Not a secret: only one client is ever accepted, and it is opened next.
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64)
    );
    let server = ServerOptions::new()
        .access_inbound(ours_reads)
        .access_outbound(!ours_reads)
        .first_pipe_instance(true)
        .max_instances(1)
        .reject_remote_clients(true)
        .pipe_mode(PipeMode::Byte)
        .in_buffer_size(PIPE)
        .out_buffer_size(PIPE)
        .create(&name)?;
    let path = wide(OsStr::new(&name));
    // SAFETY: a valid path; the handle is owned at once.
    let client = unsafe {
        let handle = CreateFileW(
            path.as_ptr(),
            if ours_reads {
                GENERIC_WRITE
            } else {
                GENERIC_READ
            },
            FILE_SHARE_NONE,
            null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(handle)
    };
    // The client is there, so this only tells the server's side of it and
    // never waits. Without it nothing would ever be read.
    let connected = pin!(server.connect()).poll(&mut Context::from_waker(Waker::noop()));
    match connected {
        Poll::Ready(result) => result?,
        Poll::Pending => return Err(io::ErrorKind::NotConnected.into()),
    }
    Ok((server, client))
}

/// Quotes one argument the way the C runtime splits a command line.
fn quote(arg: &OsStr, line: &mut Vec<u16>) {
    let plain = !arg.is_empty()
        && !arg
            .encode_wide()
            .any(|c| matches!(c, 0x20 | 0x09 | 0x0a | 0x0b | 0x22));
    if plain {
        line.extend(arg.encode_wide());
        return;
    }
    line.push(u16::from(b'"'));
    let mut slashes = 0;
    for c in arg.encode_wide() {
        if c == u16::from(b'\\') {
            slashes += 1;
        } else {
            if c == u16::from(b'"') {
                line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes + 1));
            }
            slashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
    line.push(u16::from(b'"'));
}
/// Argument text for copying a built-in profile to a custom program.
pub fn argument_text(args: &[String]) -> String {
    let mut line = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            line.push(b' ' as u16);
        }
        quote(OsStr::new(arg), &mut line);
    }
    String::from_utf16(&line).expect("quoted Unicode arguments")
}
fn command_line(program: &Program, raw: &OsStr) -> Vec<u16> {
    let mut line = Vec::new();
    quote(program.program.as_os_str(), &mut line);
    for arg in &program.args {
        line.push(u16::from(b' '));
        quote(arg, &mut line);
    }
    if !raw.is_empty() {
        line.push(u16::from(b' '));
        line.extend(raw.encode_wide());
    }
    line.push(0);
    line
}
/// An attribute list for one process creation.
struct Attributes(Vec<usize>);
impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
        let mut bytes = 0;
        // SAFETY: the null query reports the required size by failing. Only
        // a successfully initialized, pointer-aligned buffer owns a list.
        unsafe {
            if InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes) != 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || bytes == 0 {
                return Err(error);
            }
            let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            let list = buffer.as_mut_ptr().cast();
            if InitializeProcThreadAttributeList(list, count, 0, &mut bytes) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(buffer))
        }
    }
    fn raw(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }
    /// # Safety
    ///
    /// `value` must be what `attribute` expects and outlive this list.
    unsafe fn set(&mut self, attribute: u32, value: *const c_void, len: usize) -> io::Result<()> {
        let list = self.raw();
        if unsafe {
            UpdateProcThreadAttribute(list, 0, attribute as usize, value, len, null_mut(), null())
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialized in `new`.
        unsafe { DeleteProcThreadAttributeList(self.raw()) }
    }
}

/// The pseudo console. Its handle is only ever used under the lock.
struct Console {
    host: Host,
    handle: HPCON,
}
impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: created by the same host and closed once.
        unsafe { (self.host.close)(self.handle) }
    }
}

struct Active {
    console: Console,
    size: Size,
}

pub(super) struct Inner {
    pub(super) process_id: u32,
    active: Arc<Mutex<Option<Active>>>,
    closing: AtomicBool,
    runtime: tokio::runtime::Handle,
    discard: watch::Sender<bool>,
    status: watch::Receiver<Option<u32>>,
    _exit: Exit,
}

impl Inner {
    pub async fn resize(&self, size: Size) -> io::Result<()> {
        let slot = self.active.clone();
        self.runtime
            .spawn_blocking(move || {
                let mut slot = slot.lock().unwrap();
                if let Some(active) = slot.as_mut()
                    && active.size != size
                {
                    // SAFETY: close cannot take the console until we unlock.
                    check(unsafe {
                        (active.console.host.resize)(active.console.handle, coord(size))
                    })?;
                    active.size = size;
                }
                Ok(())
            })
            .await?
    }
    pub async fn exited(&self) -> u32 {
        let mut status = self.status.clone();
        let result = status.wait_for(Option::is_some).await;
        result.ok().and_then(|s| *s).unwrap_or(u32::MAX)
    }
    pub fn close(&self, discard: bool) {
        if discard {
            self.discard.send_replace(true);
        }
        if !self.closing.swap(true, Ordering::AcqRel) {
            let slot = self.active.clone();
            self.runtime.spawn_blocking(move || {
                let console = slot.lock().unwrap().take();
                drop(console);
            });
        }
    }
}
impl Drop for Inner {
    fn drop(&mut self) {
        self.close(true);
    }
}

/// Reports the exit once, from a thread of the system's pool.
struct Exit {
    wait: HANDLE,
    context: *mut Exited,
}
struct Exited {
    process: OwnedHandle,
    status: watch::Sender<Option<u32>>,
}
// SAFETY: both only name what `drop` releases once.
unsafe impl Send for Exit {}
unsafe impl Sync for Exit {}
unsafe extern "system" fn on_exit(context: *mut c_void, _: bool) {
    // SAFETY: `Exit` keeps it alive until no callback can run any more.
    let exited = unsafe { &*context.cast::<Exited>() };
    let mut code = u32::MAX;
    // SAFETY: the process handle is open and signalled.
    unsafe { GetExitCodeProcess(exited.process.as_raw_handle(), &mut code) };
    exited.status.send_replace(Some(code));
}
impl Exit {
    fn watch(process: OwnedHandle) -> io::Result<(Self, watch::Receiver<Option<u32>>)> {
        let (status, receiver) = watch::channel(None);
        let raw = process.as_raw_handle();
        let context = Box::into_raw(Box::new(Exited { process, status }));
        let mut wait = null_mut();
        // SAFETY: the context outlives the registration.
        unsafe {
            if RegisterWaitForSingleObject(
                &mut wait,
                raw,
                Some(on_exit),
                context.cast(),
                INFINITE,
                WT_EXECUTEONLYONCE,
            ) == 0
            {
                let error = io::Error::last_os_error();
                drop(Box::from_raw(context));
                return Err(error);
            }
        }
        Ok((Self { wait, context }, receiver))
    }
}
impl Drop for Exit {
    fn drop(&mut self) {
        // SAFETY: waits for a running callback, after which none follows.
        unsafe {
            // A failed unregister gives no lifetime guarantee for the callback.
            if UnregisterWaitEx(self.wait, INVALID_HANDLE_VALUE) != 0 {
                drop(Box::from_raw(self.context));
            }
        }
    }
}

/// What the program shows, as the console host draws it.
pub struct Output(mpsc::Receiver<io::Result<Vec<u8>>>);
impl Output {
    // Start reading before process creation. Backpressure is bounded while the
    // link is alive. After cancellation keep draining even a full pipe: older
    // console hosts cannot complete ClosePseudoConsole otherwise.
    fn start(mut pipe: NamedPipeServer, mut discard: watch::Receiver<bool>) -> Self {
        let (send, receive) = mpsc::channel(2);
        tokio::spawn(async move {
            let mut buffer = vec![0; 64 << 10];
            let mut draining = false;
            loop {
                let chunk = match pipe.read(&mut buffer).await {
                    Ok(0) => break,
                    Ok(_) if draining => continue,
                    Ok(n) => Ok(buffer[..n].to_vec()),
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => break,
                    Err(e) => Err(e),
                };
                let failed = chunk.is_err();
                tokio::select! {
                    _ = discard.changed() => draining = true,
                    result = send.send(chunk) => draining = result.is_err(),
                }
                if failed {
                    break;
                }
            }
        });
        Self(receive)
    }

    /// None once the console is gone and everything was read.
    pub async fn read(&mut self) -> io::Result<Option<Vec<u8>>> {
        self.0.recv().await.transpose()
    }
}
pub struct Input(NamedPipeServer);
impl Input {
    pub async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(bytes).await
    }
}

/// Starts `program`. This takes some milliseconds and belongs on a blocking
/// thread, inside a runtime, which later closes the pseudo console.
pub fn spawn(program: &Program, size: Size) -> io::Result<(Control, Output, Input)> {
    spawn_raw(program, size, OsStr::new(""))
}

/// Append user-supplied argument text verbatim after the structured arguments.
/// The executable is still supplied separately to CreateProcessW.
pub fn spawn_raw(
    program: &Program,
    size: Size,
    raw: &OsStr,
) -> io::Result<(Control, Output, Input)> {
    let runtime = tokio::runtime::Handle::current();
    // Clear an inherited "ignore Ctrl+C" flag so child shells respond to Ctrl+C.
    // SAFETY: NULL with FALSE only restores default Ctrl+C inheritance.
    if unsafe { SetConsoleCtrlHandler(None, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let host = Host::current();
    let (output, screen) = pipe(true)?;
    let (input, keyboard) = pipe(false)?;
    let (discard, cancel) = watch::channel(false);
    let output = Output::start(output, cancel);
    // A restricted parent job or a denied process query can prevent
    // crash cleanup. The console still supports its normal close path.
    let started = (host.flags != 0).then(lifetime::Starting::new);
    let mut handle: HPCON = 0;
    // SAFETY: both handles are open; the host duplicates them.
    check(unsafe {
        (host.create)(
            coord(size),
            keyboard.as_raw_handle(),
            screen.as_raw_handle(),
            host.flags,
            &mut handle,
        )
    })?;
    let console = Console { host, handle };
    if let Some(Ok(started)) = started {
        let _ = started.attach();
    }
    // Only the console may hold its ends, or the pipes would never end.
    drop((screen, keyboard));

    let mut attributes = Attributes::new(1)?;
    // SAFETY: the console handle is passed by value and outlives CreateProcessW.
    unsafe {
        attributes.set(
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            handle as *const c_void,
            size_of::<HPCON>(),
        )?;
    }
    // SAFETY: plain data.
    let mut startup: STARTUPINFOEXW = unsafe { mem::zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // Without this a redirected handle of this process would win over the console.
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.lpAttributeList = attributes.raw();
    let application = wide(program.program.as_os_str());
    let invalid = |s: &OsStr| s.encode_wide().any(|c| c == 0);
    if !program.program.is_absolute()
        || invalid(program.program.as_os_str())
        || invalid(raw)
        || program
            .directory
            .as_ref()
            .is_some_and(|p| invalid(p.as_os_str()))
        || program.args.iter().any(|a| invalid(a))
        || program.environment.iter().any(|(k, v)| {
            k.is_empty() || invalid(k) || invalid(v) || k.encode_wide().any(|c| c == b'=' as u16)
        })
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let directory = program.directory.as_ref().map(|d| wide(d.as_os_str()));
    // SAFETY: plain data.
    let mut info: PROCESS_INFORMATION = unsafe { mem::zeroed() };
    // A malformed user block can make process creation fail with
    // ERROR_INVALID_PARAMETER. Retry only that case, with a fresh command
    // line because CreateProcessW can modify its buffer even on failure.
    let mut fresh = true;
    loop {
        let Some(environment) = environment::block(&program.environment, fresh) else {
            fresh = false;
            continue;
        };
        let mut line = command_line(program, raw);
        // SAFETY: every pointer refers to a live, terminated buffer.
        let started = unsafe {
            CreateProcessW(
                application.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                environment.as_ptr().cast(),
                directory.as_ref().map_or(null(), |d| d.as_ptr()),
                &startup.StartupInfo,
                &mut info,
            )
        };
        if started != 0 {
            break;
        }
        let err = io::Error::last_os_error();
        if !fresh || err.raw_os_error() != Some(87) {
            return Err(err);
        }
        fresh = false;
    }
    // SAFETY: both handles are ours now.
    let process = unsafe {
        CloseHandle(info.hThread);
        OwnedHandle::from_raw_handle(info.hProcess)
    };
    let (exit, status) = Exit::watch(process)?;
    let control = Control(Arc::new(Inner {
        process_id: info.dwProcessId,
        active: Arc::new(Mutex::new(Some(Active { console, size }))),
        closing: AtomicBool::new(false),
        runtime,
        discard,
        status,
        _exit: exit,
    }));
    Ok((control, output, Input(input)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    pub(super) fn system(name: &str) -> std::path::PathBuf {
        Path::new(&std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join(name)
    }
    async fn text(output: &mut Output) -> String {
        let mut all = Vec::new();
        while let Some(chunk) = output.read().await.unwrap() {
            all.extend(chunk);
        }
        String::from_utf8_lossy(&all).into_owned()
    }
    pub(super) const SIZE: Size = Size { cols: 80, rows: 25 };

    #[test]
    fn arguments_survive_the_command_line() {
        let program = Program {
            program: "C:\\a b\\x.exe".into(),
            args: ["plain", "", "two words", "a\"b", "end\\", "end \\"]
                .map(Into::into)
                .into(),
            ..Program::default()
        };
        let line = String::from_utf16(&command_line(&program, OsStr::new(""))).unwrap();
        assert_eq!(
            line,
            "\"C:\\a b\\x.exe\" plain \"\" \"two words\" \"a\\\"b\" end\\ \"end \\\\\"\0"
        );
    }

    #[test]
    fn manual_suffix_is_verbatim() {
        let program = Program {
            program: r"C:\a b\x.exe".into(),
            ..Program::default()
        };
        let raw = r#" /c echo "" "中 文" \"#;
        let line = String::from_utf16(&command_line(&program, OsStr::new(raw))).unwrap();
        assert_eq!(line, format!("\"C:\\a b\\x.exe\" {raw}\0"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_program_shows_its_output_and_reports_its_exit() {
        let program = Program {
            program: system("cmd.exe"),
            args: ["/d", "/c", "echo %MOKE_PTY%& exit 7"]
                .map(Into::into)
                .into(),
            environment: vec![("moke_pty".into(), "from-here".into())],
            ..Program::default()
        };
        let (control, mut output, _input) = spawn(&program, SIZE).unwrap();
        let shown = tokio::spawn(async move { text(&mut output).await });
        tokio::time::timeout(Duration::from_secs(10), async {
            assert_eq!(control.exited().await, 7);
            control.finish();
            assert!(shown.await.unwrap().contains("from-here"));
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn closing_ends_console_programs() {
        // `start /b` runs a background process still attached to the console.
        let program = Program {
            program: system("cmd.exe"),
            args: [
                "/d",
                "/c",
                "start /b ping -n 60 127.0.0.1 >nul & ping -n 60 127.0.0.1",
            ]
            .map(Into::into)
            .into(),
            ..Program::default()
        };
        let (control, mut output, mut input) = spawn(&program, SIZE).unwrap();
        tokio::time::timeout(Duration::from_secs(12), async {
            let mut bytes = Vec::new();
            while !String::from_utf8_lossy(&bytes).contains("127.0.0.1") {
                bytes.extend(output.read().await.unwrap().expect("premature EOF"));
                if bytes.windows(3).any(|w| w == b"\x1b[c") {
                    input.write(b"\x1b[?64;1;2;6;9;15;18;21;22c").await.unwrap();
                    bytes.clear();
                }
            }
            control.close();
            control.close();
            control.exited().await;
            text(&mut output).await;
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn child_uses_fresh_path_and_accepts_interrupt() {
        // Exercise the process-wide handler only inside this test's child.
        const MARK: &str = "MOKE_TEST_INHERITED_EVENT";
        if std::env::var_os(MARK).is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "windows::tests::child_uses_fresh_path_and_accepts_interrupt",
                    "--nocapture",
                ])
                .env(MARK, "1")
                .env("PATH", "MOKE_PARENT_PATH")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        // SAFETY: only changes Ctrl+C handling of this isolated test host.
        assert_ne!(unsafe { SetConsoleCtrlHandler(None, 1) }, 0);
        let path = user_environment()("PATH").unwrap();
        assert_ne!(path, OsStr::new("MOKE_PARENT_PATH"));
        let address = std::net::Ipv4Addr::LOCALHOST.to_string();
        let program = Program {
            program: system("ping.exe"),
            args: ["-n", "45", address.as_str()].map(Into::into).into(),
            directory: Some(std::env::temp_dir()),
            ..Default::default()
        };
        let (control, mut output, mut input) = spawn(&program, SIZE).unwrap();
        let check = async {
            let mut bytes = Vec::new();
            while !String::from_utf8_lossy(&bytes).contains(&address) {
                bytes.extend(output.read().await.unwrap().expect("ping did not start"));
                if bytes.windows(3).any(|w| w == b"\x1b[c") {
                    input.write(b"\x1b[?64;1;2;6;9;15;18;21;22c").await.unwrap();
                    bytes.clear();
                }
            }
            input.write(b"\x03").await.unwrap();
            control.exited().await;
            control.finish();
            text(&mut output).await;
        };
        tokio::time::timeout(Duration::from_secs(12), check)
            .await
            .unwrap();
    }

    #[test]
    fn host_matches_the_staged_runtime() {
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("conpty");
        let staged = dir.join("conpty.dll").is_file() && dir.join("OpenConsole.exe").is_file();
        assert_eq!(Host::current().flags, if staged { 0x10 } else { 0 });
    }

    #[test]
    fn a_missing_program_is_an_error() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _in = runtime.enter();
        let program = Program {
            program: system("no-such-program.exe"),
            ..Program::default()
        };
        assert_eq!(
            spawn(&program, SIZE).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
    }
}
