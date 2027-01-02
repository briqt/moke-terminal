// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! Run discovery and launch preparation off the UI thread.
pub mod crash;
pub(crate) mod directory;
pub(crate) mod discover;
pub(crate) mod file_copy;
#[cfg(target_os = "linux")]
pub mod image_worker;
mod images;
mod login_path;
pub mod preferences;
pub mod storage;
mod window_file;
pub use discover::discover;

use crate::local_shell::{self, Shell, ShellId, Start};
use moke_kernel::session::{Connector, Failure, Membership, Origin};
pub use moke_pty::{Foreground, Process};
use moke_pty::{Program, Size};
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};
use tokio::sync::oneshot;

pub struct Launch {
    pub name: String,
    pub shell: String,
    program: Program,
    login: bool,
}

pub type Started = oneshot::Receiver<io::Result<Process>>;

fn clean_options(id: &ShellId) -> Option<&'static [&'static str]> {
    if !matches!(id, ShellId::Unix(_)) {
        return None;
    }
    match id.intrinsic_name()? {
        "zsh" => Some(&["-f"]),
        "bash" => Some(&["--noprofile", "--norc"]),
        "fish" => Some(&["--no-config"]),
        "pwsh" => Some(&["-NoProfile"]),
        _ => None,
    }
}

impl Launch {
    pub(crate) fn ssh(
        client: discover::Ssh,
        args: Vec<OsString>,
        home: PathBuf,
        version: &str,
        chinese: bool,
    ) -> crate::remote::Result<Self> {
        let discover::Ssh { program, login } = client;
        let Some(login) = login else {
            let mut launch = Self::isolated(&home, &home, &program, args, version)
                .map_err(|_| "launch.start")?;
            // ssh uses SHELL for its own proxy commands. It must never call itself.
            if let Some((_, shell)) = launch
                .program
                .environment
                .iter_mut()
                .find(|(k, _)| k == "SHELL")
            {
                *shell = "/bin/sh".into();
            }
            launch.login = false;
            return Ok(launch);
        };
        let mut launch = Self::prepare(
            "ssh".into(),
            String::new(),
            Program {
                program,
                args,
                directory: Some(home),
                ..Program::default()
            },
            &login.shell,
            version,
            if chinese { "zh" } else { "en" },
            false,
        );
        login.apply(&mut launch.program.environment);
        Ok(launch)
    }

    /// Probe the account every time the automatic profile opens.
    pub fn automatic(version: &str, locale: &str) -> io::Result<Self> {
        let account = discover::profile()?;
        let shell = account.shell.clone();
        let name = shell
            .file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .to_string_lossy()
            .into_owned();
        let id = crate::preferences::identity(&ShellId::Unix(
            account.shell.to_string_lossy().into_owned(),
        ));
        let program = Program {
            program: shell,
            directory: Some(account.home),
            ..Program::default()
        };
        Ok(Self::prepare(
            name,
            id,
            program,
            &account.shell,
            version,
            locale,
            cfg!(target_os = "macos"),
        ))
    }

    pub fn selected(
        shell: &Shell,
        start: Start<'_>,
        clean: bool,
        version: &str,
        locale: &str,
    ) -> io::Result<Self> {
        let account = discover::profile()?;
        let program = shell.program.clone().ok_or(io::ErrorKind::NotFound)?;
        let name = shell
            .name
            .clone()
            .or_else(|| shell.id.intrinsic_name().map(str::to_owned))
            .ok_or(io::ErrorKind::InvalidInput)?;
        let args = match &shell.id {
            ShellId::Manual(_) => {
                local_shell::unix_arguments(shell.raw_arguments.as_deref().unwrap_or_default())
                    .ok_or(io::ErrorKind::InvalidInput)?
                    .into_iter()
                    .map(Into::into)
                    .collect()
            }
            ShellId::Unix(_) if clean => clean_options(&shell.id)
                .ok_or(io::ErrorKind::Unsupported)?
                .iter()
                .map(OsString::from)
                .collect(),
            ShellId::Unix(_) => vec![],
            _ => return Err(io::ErrorKind::Unsupported.into()),
        };
        let directory = shell
            .directory_candidate(local_shell::Platform::Unix, start)
            .map(PathBuf::from)
            .filter(|p| discover::directory_exists(p))
            .unwrap_or(account.home);
        let login = cfg!(target_os = "macos") && matches!(shell.id, ShellId::Unix(_));
        let program = Program {
            program,
            args,
            directory: Some(directory),
            ..Program::default()
        };
        Ok(Self::prepare(
            name,
            crate::preferences::identity(&shell.id),
            program,
            &account.shell,
            version,
            locale,
            login,
        ))
    }

