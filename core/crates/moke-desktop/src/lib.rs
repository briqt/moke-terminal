// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop-only orchestration built on top of `moke-kernel`.

#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
pub use shell::ShellOptions;

#[cfg(windows)]
pub mod windows;
#[cfg(windows)]
pub use moke_domain::local_shell;

#[cfg(windows)]
pub mod remote;
