// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! A program on this machine behind a terminal device. This crate holds the
//! system calls and nothing else: no screen, no session, no wording.
//!
//! [`spawn`] starts the program and hands out three independent parts. One
//! task reads [`Output`], one writes [`Input`], and [`Control`] resizes,
//! reports the exit and closes the device. None of them blocks a runtime
//! worker.
#![cfg(any(windows, target_os = "linux", target_os = "macos"))]

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::Inner;
#[cfg(unix)]
pub use unix::{
    Account, Foreground, Input, Output, Process, account, account_record, raise_file_limit, spawn,
    spawn_login,
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Inner;
#[cfg(windows)]
pub use windows::{Child, Input, Output, ProcessTree, argument_text, spawn, spawn_raw, user_environment};

use std::{ffi::OsString, io, path::PathBuf, sync::Arc};

/// What to run. Only `program` is required.
#[derive(Clone, Debug, Default)]
pub struct Program {
    /// Full path of the executable.
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// `None` starts where this process runs.
    pub directory: Option<PathBuf>,
    /// Supply the complete environment, without modifying the parent.
    #[cfg(unix)]
    pub clear_environment: bool,
    /// Added to the user environment, or replacing it by name.
    pub environment: Vec<(OsString, OsString)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

/// Shared by whoever closes or resizes the program. Dropping the last one
/// closes the terminal device.
#[derive(Clone)]
pub struct Control(Arc<Inner>);

impl Control {
    /// The initial program's ID. It can be reused after exit.
    pub fn process_id(&self) -> u32 {
        self.0.process_id
    }

    pub async fn resize(&self, size: Size) -> io::Result<()> {
        self.0.resize(size).await
    }
    /// The exit status of the program itself, whatever it started.
    pub async fn exited(&self) -> u32 {
        self.0.exited().await
    }
    /// Releases the pseudo console once the program has exited. What it still
    /// holds arrives at [`Output`], which then ends. Returns at once.
    pub fn finish(&self) {
        self.0.close(false);
    }
    /// Requests hangup on the device worker. Returns at once.
    pub fn close(&self) {
        self.0.close(true);
    }
}
