// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! While waiting for an external signature the session task waits exclusively
//! on its reply channel. It cannot discover a closed transport. Let the signer
//! poll the stream only for that interval, then return any bytes to the reader.

use super::*;
use std::{collections::VecDeque, sync::Mutex, task::ready};

pub(crate) type Probe = dyn Fn(&mut Context<'_>) -> Poll<SshError> + Send + Sync;

struct Input<S> {
    stream: S,
    queued: VecDeque<u8>,
}
struct Shared<S>(Arc<Mutex<Input<S>>>);

pub(super) fn watch<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: S,
) -> (impl AsyncRead + AsyncWrite + Unpin + Send, Box<Probe>) {
    let input = Arc::new(Mutex::new(Input {
        stream,
        queued: VecDeque::new(),
    }));
    let reader = Shared(input.clone());
    (
        reader,
        Box::new(move |cx| {
            let mut state = input.lock().unwrap();
            let mut buf = [0; 4096];
            loop {
                let mut bytes = ReadBuf::new(&mut buf);
                if ready!(Pin::new(&mut state.stream).poll_read(cx, &mut bytes)).is_err()
                    || bytes.filled().is_empty()
                {
                    return Poll::Ready(SshError::Io {
                        kind: IoKind::Reset,
                    });
                }
                // Only retain a bounded amount of unsolicited traffic during a
                // prompt. Never discard encrypted bytes and continue a session.
                if state.queued.len() + bytes.filled().len() > 64 * 1024 {
                    return Poll::Ready(SshError::protocol("excess input while signing"));
                }
                state.queued.extend(bytes.filled());
            }
        }),
    )
}

impl<S> Shared<S> {
    fn poll<T>(&mut self, f: impl FnOnce(&mut Input<S>) -> T) -> T {
        // Once login ends the session owns the stream outright.
        if let Some(input) = Arc::get_mut(&mut self.0) {
            f(input.get_mut().unwrap())
        } else {
            f(&mut self.0.lock().unwrap())
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Shared<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.poll(|input| {
            if input.queued.is_empty() {
                Pin::new(&mut input.stream).poll_read(cx, buf)
            } else {
                let first = input.queued.as_slices().0;
                let n = first.len().min(buf.remaining());
                buf.put_slice(&first[..n]);
                input.queued.drain(..n);
                Poll::Ready(Ok(()))
            }
        })
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Shared<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.poll(|input| Pin::new(&mut input.stream).poll_write(cx, buf))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll(|input| Pin::new(&mut input.stream).poll_flush(cx))
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll(|input| Pin::new(&mut input.stream).poll_shutdown(cx))
    }
}
