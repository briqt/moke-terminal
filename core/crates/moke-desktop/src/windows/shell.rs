// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The local shell link: a program on this machine behind its own terminal
//! device. Supplied to `moke-kernel` from outside, like `Local::link`, without
//! joining the multiplexer or touching kernel internals.
use moke_kernel::session::{Connector, Failure, Live, Membership, Opening, Origin};
use moke_pty::Program;
use std::sync::{Arc, OnceLock};

/// How a local shell starts, besides its seed.
pub struct ShellOptions {
    pub program: Program,
    pub version: String,
    /// Shown with a nonzero exit status.
    pub name: String,
}
impl ShellOptions {
    /// Always admitted outside the multiplexer.
    pub fn link(self) -> (Membership, Connector) {
        self.link_raw(Default::default())
    }

    pub(crate) fn link_raw(self, raw: std::ffi::OsString) -> (Membership, Connector) {
        self.link_diagnosed(raw, Default::default())
    }
    pub(crate) fn link_diagnosed(
        self,
        raw: std::ffi::OsString,
        diagnostic: Arc<OnceLock<i32>>,
    ) -> (Membership, Connector) {
        (
            Membership::Absent,
            Box::new(move |opening| Box::pin(start(self, opening, raw, diagnostic))),
        )
    }
}

fn failed(error: std::io::Error) -> Failure {
    let key = match error.kind() {
        _ if matches!(error.raw_os_error(), Some(225 | 226 | 577 | 1260)) => "ShellBlocked",
        std::io::ErrorKind::PermissionDenied => "ShellDenied",
        std::io::ErrorKind::NotFound => "ShellMissing",
        _ => "ShellFailed",
    };
    Failure {
        error: error.into(),
        key: key.into(),
        rejected: false,
    }
}

async fn start(
    options: ShellOptions,
    opening: Opening,
    raw: std::ffi::OsString,
    diagnostic: Arc<OnceLock<i32>>,
) -> Result<Live, Failure> {
    let ShellOptions {
        mut program,
        version,
        name,
    } = options;
    program.environment.extend([
        ("COLORTERM".into(), "truecolor".into()),
        ("TERM_PROGRAM".into(), "Moke".into()),
        ("TERM_PROGRAM_VERSION".into(), version.into()),
    ]);
    let initial = *opening.size.borrow();
    let size = moke_pty::Size {
        cols: initial.cols,
        rows: initial.rows,
    };
    // A start whose session is gone meanwhile ends with its last handle.
    let started = tokio::task::spawn_blocking(move || {
        if program.directory.is_none() {
            program.directory = Some(super::profile()?);
        }
        moke_pty::spawn_raw(&program, size, &raw)
    });
    let (control, output, input) = started
        .await
        .map_err(|_| failed(std::io::Error::other("shell start task ended")))?
        .map_err(|e| {
            if let Some(code) = e.raw_os_error() {
                let _ = diagnostic.set(code);
            }
            failed(e)
        })?;
    Ok(crate::device::live(control, output, input, name, Origin::Console))
}

#[cfg(test)]
mod tests {
    use moke_pty::Control;
    use super::*;
    use moke_domain::{EffectiveTarget, RouteAuth, RouteEndpoint, RouteHost};
    use moke_kernel::{
        Kernel,
        control::{Admission, OperationId},
        rules::{InputResult, Source, Stage},
        session::{HISTORY, Input, Seed, Text},
    };
    use moke_vt::{Size, engine::Mutation};
    use std::{path::Path, time::Duration};

    #[test]
    fn shell_failure_causes_are_distinct() {
        for (code, want) in [
            (2, "ShellMissing"),
            (5, "ShellDenied"),
            (1260, "ShellBlocked"),
            (193, "ShellFailed"),
        ] {
            assert_eq!(failed(std::io::Error::from_raw_os_error(code)).key, want);
        }
    }
    #[test]
    fn local_shell_runs_behind_the_kernel_session() {
        exercise(false)
    }

    #[test]
    fn powershell_reads_input_reports_its_size_and_stops_with_the_session() {
        exercise(true)
    }

