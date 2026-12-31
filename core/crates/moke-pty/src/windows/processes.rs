// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One snapshot for the shell and any intermediate launcher. Keep handles
//! until the caller has finished inspecting the selected process chain.
use super::*;
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, FILETIME, GetLastError, WAIT_TIMEOUT},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            WaitForSingleObject,
        },
    },
};

#[derive(Debug)]
pub struct Child {
    pub pid: u32,
    pub name: String,
}

pub(super) struct Snapshot(OwnedHandle);

impl Snapshot {
    pub(super) fn new() -> io::Result<Self> {
        // SAFETY: A successful snapshot transfers one handle to us.
        unsafe {
            let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if raw == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(OwnedHandle::from_raw_handle(raw)))
        }
    }

    pub(super) fn children(&self, parent: u32) -> io::Result<(String, Vec<Child>)> {
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as _,
            ..Default::default()
        };
        let raw = self.0.as_raw_handle();
        let mut root = None;
        let mut direct = Vec::new();
        // SAFETY: The snapshot and entry stay live throughout iteration.
        unsafe {
            let mut more = Process32FirstW(raw, &mut entry);
            while more != 0 {
                if entry.th32ProcessID == parent || entry.th32ParentProcessID == parent {
                    let file = entry
                        .szExeFile
                        .split(|c| *c == 0)
                        .next()
                        .unwrap_or_default();
                    let mut name = String::from_utf16_lossy(file);
                    if name
                        .get(name.len().saturating_sub(4)..)
                        .is_some_and(|s| s.eq_ignore_ascii_case(".exe"))
                    {
                        name.truncate(name.len() - 4);
                    }
                    if entry.th32ProcessID == parent {
                        root = Some(name);
                    } else {
                        direct.push(Child {
                            pid: entry.th32ProcessID,
                            name,
                        });
                    }
                }
                more = Process32NextW(raw, &mut entry);
            }
            if GetLastError() != ERROR_NO_MORE_FILES {
                return Err(io::Error::last_os_error());
            }
        }
        let root = root
            .filter(|name| !name.is_empty())
            .ok_or(io::ErrorKind::NotFound)?;
        Ok((root, direct))
    }
}

fn created(handle: &OwnedHandle) -> io::Result<u64> {
    let mut start = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: The process is held and each output has its own storage.
    if unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut start,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime))
}

fn alive(handle: &OwnedHandle) -> bool {
    // SAFETY: A zero timeout queries the held process without blocking.
    unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_TIMEOUT }
}

fn open_process(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: No inheritance; a successful open creates an owned handle.
    let raw = unsafe { OpenProcess(access, 0, pid) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

fn candidate(pid: u32) -> io::Result<(u64, OwnedHandle)> {
    let handle = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    Ok((created(&handle)?, handle))
}

pub struct ProcessTree<'a> {
    control: &'a Control,
    snapshot: Snapshot,
    held: Vec<(u32, OwnedHandle)>,
}

impl Control {
    pub fn process_tree(&self) -> io::Result<ProcessTree<'_>> {
        Ok(ProcessTree {
            control: self,
            snapshot: Snapshot::new()?,
            held: Vec::new(),
        })
    }
}

impl ProcessTree<'_> {
    pub fn children(&mut self, parent: u32) -> io::Result<(String, Vec<Child>)> {
        let wait;
        let (process, lifetime) = if parent == self.control.process_id() {
            // SAFETY: The control owns the wait registration, which keeps
            // the original process handle alive even after the shell exits.
            let shell = unsafe { &(*self.control.0._exit.context).process };
            (shell, shell)
        } else {
            let (_, process) = self
                .held
                .iter()
                .find(|(id, _)| *id == parent)
                .ok_or(io::ErrorKind::NotFound)?;
            // The query handle keeps this ID reserved. Only an intermediate
            // launcher needs a separate handle for the liveness check.
            wait = open_process(parent, PROCESS_SYNCHRONIZE)?;
            (process, &wait)
        };
        let (root, direct) = self.snapshot.children(parent)?;
        let rows = verified(direct, created(process)?, candidate, || alive(lifetime))?;
        let mut children = Vec::with_capacity(rows.len());
        for (child, handle) in rows {
            self.held.push((child.pid, handle));
            children.push(child);
        }
        Ok((root, children))
    }
}
// A snapshot can still name a previous owner of the parent's ID. A
// failed query is not evidence of an idle shell.
fn verified<T>(
    direct: Vec<Child>,
    parent_created: u64,
    mut open: impl FnMut(u32) -> io::Result<(u64, T)>,
    parent_alive: impl FnOnce() -> bool,
) -> io::Result<Vec<(Child, T)>> {
    let mut current = Vec::new();
    for child in direct {
        let (created, handle) = open(child.pid)?;
        if created >= parent_created {
            current.push((child, handle));
        }
    }
    if !parent_alive() {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn child(pid: u32) -> Child {
        Child {
            pid,
            name: format!("task{pid}"),
        }
    }

    #[test]
    fn an_orphan_does_not_hide_a_real_child() {
        let rows = verified(
            vec![child(1), child(2)],
            10,
            |pid| Ok((if pid == 1 { 9 } else { 11 }, ())),
            || true,
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0.pid, 2);
    }

    #[test]
    fn equal_creation_times_are_valid() {
        let rows = verified(vec![child(1)], 10, |_| Ok((10, ())), || true).unwrap();
        assert_eq!(rows[0].0.name, "task1");
    }

    #[test]
    fn an_inaccessible_or_vanished_process_is_not_an_empty_list() {
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::NotFound] {
            let rows = verified::<()>(vec![child(1)], 10, |_| Err(kind.into()), || true);
            assert_eq!(rows.unwrap_err().kind(), kind);
        }
    }

    #[test]
    fn the_original_parent_must_still_be_alive() {
        // Even a newer child may belong to the next owner of the same ID.
        assert!(verified(vec![child(1)], 10, |_| Ok((12, ())), || false).is_err());
        assert!(verified(Vec::new(), 10, |_| Ok((12, ())), || false).is_err());
    }
}
