// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The only output from a fault is one fixed numeric record. No path,
//! allocation, report generation or lock acquisition on the signal path.
use super::{Architecture, Build, Capture, Directory, Fault, Journal};
use crate::diagnostics::source_key;
use crate::diagnostics::valid_id;
use std::{
    io::{self, Read},
    os::fd::{AsRawFd, RawFd},
    ptr,
    sync::atomic::{AtomicBool, AtomicPtr, Ordering},
};

pub(super) const SIGNALS: [i32; 6] = [
    libc::SIGABRT,
    libc::SIGBUS,
    libc::SIGFPE,
    libc::SIGILL,
    libc::SIGSEGV,
    libc::SIGTRAP,
];
const ARM: u64 = 1 << 48;
const DEBUG: u64 = 1 << 49;
const PANIC: u64 = 1 << 50;
const TAG: u64 = (u32::from_le_bytes(*b"UXF1") as u64) << 32;
const SIZE: usize = 6 * size_of::<u64>();

struct Slot {
    pid: libc::pid_t,
    fd: RawFd,
    _owner: std::fs::File,
    version: u64,
    code: u64,
    os: u64,
    claimed: AtomicBool,
}

// Registered once per process. The slot and descriptor are never released
// while a handler could be running, including after window shutdown.
static SLOT: AtomicPtr<Slot> = AtomicPtr::new(ptr::null_mut());

fn record(kind: u64, source: u64, detail: u32) {
    let raw = SLOT.load(Ordering::Acquire);
    if raw.is_null() {
        return;
    }
    // SAFETY: the published slot is immutable and lives for the process.
    // A child between fork and exec never writes the parent's record.
    unsafe {
        let slot = &*raw;
        if libc::getpid() != slot.pid {
            return;
        }
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if libc::clock_gettime(libc::CLOCK_REALTIME, &mut time) != 0 {
            return;
        }
        let millis = (time.tv_sec as u64)
            .wrapping_mul(1000)
            .wrapping_add(time.tv_nsec as u64 / 1_000_000);
        let words = [
            millis,
            slot.version,
            slot.code,
            slot.os | kind,
            source,
            TAG | u64::from(detail),
        ];
        // Never wait for another fault, including a signal interrupting this
        // very thread. A panic can unwind into a host that keeps running.
        if slot.claimed.swap(true, Ordering::Acquire) {
            return;
        }
        let complete = libc::write(slot.fd, words.as_ptr().cast(), SIZE) == SIZE as isize;
        if !complete {
            // Do not combine a partial replacement with an earlier panic.
            libc::ftruncate(slot.fd, 0);
        }
        if kind == PANIC && libc::lseek(slot.fd, 0, libc::SEEK_SET) == 0 {
            // A later fatal signal replaces this panic in the same 48 bytes.
            slot.claimed.store(false, Ordering::Release);
        }
        if complete {
            libc::fsync(slot.fd);
        }
    }
}

extern "C" fn fatal(signal: i32, _info: *mut libc::siginfo_t, _context: *mut libc::c_void) {
    record(0, 0, signal as u32);
    // SAFETY: all operations are async-signal-safe and use only local
    // storage. Let the OS terminate this thread by the original signal.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(signal, &action, ptr::null_mut());
        // Darwin: preserve the machine context of a synchronous fault by
        // returning to its instruction. SI_USER and friends start at 0x10001.
        #[cfg(target_os = "macos")]
        if !_info.is_null()
            && matches!(
                signal,
                libc::SIGBUS | libc::SIGFPE | libc::SIGILL | libc::SIGSEGV
            )
            && (1..0x10000).contains(&(*_info).si_code)
        {
            return;
        }
        // A delivered signal may have no instruction to retry. In particular,
        // translated processes can report a hardware code even for raise().
        libc::sigaddset(&mut action.sa_mask, signal);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &action.sa_mask, ptr::null_mut());
        libc::raise(signal);
    }
}