    fn exercise(interactive: bool) {
        let kernel = Kernel::new();
        kernel.handle().block_on(async {
            tokio::time::timeout(Duration::from_secs(20), async {
                let port = &kernel.port;
                let op = OperationId {
                    instance: port.instance(),
                    serial: 1,
                };
                let seed = Seed {
                    id: "local-shell".into(),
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
                        failed: "failed".into(),
                        errors: Default::default(),
                        disconnected: String::new(),
                        normal: String::new(),
                        interrupted: String::new(),
                        command_exit: String::new(),
                    },
                    size: Size {
                        cols: 80,
                        rows: 24,
                        cell_width: 8,
                        cell_height: 16,
                    },
                    cursor: 0,
                    palette: None,
                    history: HISTORY,
                    forwards: Vec::new(),
                };
                let system = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32");
                let mut program = if interactive {
                    // No profile or history writes. Compute both sizes inside the child.
                    Program {
                        program: system.join(r"WindowsPowerShell\v1.0\powershell.exe"),
                        args: ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
                            concat!(
                                "function Grid { '[{0}x{1}]' -f [Console]::WindowWidth,[Console]::WindowHeight }; ",
                                "if ($env:TERM_PROGRAM -ne 'Moke' -or $env:TERM_PROGRAM_VERSION -ne 'test' -or $env:COLORTERM -ne 'truecolor' -or $env:WSLENV -notmatch 'TERM_PROGRAM_VERSION') {exit 4}; ",
                                "Grid; $s=[Console]::ReadLine(); 'READ-'+$s.ToUpperInvariant(); Grid; ",
                                "[Console]::ReadLine()"
                            )].map(Into::into).into(),
                        ..Program::default()
                    }
                } else {
                    Program {
                        program: system.join("cmd.exe"),
                        args: ["/d", "/c", "echo MOKE_DESKTOP_OK& exit 0"].map(Into::into).into(),
                        ..Program::default()
                    }
                };
                program.directory = Some(std::env::current_dir().unwrap());
                let (membership, connector) = ShellOptions {
                    program,
                    name: "shell".into(),
                    version: "test".into(),
                }
                .link();
                assert_eq!(
                    port.open_session(op, seed, membership, connector)
                        .await
                        .unwrap(),
                    Admission::Accepted
                );
                let session = port.session(op).await.unwrap().unwrap();
                let mut after = 0;
                let mut sent = false;
                loop {
                    let snapshot = session.next(after).await.unwrap();
                    after = snapshot.through;
                    let screen = session.turn(|d| d.terminal().transcript_text().unwrap()).await.unwrap();
                    if snapshot.stage.terminal() {
                        assert!(!interactive, "unexpected end: {screen:?}");
                        assert_eq!((snapshot.stage, snapshot.exit), (Stage::Ended, Some(0)));
                        assert!(screen.contains("MOKE_DESKTOP_OK"), "{screen:?}");
                        break;
                    }
                    if !interactive { continue; }
                    if !sent && screen.contains("[80x24]") {
                        session.turn(|d| {
                            let size = Size { cols: 97, rows: 32, cell_width: 8, cell_height: 16 };
                            d.control(Mutation::Resize { size, anchor: None }).unwrap();
                            assert_eq!(d.input(Input::Bytes(b"moke\r".to_vec()), Source::User), InputResult::Accepted);
                        }).await.unwrap();
                        sent = true;
                    } else if sent && screen.contains("READ-MOKE") && screen.contains("[97x32]") {
                        let control = session.extension().await.unwrap().downcast::<Control>().unwrap();
                        session.stop();
                        control.exited().await;
                        break;
                    }
                }
                loop {
                    let batch = port.next_control().await.unwrap();
                    assert!(port.ack(batch.instance, batch.sequence).await.unwrap());
                    if batch
                        .items
                        .iter()
                        .any(|n| matches!(n, moke_kernel::control::Notice::Terminal { .. }))
                    {
                        break;
                    }
                }
                session.stop();
                assert!(port.dispose(op).await.unwrap());
            })
            .await
            .unwrap();
        });
    }
}
