// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Blocking Windows operations. Run on a worker, never the window thread.
mod batch;
pub(crate) mod config;
pub mod crash;
mod discover;
mod registry;
pub mod shell;
mod version;
pub use discover::{Probe, probe, resolve_program};

use crate::{
    ShellOptions,
    local_shell::{Platform, Shell, ShellId, Start},
};
use moke_kernel::session::{Connector, Membership};
use moke_pty::Program;
use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    time::Duration,
};
use windows_sys::{
    Win32::{
        Security::TOKEN_QUERY,
        System::{
            Com::CoTaskMemFree,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
        UI::Shell::{GetUserProfileDirectoryW, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
    },
    core::GUID,
};

pub(crate) fn window_bounds(v: &serde_json::Value) -> bool {
    v.is_null()
        || (["x", "y", "width", "height"]
            .iter()
            .all(|k| v[*k].as_i64().is_some_and(|n| i32::try_from(n).is_ok()))
            && v["maximized"].is_boolean()
            && v["width"].as_i64() > Some(0)
            && v["height"].as_i64() > Some(0))
}

/// Text service edits can contain uncommitted credentials.
pub type Composition = zeroize::Zeroizing<Vec<u16>>;

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn folder(id: &GUID) -> io::Result<PathBuf> {
    let mut ptr = null_mut();
    // SAFETY: the system allocates a terminated string for the current user.
    unsafe {
        let hr = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut ptr);
        let result = if hr < 0 || ptr.is_null() {
            Err(io::Error::from_raw_os_error(hr))
        } else {
            let mut len = 0;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            Ok(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(ptr, len),
            )))
        };
        CoTaskMemFree(ptr.cast());
        result
    }
}

fn token() -> io::Result<OwnedHandle> {
    let mut handle = null_mut();
    // SAFETY: a successful open returns an owned process token.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(handle))
    }
}

pub fn profile() -> io::Result<PathBuf> {
    let token = token()?;
    let mut n = 0;
    // SAFETY: query the size in UTF-16 units including the terminator, then
    // ask for the directory registered to this user, independent of the host.
    unsafe {
        GetUserProfileDirectoryW(token.as_raw_handle(), null_mut(), &mut n);
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut path = vec![0; n as usize];
        if GetUserProfileDirectoryW(token.as_raw_handle(), path.as_mut_ptr(), &mut n) == 0 {
            return Err(io::Error::last_os_error());
        }
        let end = path
            .iter()
            .position(|u| *u == 0)
            .ok_or(io::ErrorKind::InvalidData)?;
        Ok(OsString::from_wide(&path[..end]).into())
    }
}

/// A stalled share must not block startup or exhaust the runtime's worker pool.
fn directory_exists(path: &Path) -> bool {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let Ok(slot) = SLOTS.try_acquire() else {
        return false;
    };
    let (send, recv) = std::sync::mpsc::channel();
    let path = path.to_owned();
    std::thread::Builder::new()
        .spawn(move || {
            let _slot = slot;
            let _ = send.send(path.is_dir());
        })
        .is_ok()
        && recv.recv_timeout(Duration::from_secs(1)).unwrap_or(false)
}

/// Text for the custom profile editor. Includes the default WSL home and
/// the interpreter switches used by built-in batch launchers.
pub fn argument_text(shell: &Shell) -> String {
    shell
        .raw_arguments
        .clone()
        .unwrap_or_else(|| moke_pty::argument_text(&shell.windows_args(None, false)))
}

/// Prepared once per open.
pub struct Launch {
    pub directory_token: Option<String>,
    pub options: ShellOptions,
    pub raw: OsString,
}
impl Launch {
    /// A process-local diagnostic slot keeps the platform error code separate
    /// from the portable connection failure and the terminal's displayed text.
    pub fn link_diagnosed(
        self,
        diagnostic: std::sync::Arc<std::sync::OnceLock<i32>>,
    ) -> (Membership, Connector) {
        self.options.link_diagnosed(self.raw, diagnostic)
    }
    pub fn link(self) -> (Membership, Connector) {
        self.options.link_raw(self.raw)
    }
}

