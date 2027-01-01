// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::sync::Arc;
use windows_sys::Win32::System::{IO::*, Threading::*};

fn event() -> Result<OwnedHandle> {
    // SAFETY: unnamed, non-inheritable manual-reset event, initially clear.
    unsafe {
        let handle = CreateEventW(null(), 1, 0, null());
        if handle.is_null() {
            return Err(last());
        }
        Ok(OwnedHandle::from_raw_handle(handle))
    }
}

pub(super) struct Watch {
    file: File,
    ready: OwnedHandle,
    pending: Box<OVERLAPPED>,
    buffer: Box<[u32; 1024]>,
    armed: bool,
}

impl Watch {
    pub(super) fn arm(dir: &Directory, work: &Work) -> Result<Self> {
        let file =
            open(&dir.path, FILE_LIST_DIRECTORY, SHARE, FILE_FLAG_OVERLAPPED).map_err(changed)?;
        work.check()?;
        if handles::directory(&file)? != dir.id {
            return Err(Error::Changed);
        }
        // A pending directory read can prevent dismount even when the
        // handle shares deletion. Use manual refresh on removable volumes.
        if !fixed(&file) {
            return Err(Error::Unsupported);
        }
        let ready = event()?;
        let mut watch = Self {
            file,
            ready,
            pending: Box::default(),
            buffer: Box::new([0; 1024]),
            armed: false,
        };
        watch.pending.hEvent = watch.ready.as_raw_handle();
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_SECURITY;
        work.check()?;
        // SAFETY: the OVERLAPPED and the aligned buffer have stable addresses.
        // Drop cancels and drains the request before releasing either one.
        let ok = unsafe {
            ReadDirectoryChangesW(
                watch.file.as_raw_handle(),
                watch.buffer.as_mut_ptr().cast(),
                size_of_val(&*watch.buffer) as u32,
                0,
                filter,
                null_mut(),
                &raw mut *watch.pending,
                None,
            )
        };
        if ok == 0 {
            let error = last();
            return Err(if matches!(error, Error::Invalid | Error::Unsupported) {
                Error::Unsupported
            } else {
                error
            });
        }
        watch.armed = true;
        Ok(watch)
    }

    pub(super) fn wait(self, work: &Work) -> Result<()> {
        let cancel = Arc::new(event()?);
        let signal = cancel.clone();
        work.on_cancel(move || {
            // SAFETY: signal retains an independent reference to the event.
            unsafe {
                SetEvent(signal.as_raw_handle());
            }
        })?;
        let handles = [cancel.as_raw_handle(), self.ready.as_raw_handle()];
        // SAFETY: both event owners are retained until the wait returns.
        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } {
            WAIT_OBJECT_0 => Err(Error::Cancelled),
            1 => {
                // A signalled event also covers a failed asynchronous read.
                // Overflow requires a fresh listing, just like a normal change.
                let ok = unsafe {
                    GetOverlappedResult(
                        self.file.as_raw_handle(),
                        &raw const *self.pending,
                        &mut 0,
                        0,
                    )
                };
                if ok == 0 {
                    let error = unsafe { GetLastError() };
                    if error != ERROR_NOTIFY_ENUM_DIR {
                        return Err(code(error));
                    }
                }
                Ok(())
            }
            _ => Err(last()),
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        // Cancellation is asynchronous. The kernel can still write the
        // OVERLAPPED even if the caller has already left the file panel.
        unsafe {
            let handle = self.file.as_raw_handle();
            let pending = &raw const *self.pending;
            CancelIoEx(handle, pending);
            GetOverlappedResult(handle, pending, &mut 0, 1);
        }
    }
}

// STORAGE_HOTPLUG_INFO is four bytes of size followed by four BOOLEANs.
fn fixed(file: &File) -> bool {
    #[cfg(test)]
    if tests::at("removable").is_err() {
        return false;
    }
    if metadata::remote(file) {
        return true;
    }
    let Ok(mut path) = handles::final_path(file, VOLUME_NAME_GUID) else {
        return false;
    };
    let prefix: Vec<_> = r"\\?\Volume{".encode_utf16().collect();
    if !path.starts_with(&prefix) {
        return false;
    }
    let Some(end) = path.iter().position(|&u| u == b'}' as u16) else {
        return false;
    };
    path.truncate(end + 1);
    path.push(0);
    // SAFETY: the terminated volume GUID came from the opened directory.
    // Request no data or write access, and close the query handle at once.
    unsafe {
        let h = CreateFileW(
            path.as_ptr(),
            0,
            SHARE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let volume = OwnedHandle::from_raw_handle(h);
        let mut info = [8u32, 0];
        let mut returned = 0;
        const IOCTL_STORAGE_GET_HOTPLUG_INFO: u32 = 0x002d0c14;
        DeviceIoControl(
            volume.as_raw_handle(),
            IOCTL_STORAGE_GET_HOTPLUG_INFO,
            null(),
            0,
            info.as_mut_ptr().cast(),
            size_of_val(&info) as u32,
            &mut returned,
            null_mut(),
        ) != 0
            && returned >= 8
            && info[1] & 0x00ff_ffff == 0
    }
}
