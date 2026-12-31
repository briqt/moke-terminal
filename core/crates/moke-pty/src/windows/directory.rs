// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Best effort for our console owner and its verified child chain. There is
//! no supported query for the logical directory of a PowerShell runspace.
use super::*;
use windows_sys::Win32::System::Threading::{
    IsWow64Process, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: HANDLE,
        class: u32,
        output: *mut c_void,
        len: u32,
        used: *mut u32,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn ReadProcessMemory(
        process: HANDLE,
        src: *const c_void,
        dst: *mut c_void,
        n: usize,
        used: *mut usize,
    ) -> i32;
}

struct Process(OwnedHandle);
impl Process {
    fn open(id: u32) -> Option<Self> {
        // SAFETY: the returned handle is owned exactly once.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, id) };
        if raw.is_null() {
            return None;
        }
        Some(Self(unsafe { OwnedHandle::from_raw_handle(raw) }))
    }
    fn basic(&self) -> Option<[usize; 6]> {
        let mut info = [0usize; 6];
        let mut used = 0;
        // SAFETY: ProcessBasicInformation consists of six pointer-sized slots.
        let status = unsafe {
            NtQueryInformationProcess(
                self.0.as_raw_handle(),
                0,
                info.as_mut_ptr().cast(),
                size_of_val(&info) as _,
                &mut used,
            )
        };
        (status >= 0 && used as usize == size_of_val(&info)).then_some(info)
    }
    fn read(&self, address: usize, buf: &mut [u8]) -> Option<()> {
        let mut n = 0;
        // SAFETY: only the OS interprets the remote address. The destination
        // is our initialized, bounded slice. A partial result is unusable.
        let ok = unsafe {
            ReadProcessMemory(
                self.0.as_raw_handle(),
                address as _,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut n,
            )
        };
        (ok != 0 && n == buf.len()).then_some(())
    }
    #[cfg(target_pointer_width = "64")]
    fn parameter(&self, peb: usize, offset: usize) -> Option<String> {
        let mut wow = 0;
        // SAFETY: the handle stays live through the call and wow is writable.
        if unsafe { IsWow64Process(self.0.as_raw_handle(), &mut wow) } == 0 || wow != 0 {
            return None;
        }
        // Native 64-bit PEB.ProcessParameters and RTL_USER_PROCESS_PARAMETERS.CurrentDirectory.
        let mut address = [0; 8];
        self.read(peb.checked_add(0x20)?, &mut address)?;
        let field = usize::from_le_bytes(address).checked_add(offset)?;
        let mut descriptor = [0; 16];
        self.read(field, &mut descriptor)?;
        let len = u16::from_le_bytes(descriptor[0..2].try_into().ok()?);
        let cap = u16::from_le_bytes(descriptor[2..4].try_into().ok()?);
        if len == 0 || len > cap || len % 2 != 0 {
            return None;
        }
        let mut bytes = vec![0; len as usize];
        self.read(
            usize::from_le_bytes(descriptor[8..].try_into().ok()?),
            &mut bytes,
        )?;
        let mut check = [0; 16];
        self.read(field, &mut check)?;
        if descriptor != check {
            return None;
        }
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|a| u16::from_le_bytes([a[0], a[1]]))
            .collect::<Vec<_>>();
        let path = String::from_utf16(&units).ok()?;
        if path.chars().any(char::is_control) {
            return None;
        }
        Some(path)
    }
}
use std::path::PathBuf;
impl Control {
    /// Check only the interactive invocation used by the built-in shell
    /// launcher. Never expose the command line or treat a script as idle.
    pub fn interactive_bash_child(&self, child: u32) -> Option<bool> {
        #[cfg(target_pointer_width = "64")]
        {
            let process = Process::open(child)?;
            let info = process.basic()?;
            if info[5] != self.process_id() as usize {
                return None;
            }
            let line = process.parameter(info[1], 0x70)?;
            Some(interactive_bash(&line))
        }
        #[cfg(not(target_pointer_width = "64"))]
        None
    }

    /// Native current directory of the shell (empty chain), or one of its
    /// descendants. The shell handle and all intermediate handles stay live.
    pub fn directory(&self, children: &[u32]) -> Option<PathBuf> {
        let mut id = self.process_id();
        let mut process = Process::open(id)?;
        let mut info = process.basic()?;
        let mut parents = Vec::new();
        for &child in children {
            parents.push(process);
            process = Process::open(child)?;
            info = process.basic()?;
            if info[5] != id as usize {
                return None;
            }
            id = child;
        }
        #[cfg(target_pointer_width = "64")]
        return process.parameter(info[1], 0x38).map(PathBuf::from);
        #[cfg(not(target_pointer_width = "64"))]
        None
    }
}

fn interactive_bash(line: &str) -> bool {
    let line = line.trim_start();
    let Some(args) = (if let Some(quoted) = line.strip_prefix('"') {
        quoted.split_once('"').map(|(_, rest)| rest)
    } else {
        line.split_once(char::is_whitespace).map(|(_, rest)| rest)
    }) else {
        return false;
    };
    matches!(
        args.split_ascii_whitespace().collect::<Vec<_>>().as_slice(),
        ["--login", "-i"] | ["-l", "-i"] | ["-li"] | ["-il"] | ["--noprofile", "--norc", "-i"]
    )
}

#[test]
fn fixed_bash_launcher_never_accepts_script_arguments() {
    assert!(interactive_bash(
        r#""C:\Program Files\Git\usr\bin\bash.exe" --login -i"#
    ));
    assert!(!interactive_bash("bash --login -i task.sh"));
    assert!(!interactive_bash("bash -c read"));
    assert!(!interactive_bash("bash task.sh"));
}