pub fn prepare(
    shell: &Shell,
    start: Start<'_>,
    clean: bool,
    version: String,
    display_name: String,
) -> io::Result<Launch> {
    let program = shell.program.clone().ok_or(io::ErrorKind::NotFound)?;
    // The menu may have been cached before an installation was replaced.
    if shell.id == ShellId::Msys2 {
        config::check_launcher(Path::new(discover::MSYS), discover::MSYS_SCRIPT)?;
    }
    let batch = matches!(shell.id, ShellId::Manual(_))
        && program
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    let cmd = batch
        || program
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("cmd.exe"));
    let checked = shell
        .directory_candidate(Platform::Windows, start)
        .filter(|path| !cmd || !path.starts_with(r"\\"))
        .filter(|path| directory_exists(Path::new(path)));
    let args = shell
        .windows_args(checked.as_deref(), clean)
        .into_iter()
        .map(Into::into)
        .collect();
    let directory = if matches!(shell.id, ShellId::Wsl { .. }) {
        None
    } else {
        checked.map(PathBuf::from)
    };
    let mut environment = Vec::new();
    if matches!(shell.id, ShellId::GitBash | ShellId::Cygwin) {
        // Login startup files otherwise change back to the home directory.
        environment.push(("CHERE_INVOKING".into(), "1".into()));
    }
    let directory_token = if !clean
        && matches!(
            shell.id,
            ShellId::PowerShell
                | ShellId::WindowsPowerShell
                | ShellId::Preview
                | ShellId::OtherPowerShell(_)
        ) {
        use windows_sys::Win32::Security::Cryptography::{
            BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
        };
        let mut bytes = [0u8; 16];
        // SAFETY: the system RNG writes exactly the supplied buffer.
        if unsafe {
            BCryptGenRandom(
                null_mut(),
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } < 0
        {
            return Err(io::Error::other("Cannot initialize directory reports"));
        }
        let token = format!("{:032x}", u128::from_le_bytes(bytes));
        environment.push((
            crate::local_shell::DIRECTORY_TOKEN.into(),
            OsString::from(&token),
        ));
        Some(token)
    } else {
        None
    };
    let mut program = Program {
        program,
        args,
        directory: Some(match directory {
            Some(d) => d,
            None => profile()?,
        }),
        environment,
    };
    let text = shell.raw_arguments.as_deref().unwrap_or_default();
    let raw = if batch {
        batch::wrap(&mut program, text)?
    } else {
        text.into()
    };
    Ok(Launch {
        directory_token,
        options: ShellOptions {
            program,
            version,
            name: display_name,
        },
        raw,
    })
}

pub mod storage;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_shell::{Preferences, merge};
    #[test]
    fn custom_editor_gets_launch_text_and_the_ui_supplies_the_label() {
        let id = ShellId::distribution("Test D".into(), "A".into(), 1).unwrap();
        let catalog = merge(
            &mut Preferences::default(),
            [
                (ShellId::GitBash, "bash.exe".into()),
                (id.clone(), "wsl.exe".into()),
                (ShellId::Msys2, "cmd.exe".into()),
            ],
            |_| None,
        );
        let git = catalog.available(&ShellId::GitBash).unwrap();
        assert_eq!(argument_text(git), "--login -i");
        assert_eq!(
            argument_text(catalog.available(&id).unwrap()),
            r#"-d "Test D" --cd ~"#
        );
        assert!(argument_text(catalog.available(&ShellId::Msys2).unwrap()).ends_with("-ucrt64"));
        let launch = prepare(git, Start::Window, true, "v".into(), "localized".into()).unwrap();
        assert_eq!(launch.options.name, "localized");
        assert_eq!(launch.options.program.args, ["--noprofile", "--norc", "-i"]);
    }

    #[test]
    fn directory_arguments_survive_resolution_and_missing_paths_use_the_profile() {
        let catalog = merge(
            &mut Preferences::default(),
            [(ShellId::Cmd, "cmd.exe".into())],
            |_| None,
        );
        let shell = &catalog.shells[0];
        let requested = std::env::temp_dir().join(format!("moke-目录 {}", std::process::id()));
        std::fs::create_dir(&requested).unwrap();
        let open = |path: &Path| {
            prepare(
                shell,
                Start::External(path.to_str().unwrap()),
                false,
                String::new(),
                "test".into(),
            )
            .unwrap()
            .options
            .program
            .directory
            .unwrap()
        };
        assert_eq!(open(&requested), requested);
        let root = requested.ancestors().last().unwrap();
        assert_eq!(open(root), root);
        std::fs::remove_dir(&requested).unwrap();
        assert_eq!(open(&requested), profile().unwrap());
    }
}
