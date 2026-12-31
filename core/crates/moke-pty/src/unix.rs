// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! One worker owns the master and child until reaped. A separate wake socket
//! keeps cancellation independent of the bounded input and output queues.
mod descriptors;
mod launch;
mod process;
use super::{Control, Program, Size};
pub use descriptors::raise_file_limit;
pub use launch::{Account, account, account_record};
use std::{
    fs::File,
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    process::Child,
    sync::Arc,
};
use tokio::sync::{mpsc, oneshot, watch};

fn check(result: i32) -> io::Result<i32> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn resize(fd: RawFd, size: Size) -> io::Result<()> {
    let window = libc::winsize {
        ws_row: size.rows,
        ws_col: size.cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCSWINSZ copies the supplied window size.
    unsafe {
        check(libc::ioctl(fd, libc::TIOCSWINSZ as _, &window))?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Foreground {
    Running,
    Idle,
    Unknown,
}

enum Request {
    Write(Vec<u8>, oneshot::Sender<io::Result<()>>),
    Resize(Size, oneshot::Sender<io::Result<()>>),
    Foreground(oneshot::Sender<Foreground>),
    Program(oneshot::Sender<Option<String>>),
    Directory(oneshot::Sender<Option<std::path::PathBuf>>),
}

#[derive(Clone)]
struct Queue {
    commands: mpsc::Sender<Request>,
    wake: Arc<UnixStream>,
}

fn wake(mut socket: &UnixStream) {
    // WouldBlock means a wake is already queued.
    loop {
        match socket.write(&[1]) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            _ => break,
        }
    }
}

impl Queue {
    async fn call<T>(&self, request: impl FnOnce(oneshot::Sender<T>) -> Request) -> io::Result<T> {
        let (reply, answer) = oneshot::channel();
        self.commands
            .send(request(reply))
            .await
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        wake(&self.wake);
        answer.await.map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

pub struct Input(Queue);
impl Input {
    pub async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0
            .call(|tx| Request::Write(bytes.to_owned(), tx))
            .await?
    }
}

pub struct Output {
    chunks: mpsc::Receiver<io::Result<Vec<u8>>>,
    wake: Arc<UnixStream>,
}
impl Output {
    pub async fn read(&mut self) -> io::Result<Option<Vec<u8>>> {
        let chunk = self.chunks.recv().await;
        wake(&self.wake);
        chunk.transpose()
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        self.chunks.close();
        wake(&self.wake);
    }
}

pub(super) struct Inner {
    pub process_id: u32,
    queue: Queue,
    exit: watch::Receiver<Option<u32>>,
}
impl Inner {
    pub async fn resize(&self, size: Size) -> io::Result<()> {
        self.queue.call(|tx| Request::Resize(size, tx)).await?
    }
    pub async fn exited(&self) -> u32 {
        let mut rx = self.exit.clone();
        let _ = rx.wait_for(Option::is_some).await;
        rx.borrow().unwrap_or(u32::MAX)
    }
    pub fn close(&self, discard: bool) {
        // On a natural exit the worker drains all pending output itself.
        if discard {
            let _ = self.queue.wake.shutdown(Shutdown::Write);
        }
    }
}
impl Drop for Inner {
    fn drop(&mut self) {
        self.close(true);
    }
}

/// Observing a session must never extend its lifetime.
#[derive(Clone)]
pub struct Process {
    id: u32,
    device: std::sync::Weak<Inner>,
    exit: watch::Receiver<Option<u32>>,
}

impl Process {
    pub fn id(&self) -> u32 {
        self.id
    }

    pub async fn foreground(&self) -> Foreground {
        match self.device.upgrade() {
            Some(inner) => Control(inner).foreground().await,
            None => Foreground::Unknown,
        }
    }

    /// Ask the worker while it still owns the child, before the PID can be reused.
    pub async fn directory(&self) -> Option<std::path::PathBuf> {
        self.ask(Request::Directory).await
    }
    /// The name of the program in front, empty if that is the child itself.
    pub async fn program(&self) -> Option<String> {
        self.ask(Request::Program).await
    }
    async fn ask<T>(&self, request: impl FnOnce(oneshot::Sender<Option<T>>) -> Request) -> Option<T> {
        let inner = self.device.upgrade()?;
        let answer = inner.queue.call(request);
        let answer = tokio::time::timeout(std::time::Duration::from_millis(300), answer);
        answer.await.ok()?.ok()?
    }

    /// Published only after wait has collected the child.
    pub async fn reaped(&self) -> io::Result<u32> {
        let mut rx = self.exit.clone();
        rx.wait_for(Option::is_some)
            .await
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        rx.borrow()
            .filter(|code| *code != u32::MAX)
            .ok_or(io::ErrorKind::BrokenPipe.into())
    }
}

impl Control {
    pub fn process(&self) -> Process {
        Process {
            id: self.process_id(),
            device: Arc::downgrade(&self.0),
            exit: self.0.exit.clone(),
        }
    }
    pub async fn foreground(&self) -> Foreground {
        tokio::time::timeout(
            std::time::Duration::from_millis(300),
            self.0.queue.call(Request::Foreground),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(Foreground::Unknown)
    }
}

pub fn spawn(program: &Program, size: Size) -> io::Result<(Control, Output, Input)> {
    start(program, size, false)
}

/// Start a login shell without an intermediary process.
pub fn spawn_login(program: &Program, size: Size) -> io::Result<(Control, Output, Input)> {
    start(program, size, true)
}

fn start(program: &Program, size: Size, login: bool) -> io::Result<(Control, Output, Input)> {
    let (master, mut command) = launch::prepare(program, size, login)?;
    let (wake, socket) = UnixStream::pair()?;
    wake.set_nonblocking(true)?;
    socket.set_nonblocking(true)?;
    let wake = Arc::new(wake);
    let (output, chunks) = mpsc::channel(2);
    let (commands, requests) = mpsc::channel(4);
    let (status, exit) = watch::channel(None);
    let (ready, started) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("terminal-device".into())
        .spawn(move || {
            let child = match command.spawn() {
                Ok(child) => child,
                Err(e) => {
                    let _ = ready.send(Err(e));
                    return;
                }
            };
            drop(command); // release every slave descriptor held by the parent
            let _ = ready.send(Ok(child.id()));
            Worker {
                master,
                socket,
                requests,
                output,
                status,
            }
            .run(child);
        })?;
    let process_id = started.recv().map_err(|_| io::ErrorKind::BrokenPipe)??;
    let queue = Queue {
        commands,
        wake: wake.clone(),
    };
    Ok((
        Control(Arc::new(Inner {
            process_id,
            queue: queue.clone(),
            exit,
        })),
        Output { chunks, wake },
        Input(queue),
    ))
}

struct Worker {
    master: File,
    socket: UnixStream,
    requests: mpsc::Receiver<Request>,
    output: mpsc::Sender<io::Result<Vec<u8>>>,
    status: watch::Sender<Option<u32>>,
}

fn pollfd(file: Option<&impl AsRawFd>, events: i16) -> libc::pollfd {
    libc::pollfd {
        fd: file.map_or(-1, AsRawFd::as_raw_fd),
        events,
        revents: 0,
    }
}

impl Worker {
    fn run(mut self, mut child: Child) {
        let monitor = process::monitor(child.id()).ok();
        if let Err(e) = self.pump(&mut child, monitor.as_ref()) {
            let _ = self.output.try_send(Err(e));
        }
        if self.status.borrow().is_none() {
            let exit = process::hangup(child, self.master, monitor);
            self.status
                .send_replace(Some(exit.map(process::status).unwrap_or(u32::MAX)));
        }
    }

    fn pump(&mut self, child: &mut Child, monitor: Option<&File>) -> io::Result<()> {
        let mut writing = None;
        let mut eof = false;
        let mut ended = false;
        let mut offset = 0;
        let mut buffer = vec![0; 64 << 10];
        loop {
            if !ended && let Some(exit) = child.try_wait()? {
                ended = true;
                self.status.send_replace(Some(process::status(exit)));
                self.requests.close();
                writing = None;
            }
            if self.output.is_closed() || (ended && eof) {
                return Ok(());
            }
            // Drain queued wakes before more I/O so a close behind them
            // is observed in this same turn.
            loop {
                match self.socket.read(&mut [0; 256]) {
                    Ok(0) => return Ok(()),
                    Ok(_) => continue,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => return Err(e),
                }
            }
            let fd = self.master.as_raw_fd();
            while !ended
                && writing.is_none()
                && let Ok(req) = self.requests.try_recv()
            {
                match req {
                    Request::Directory(reply) => {
                        let _ = reply.send(process::directory(child.id()));
                    }
                    Request::Foreground(reply) => {
                        let group = process::foreground(fd);
                        let _ = reply.send(match group {
                            ..=0 => Foreground::Unknown,
                            id if id == child.id() as i32 => Foreground::Idle,
                            _ => Foreground::Running,
                        });
                    }
                    Request::Program(reply) => {
                        let _ = reply.send(match process::foreground(fd) {
                            ..=0 => None,
                            id if id == child.id() as i32 => Some(String::new()),
                            group => process::name(group, child.id()),
                        });
                    }
                    Request::Resize(size, reply) => {
                        let _ = reply.send(resize(fd, size));
                    }
                    Request::Write(bytes, reply) => {
                        offset = 0;
                        writing = Some((bytes, reply));
                    }
                }
            }
            if let Some((bytes, _)) = &writing {
                let result = match self.master.write(&bytes[offset..]) {
                    Ok(n) => {
                        offset += n;
                        if n == 0 && offset < bytes.len() {
                            Some(Err(io::ErrorKind::WriteZero.into()))
                        } else {
                            (offset == bytes.len()).then_some(Ok(()))
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => None,
                    Err(e) => Some(Err(e)),
                };
                if let Some(result) = result {
                    let _ = writing.take().unwrap().1.send(result);
                    continue;
                }
            }
            let read = !eof && self.output.capacity() > 0;
            if read {
                match self.master.read(&mut buffer) {
                    Ok(0) => eof = true,
                    Ok(n) => {
                        let _ = self.output.try_send(Ok(buffer[..n].to_vec()));
                        continue;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) if e.raw_os_error() == Some(libc::EIO) => eof = true,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        // A detached descendant can still have the slave open.
                        if ended {
                            return Ok(());
                        }
                    }
                    Err(e) => return Err(e),
                }
                if eof {
                    continue;
                }
            }
            let mut events = 0;
            if read {
                events |= libc::POLLIN;
            }
            if writing.is_some() {
                events |= libc::POLLOUT;
            }
            let mut fds = [
                pollfd((events != 0).then_some(&self.master), events),
                pollfd(Some(&self.socket), libc::POLLIN),
                pollfd(monitor.filter(|_| !ended), libc::POLLIN),
            ];
            let timeout = if monitor.is_none() && !ended { 250 } else { -1 };
            // SAFETY: all three poll entries remain valid throughout the call.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) };
            if n < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return Err(io::Error::last_os_error());
            }
        }
    }
}

#[cfg(test)]
mod tests;
