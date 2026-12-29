// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later

//! Run discovery and launch preparation off the UI thread.
pub mod crash;
pub(crate) mod directory;
mod discover;
pub mod preferences;
pub mod storage;
pub use discover::discover;

use crate::local_shell::{self, Shell, ShellId, Start};
use moke_domain::{EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost};
use moke_kernel::session::{Connector, Failure, Membership, Origin, Seed, Text};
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
    program: Program,
    login: bool,
}

pub type Started = oneshot::Receiver<io::Result<Process>>;

impl Launch {
    /// Probe the account every time the automatic profile opens.
    pub fn automatic(version: &str, locale: &str) -> io::Result<Self> {
        let account = discover::profile()?;
        let shell = account.shell.clone();
        let name = shell
            .file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .to_string_lossy()
            .into_owned();
        let program = Program {
            program: shell,
            directory: Some(account.home),
            ..Program::default()
        };
        Ok(Self::prepare(
            name,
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
            ShellId::Unix(_) if clean => match shell.id.intrinsic_name() {
                Some("zsh") => vec!["-f".into()],
                Some("bash") => vec!["--noprofile".into(), "--norc".into()],
                Some("fish") => vec!["--no-config".into()],
                Some("pwsh") => vec!["-NoProfile".into()],
                _ => return Err(io::ErrorKind::Unsupported.into()),
            },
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
            program,
            &account.shell,
            version,
            locale,
            login,
        ))
    }

    fn prepare(
        name: String,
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

/// A local session has no network identity or login command.
pub fn local_seed(id: String, size: moke_vt::Size) -> Seed {
    Seed {
        id,
        target: EffectiveTarget {
            host: RouteHost {
                id: "local".into(),
                telnet: false,
                use_mosh: false,
                auth: RouteAuth::Password,
                network_id: String::new(),
                jump_id: String::new(),
                endpoint: RouteEndpoint {
                    address: String::new(),
                    port: 0,
                    username: String::new(),
                },
            },
            jump: None,
            network: None,
        },
        epoch: 0,
        text: Text {
            connecting: String::new(),
            failed: String::new(),
            errors: Default::default(),
            disconnected: String::new(),
            normal: String::new(),
            interrupted: String::new(),
            command_exit: String::new(),
        },
        size,
        cursor: 0,
        palette: Some(crate::colors::palette("default", "").table()),
        history: moke_kernel::session::HISTORY,
        forwards: Vec::new(),
    }
}

pub mod host;
