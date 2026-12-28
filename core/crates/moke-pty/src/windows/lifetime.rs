// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! The bundled console is a direct child. Tie only that process to the
//! application lifetime. A shell can launch independent services.
use super::*;
use std::{os::windows::ffi::OsStringExt, path::PathBuf};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, GetLastError},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE, QueryFullProcessImageNameW,
        },
    },
};

/// A single non-inheritable handle, kept open until process exit. Dropping
/// the last console must not cut off a host still finishing its close.
fn job() -> io::Result<HANDLE> {
    static JOB: OnceLock<OwnedHandle> = OnceLock::new();
    if let Some(job) = JOB.get() {
        return Ok(job.as_raw_handle());
    }
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    // SAFETY: The job is unnamed, with no inherited handle. The limits
    // structure has the size requested by this information class.
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&info).cast(),
            size_of_val(&info) as _,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(JOB.get_or_init(|| handle).as_raw_handle())
    }
}

/// HPCON is opaque. Serialize console creation and identify the one new
/// direct child by its full image path before starting any shell.
pub(super) struct Starting {
    _guard: std::sync::MutexGuard<'static, ()>,
    before: Vec<u32>,
}

impl Starting {
    pub(super) fn new() -> io::Result<Self> {
        static START: Mutex<()> = Mutex::new(());
        let guard = START.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Self {
            _guard: guard,
            before: children(std::process::id())?,
        })
    }

    pub(super) fn attach(self) -> io::Result<()> {
        let parent = std::process::id();
        let path = std::env::current_exe()?
            .with_file_name("conpty")
            .join("OpenConsole.exe")
            .canonicalize()?;
        let mut candidates = children(parent)?
            .into_iter()
            .filter(|id| !self.before.contains(id))
            .filter_map(|pid| {
                let child = process(pid).ok()?;
                (image(&child).ok()? == path).then_some((pid, child))
            });
        let Some((pid, host)) = candidates.next() else {
            return Err(io::ErrorKind::NotFound.into());
        };
        // A PID could have been recycled before OpenProcess. Check again
        // with the handle held. Never choose between ambiguous candidates.
        if candidates.next().is_some() || !children(parent)?.contains(&pid) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: Both handles stay open through assignment. The shell is
        // created by this application, outside the console's private job.
        if unsafe { AssignProcessToJobObject(job()?, host.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn children(parent: u32) -> io::Result<Vec<u32>> {
    // SAFETY: The snapshot remains open for the entire iteration.
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let _snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as _,
            ..Default::default()
        };
        let mut found = vec![];
        let mut more = Process32FirstW(raw, &mut entry);
        while more != 0 {
            if entry.th32ParentProcessID == parent {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(raw, &mut entry);
        }
        if GetLastError() != ERROR_NO_MORE_FILES {
            return Err(io::Error::last_os_error());
        }
        Ok(found)
    }
}

fn process(pid: u32) -> io::Result<OwnedHandle> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION
        | PROCESS_SYNCHRONIZE
        | PROCESS_SET_QUOTA
        | PROCESS_TERMINATE;
    // SAFETY: A successful open returns a new, non-inheritable handle.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn image(process: &OwnedHandle) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let mut n = buffer.len() as u32;
    // SAFETY: n describes the full buffer in wide characters.
    if unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut n)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    PathBuf::from(std::ffi::OsString::from_wide(&buffer[..n as usize])).canonicalize()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            JobObjects::IsProcessInJob,
            Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject},
        },
    };

    #[test]
    fn abrupt_exit_releases_only_the_console_hosts() {
        const MARK: &str = "MOKE_TEST_CONSOLE_OWNER";
        if Host::current().flags == 0 {
            // The system implementation manages its own host.
            return;
        }
        let executable = std::env::current_exe().unwrap();
        let parent = std::env::var(MARK).ok();
        let name = format!(
            "Local\\moke-test-console-{}",
            parent
                .clone()
                .unwrap_or_else(|| std::process::id().to_string())
        );
        // SAFETY: The event name is terminated and the resulting handle is owned.
        let event = unsafe { CreateEventW(null(), 1, 0, wide(OsStr::new(&name)).as_ptr()) };
        assert!(!event.is_null());
        let _event = unsafe { OwnedHandle::from_raw_handle(event) };
        if parent.is_some() {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let _entered = runtime.enter();
            let shell = Program {
                program: super::super::tests::system("cmd.exe"),
                args: ["/d", "/q"].map(Into::into).into(),
                ..Default::default()
            };
            let first = spawn(&shell, super::super::tests::SIZE).unwrap();
            let second = spawn(&shell, super::super::tests::SIZE).unwrap();
            for pid in children(std::process::id()).unwrap() {
                let child = process(pid).unwrap();
                let mut member = 0;
                // SAFETY: Both handles remain open. The job must own neither
                // shell, so independent children of the shell also stay out.
                assert_ne!(
                    unsafe { IsProcessInJob(child.as_raw_handle(), job().unwrap(), &mut member) },
                    0
                );
                let shell = [first.0.process_id(), second.0.process_id()].contains(&pid);
                assert_eq!(member != 0, !shell);
            }
            // SAFETY: Signal that both consoles are live. The parent terminates
            // this process without running destructors.
            assert_ne!(unsafe { SetEvent(event) }, 0);
            let _ = runtime.block_on(async {
                tokio::time::timeout(std::time::Duration::from_secs(30), first.0.exited()).await
            });
            std::process::exit(1);
        }
        let mut owner = Command::new(&executable)
            .args([
                "--exact",
                "windows::lifetime::tests::abrupt_exit_releases_only_the_console_hosts",
                "--nocapture",
            ])
            .env(MARK, std::process::id().to_string())
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let mut consoles = vec![];
        let path = executable
            .parent()
            .unwrap()
            .join("conpty/OpenConsole.exe")
            .canonicalize()
            .unwrap();
        // SAFETY: The synchronization event remains live throughout the wait.
        let signals = [event, owner.as_raw_handle()];
        let ready = unsafe { WaitForMultipleObjects(2, signals.as_ptr(), 0, 15000) };
        if ready == WAIT_OBJECT_0 {
            for pid in children(owner.id()).unwrap() {
                let child = process(pid).unwrap();
                if image(&child).unwrap() == path {
                    consoles.push(child);
                }
            }
        }
        if owner.try_wait().unwrap().is_none() {
            owner.kill().unwrap();
            // SAFETY: owner holds the process handle throughout the wait.
            assert_eq!(
                unsafe { WaitForSingleObject(owner.as_raw_handle(), 5000) },
                WAIT_OBJECT_0
            );
        }
        assert_eq!(ready, WAIT_OBJECT_0);
        assert_eq!(consoles.len(), 2);
        for console in consoles {
            // SAFETY: This handle is from the isolated child above.
            let status = unsafe { WaitForSingleObject(console.as_raw_handle(), 10000) };
            assert_ne!(status, WAIT_TIMEOUT, "a console survived its owner");
            assert_eq!(status, WAIT_OBJECT_0);
        }
    }
}
