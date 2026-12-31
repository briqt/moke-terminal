// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The local shell link: a program on this machine behind its own terminal
//! device. Supplied to `moke-kernel` from outside, like `Local::link`, without
//! joining the multiplexer or touching kernel internals.
use moke_kernel::{
    rules::{Login, Write},
    session::{Chunk, Io, Link, Live, Origin, Received, WriteError},
};
use moke_pty::{Control, Input as Keyboard, Output};
use moke_ssh::{Pty, SshError};
use std::sync::Arc;

fn cells(size: &Pty) -> moke_pty::Size {
    let cell = |n: u32| u16::try_from(n).unwrap_or(u16::MAX);
    moke_pty::Size {
        cols: cell(size.cols),
        rows: cell(size.rows),
    }
}

pub(super) fn live(
    control: Control,
    output: Output,
    input: Keyboard,
    name: String,
    origin: Origin,
) -> Live {
    let observer = control.clone();
    Live {
        link: Arc::new(Shell {
            control,
            output: tokio::sync::Mutex::new((output, None)),
            input: tokio::sync::Mutex::new(input),
        }),
        origin,
        login: Login::default(),
        tmux: None,
        system: None,
        lend: None,
        dial: None,
        server: None,
        exit_notice: Some(name),
        extension: Some(Arc::new(observer)),
    }
}

struct Shell {
    control: Control,
    /// The exit status once the program has ended, with its output behind it.
    output: tokio::sync::Mutex<(Output, Option<u32>)>,
    input: tokio::sync::Mutex<Keyboard>,
}
impl Link for Shell {
    fn read(self: Arc<Self>) -> Io<Result<Received, SshError>> {
        Box::pin(async move {
            let mut side = self.output.lock().await;
            let (output, exit) = &mut *side;
            loop {
                let chunk = tokio::select! {
                    biased;
                    status = self.control.exited(), if exit.is_none() => {
                        *exit = Some(status);
                        // Release the pseudo console so remaining output drains to EOF.
                        self.control.finish();
                        continue;
                    }
                    chunk = output.read() => chunk?,
                };
                let Some(display) = chunk else {
                    let exit = match *exit {
                        Some(status) => status,
                        // The device broke first. The program follows it.
                        None => self.control.exited().await,
                    };
                    return Ok(Received::Ended { exit: Some(exit) });
                };
                return Ok(Received::Output(Chunk {
                    display,
                    ..Chunk::default()
                }));
            }
        })
    }
    fn write(self: Arc<Self>, item: Write) -> Io<Result<(), WriteError>> {
        Box::pin(async move {
            match item {
                Write::Data(bytes, _) | Write::Wire(bytes) => {
                    let mut input = self.input.lock().await;
                    input.write(&bytes).await.map_err(SshError::from)?;
                }
                // The next size corrects one that could not be set.
                Write::Resize { size, .. } => {
                    self.control
                        .resize(cells(&size))
                        .await
                        .map_err(|_| WriteError::Recoverable)?;
                }
            }
            Ok(())
        })
    }
    fn close(&self) {
        self.control.close();
    }
}