fn handlers() -> io::Result<()> {
    // SAFETY: install the three-argument handler, saving each original
    // disposition for rollback. Do not change SIGPIPE or signal masks.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = fatal as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_RESETHAND;
        libc::sigemptyset(&mut action.sa_mask);
        let mut previous = Vec::with_capacity(SIGNALS.len());
        for signal in SIGNALS {
            let mut old = std::mem::MaybeUninit::uninit();
            if libc::sigaction(signal, &action, old.as_mut_ptr()) != 0 {
                let error = io::Error::last_os_error();
                for (n, prior) in previous {
                    libc::sigaction(n, &prior, ptr::null_mut());
                }
                return Err(error);
            }
            previous.push((signal, old.assume_init()));
        }
    }
    Ok(())
}

pub(super) fn install(directory: &Directory, build: Build) -> io::Result<()> {
    // Registration can fail before the slot is published. Serialize installers
    // only; a fault never touches this mutex, even during startup.
    static INSTALL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = INSTALL.lock().map_err(|_| io::ErrorKind::Other)?;
    if std::thread::panicking() || !SLOT.load(Ordering::Acquire).is_null() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let id = crate::new_id().map_err(|_| io::ErrorKind::Other)?;
    let name = format!("fault_{id}.bin");
    let file = directory.file(&name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    file.try_lock()?;
    let pack = |v: u64, n: u16| (v << 16) | u64::from(n);
    let slot = Box::new(Slot {
        // SAFETY: getpid takes no arguments.
        pid: unsafe { libc::getpid() },
        fd: file.as_raw_fd(),
        _owner: file,
        version: build.version.into_iter().fold(0, pack),
        code: build.version_code,
        os: build.os.into_iter().fold(0, pack)
            | if matches!(build.arch, Architecture::Arm64) {
                ARM
            } else {
                0
            }
            | if build.debug { DEBUG } else { 0 },
        claimed: AtomicBool::new(false),
    });
    if let Err(e) = handlers() {
        let _ = directory.remove(&name);
        return Err(e);
    }
    // The close-on-exec descriptor and its owner live until process exit.
    SLOT.store(Box::into_raw(slot), Ordering::Release);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let (source, line) = info
            .location()
            .map(|loc| (source_key(loc.file()), loc.line()))
            .unwrap_or_default();
        record(PANIC, source, line);
        previous(info);
    }));
    Ok(())
}

fn decode(bytes: &[u8]) -> Option<(u64, Capture)> {
    let raw: &[u8; SIZE] = bytes.try_into().ok()?;
    let [time, version, version_code, os, source, end] = raw
        .as_chunks::<8>()
        .0
        .first_chunk::<6>()?
        .map(u64::from_ne_bytes);
    if end >> 32 != TAG >> 32 || os >> 51 != 0 || time > 9_999_999_999_999 {
        return None;
    }
    let build = Build {
        version: [
            (version >> 48) as u16,
            (version >> 32) as u16,
            (version >> 16) as u16,
            version as u16,
        ],
        version_code,
        os: [(os >> 32) as u16, (os >> 16) as u16, os as u16],
        arch: if os & ARM != 0 {
            Architecture::Arm64
        } else {
            Architecture::X64
        },
        debug: os & DEBUG != 0,
    };
    let fault = if os & PANIC != 0 {
        Fault::Panic {
            source,
            line: end as u32,
        }
    } else if source == 0 && SIGNALS.contains(&(end as i32)) {
        Fault::Signal(end as i32)
    } else {
        return None;
    };
    Some((time, Capture { build, fault }))
}

// Under the journal lock, an active process still owns the emergency lock.
// Reusing its id and timestamp makes recovery after a second crash idempotent.
pub(super) fn recover(journal: &Journal) -> io::Result<()> {
    let dir = &journal.0;
    for name in dir.names()? {
        let Some(id) = name
            .strip_prefix("fault_")
            .and_then(|s| s.strip_suffix(".bin"))
            .filter(|s| valid_id(s))
        else {
            continue;
        };
        let file = dir.file(&name, libc::O_RDONLY)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => continue,
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
        let mut bytes = Vec::new();
        (&file).take(SIZE as u64 + 1).read_to_end(&mut bytes)?;
        if let Some((time, capture)) = decode(&bytes) {
            journal.publish(time, id, &capture)?;
        }
        dir.remove(&name)?;
    }
    Ok(())
}