    fn prepare(
        name: String,
        shell_id: String,
        mut program: Program,
        shell: &Path,
        version: &str,
        locale: &str,
        login: bool,
    ) -> Self {
        let locale = discover::locale(locale);
        let environment = local_shell::unix_environment(
            std::env::vars_os(),
            shell,
            program.directory.as_deref().unwrap(),
            version,
            locale.as_deref(),
        );
        program.clear_environment = true;
        program.environment = environment.into_iter().collect();
        Self {
            name,
            shell: shell_id,
            program,
            login,
        }
    }

    /// Explicit, isolated login. The caller supplies the executable and its
    /// no-profile switches. Neither discovery nor the parent environment runs.
    pub fn isolated(
        home: &Path,
        directory: &Path,
        program: &Path,
        args: Vec<OsString>,
        version: &str,
    ) -> io::Result<Self> {
        if !home.is_absolute() || !directory.is_absolute() || !program.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let name = program
            .file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .to_string_lossy()
            .into_owned();
        let env = [
            ("HOME".into(), home.into()),
            ("ZDOTDIR".into(), home.into()),
            ("XDG_CONFIG_HOME".into(), home.into()),
            ("HISTFILE".into(), "/dev/null".into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
            (
                "LANG".into(),
                if cfg!(target_os = "macos") {
                    "en_US.UTF-8"
                } else {
                    "C.UTF-8"
                }
                .into(),
            ),
        ];
        let environment = local_shell::unix_environment(env, program, directory, version, None);
        Ok(Self {
            name,
            shell: crate::preferences::identity(&ShellId::Unix(
                program.to_string_lossy().into_owned(),
            )),
            login: true,
            program: Program {
                program: program.into(),
                args,
                directory: Some(directory.into()),
                clear_environment: true,
                environment: environment.into_iter().collect(),
            },
        })
    }

    pub fn link(self) -> (Membership, Connector) {
        let (membership, connector, _) = self.link_observed();
        (membership, connector)
    }

    /// A dropped receipt means the connector was never started. A failed
    /// spawn reports the OS error. On success await Process::reaped after close.
    pub fn link_observed(self) -> (Membership, Connector, Started) {
        let (notify, started) = oneshot::channel();
        let connector: Connector = Box::new(move |opening| {
            Box::pin(async move {
                let initial = *opening.size.borrow();
                let size = Size {
                    cols: initial.cols,
                    rows: initial.rows,
                };
                let parts = tokio::task::spawn_blocking(move || {
                    let spawn = if self.login {
                        moke_pty::spawn_login
                    } else {
                        moke_pty::spawn
                    };
                    let result = spawn(&self.program, size);
                    let _ = notify.send(
                        result
                            .as_ref()
                            .map(|(control, _, _)| control.process())
                            .map_err(|e| {
                                e.raw_os_error()
                                    .map(io::Error::from_raw_os_error)
                                    .unwrap_or_else(|| e.kind().into())
                            }),
                    );
                    result
                })
                .await
                .map_err(|_| failed(io::ErrorKind::Interrupted.into()))?
                .map_err(failed)?;
                Ok(crate::device::live(
                    parts.0,
                    parts.1,
                    parts.2,
                    self.name,
                    Origin::Remote,
                ))
            })
        });
        (Membership::Absent, connector, started)
    }
}

fn failed(error: io::Error) -> Failure {
    let key = match error.kind() {
        io::ErrorKind::NotFound => "ShellMissing",
        io::ErrorKind::PermissionDenied => "ShellDenied",
        _ => "ShellFailed",
    };
    Failure {
        error: error.into(),
        key: key.into(),
        rejected: false,
    }
}

pub mod host;
