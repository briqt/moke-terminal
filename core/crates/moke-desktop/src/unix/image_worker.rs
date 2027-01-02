// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Limits for a fresh, single-threaded Linux image decoder. Install them
//! before passing any file data to the system codec.

/// Only read the host's private regular file. A replaced FIFO must
/// never hold up a preview or the next request behind it.
pub fn open(path: &std::path::Path) -> Option<std::io::Take<std::fs::File>> {
    use std::{fs::File, io::Read, os::unix::fs::OpenOptionsExt};
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    let limit = moke_domain::plan_preview("image.png", 0, true, None).hard_bytes as u64;
    (meta.is_file() && meta.len() <= limit).then(|| file.take(meta.len()))
}

/// Discard inherited descriptors before creating the codec. A glycin
/// loader owns an open stream as soon as it has been constructed.
pub fn prepare<T>(create: impl FnOnce() -> Option<T>) -> Option<T> {
    use libc::*;
    // SAFETY: This only configures the freshly executed worker. Limits
    // are copied synchronously and the only input/output is on fd 0/1.
    unsafe {
        for (resource, limit) in [
            (RLIMIT_CORE, 0),
            (RLIMIT_CPU, 7),
            (RLIMIT_AS, 1024 * 1024 * 1024),
        ] {
            if setrlimit(
                resource,
                &rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                },
            ) != 0
            {
                return None;
            }
        }
        if syscall(SYS_close_range, 3u32, u32::MAX, 0u32) != 0
            || prctl(PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
            || prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
        {
            return None;
        }
        alarm(12);
    }
    let codec = create()?;
    (uses_glycin() || restrict_codec()).then_some(codec)
}

// Probe the already loaded GdkPixbuf library and its own dependencies.
// A version number cannot identify a build with the optional backend.
// Glycin starts its own sandbox and needs process and IPC operations.
// Legacy in-process codecs must run with the syscall filter below.
fn uses_glycin() -> bool {
    // SAFETY: No new libraries are loaded. Only test for the symbol,
    // never call it or retain its address past dlclose.
    unsafe {
        let module = libc::dlopen(
            c"libgdk_pixbuf-2.0.so.0".as_ptr(),
            libc::RTLD_NOLOAD | libc::RTLD_LAZY,
        );
        if module.is_null() {
            return false;
        }
        let present = !libc::dlsym(module, c"gly_loader_load".as_ptr()).is_null();
        libc::dlclose(module);
        present
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn restrict_codec() -> bool {
    false
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn restrict_codec() -> bool {
    use libc::*;
    // Linux audit ABI (little-endian, 64-bit). Check the architecture
    // before interpreting any syscall numbers.
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc00000b7;
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000003e;
    let allowed = [
        SYS_read,
        SYS_write,
        SYS_close,
        SYS_brk,
        SYS_mmap,
        SYS_munmap,
        SYS_mremap,
        SYS_mprotect,
        SYS_madvise,
        SYS_futex,
        SYS_clock_gettime,
        SYS_getrandom,
        SYS_getpid,
        SYS_gettid,
        SYS_rt_sigreturn,
        SYS_exit,
        SYS_exit_group,
    ];
    // The first two fields of seccomp_data are nr and arch.
    let load = (BPF_LD | BPF_W | BPF_ABS) as u16;
    let eq = (BPF_JMP | BPF_JEQ | BPF_K) as u16;
    let ret = (BPF_RET | BPF_K) as u16;
    // SAFETY: BPF helpers construct plain instructions. The filter slice
    // stays live through the synchronous syscall.
    unsafe {
        let mut filter = vec![
            BPF_STMT(load, 4),
            BPF_JUMP(eq, ARCH, 1, 0),
            BPF_STMT(ret, SECCOMP_RET_KILL_PROCESS),
            BPF_STMT(load, 0),
        ];
        for syscall in allowed {
            filter.push(BPF_JUMP(eq, syscall as u32, 0, 1));
            filter.push(BPF_STMT(ret, SECCOMP_RET_ALLOW));
        }
        filter.push(BPF_STMT(ret, SECCOMP_RET_ERRNO | EPERM as u32));
        let code = sock_fprog {
            len: filter.len() as u16,
            filter: filter.as_mut_ptr(),
        };
        prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &code, 0, 0) == 0
    }
}
