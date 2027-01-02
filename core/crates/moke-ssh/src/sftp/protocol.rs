// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The stream under the SFTP decoder. Tells a stopped decoder from a failed
//! stream, and gives up what is still queued once the client is closed.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::time::timeout;

use crate::{IoKind, SshError, runtime::SshExecutor, session::Stop};

/// How long a closed client leaves its channel open for the server to finish
/// what it was asked. A healthy one needs little more than a round trip, and
/// one that does not read any more keeps the channel no longer than this.
pub(super) const SETTLE: Duration = Duration::from_secs(2);

/// What the client and the stream under its decoder share.
#[derive(Clone)]
pub(super) struct TransportStatus {
    disconnected: Arc<AtomicBool>,
    /// Requests without an answer. The server may yet do what they ask for.
    unanswered: Arc<AtomicUsize>,
    /// Nothing is sent from here on, whatever the library still has queued.
    pub(super) closed: Stop,
    /// The channel is given back.
    pub(super) ended: Stop,
}

impl TransportStatus {
    fn disconnected(&self) {
        self.disconnected.store(true, Ordering::Release);
    }

    pub(super) fn asked(&self) {
        self.unanswered.fetch_add(1, Ordering::AcqRel);
    }

    /// The server is done with a request that was [asked](Self::asked).
    pub(super) fn answered(&self) {
        self.unanswered.fetch_sub(1, Ordering::AcqRel);
    }

    /// The decoder drops pending reply senders on both EOF and invalid packets.
    /// Only report the former as a connection reset if the stream confirms it.
    pub(super) fn classify(&self, error: SshError, connection: &Stop) -> SshError {
        match error {
            SshError::Io {
                kind: IoKind::Reset,
            } if !self.disconnected.load(Ordering::Acquire) => {
                // A local close can stop the decoder during the poll that
                // receives its final result, after the cancellation check.
                if self.closed.stopped() || connection.stopped() {
                    SshError::Cancelled
                } else {
                    SshError::protocol("SFTP reader stopped without a transport failure")
                }
            }
            other => other,
        }
    }
}

pub(super) trait Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> Stream for T {}

type Cancelled = Pin<Box<dyn Future<Output = ()> + Send>>;

pub(super) struct SftpTransport<T: Stream> {
    /// Taken only when this is dropped.
    inner: Option<T>,
    executor: SshExecutor,
    status: TransportStatus,
    /// The library reads and writes in two tasks. Either may be the one that
    /// waits, so each of them is woken on its own.
    reading: Cancelled,
    writing: Cancelled,
}

impl<T: Stream> SftpTransport<T> {
    pub(super) fn new(inner: T, executor: SshExecutor, closed: Stop) -> (Self, TransportStatus) {
        let status = TransportStatus {
            disconnected: Arc::default(),
            unanswered: Arc::default(),
            closed,
            ended: Stop::new(),
        };
        let cancelled = || -> Cancelled {
            let closed = status.closed.clone();
            Box::pin(async move { closed.cancelled().await })
        };
        let transport = Self {
            inner: Some(inner),
            executor,
            reading: cancelled(),
            writing: cancelled(),
            status: status.clone(),
        };
        (transport, status)
    }

    fn inner(&mut self) -> Pin<&mut T> {
        Pin::new(self.inner.as_mut().expect("the stream is in use"))
    }
}

fn check(cancelled: &mut Cancelled, cx: &mut Context<'_>) -> io::Result<()> {
    if cancelled.as_mut().poll(cx).is_ready() {
        *cancelled = Box::pin(std::future::ready(()));
        return Err(io::ErrorKind::ConnectionAborted.into());
    }
    Ok(())
}

impl<T: Stream> AsyncRead for SftpTransport<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        check(&mut self.reading, cx)?;
        let before = buf.remaining();
        let result = self.inner().poll_read(cx, buf);
        if let Poll::Ready(ref read) = result
            && (read.is_err() || (before != 0 && before == buf.remaining()))
        {
            self.status.disconnected();
        }
        result
    }
}

impl<T: Stream> AsyncWrite for SftpTransport<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        check(&mut self.writing, cx)?;
        let result = self.inner().poll_write(cx, data);
        if let Poll::Ready(ref write) = result
            && (write.is_err() || (!data.is_empty() && matches!(write, Ok(0))))
        {
            self.status.disconnected();
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        check(&mut self.writing, cx)?;
        let result = self.inner().poll_flush(cx);
        if matches!(result, Poll::Ready(Err(_))) {
            self.status.disconnected();
        }
        result
    }

    /// The end of what is sent follows when this is dropped.
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// Dropped once the library lets go of both halves, so nothing is sent after
/// this. What was sent before may still be on its way, and a server acts on it
/// even after the channel is closed. So it is told first that no more comes.
/// The program that serves the files then ends, and with it the channel, which
/// shows that nothing else will change there.
impl<T: Stream> Drop for SftpTransport<T> {
    fn drop(&mut self) {
        let Some(inner) = self.inner.take() else {
            return;
        };
        let status = self.status.clone();
        self.executor.spawn(async move {
            {
                let (mut rest, mut way) = tokio::io::split(inner);
                let told = async {
                    if way.shutdown().await.is_ok() && status.unanswered.load(Ordering::Acquire) > 0
                    {
                        std::future::pending().await
                    }
                };
                let mut nowhere = tokio::io::sink();
                // Whatever is not read holds up the whole connection.
                let _ = timeout(SETTLE, async {
                    tokio::select! {
                        () = told => (),
                        _ = tokio::io::copy(&mut rest, &mut nowhere) => (),
                    }
                })
                .await;
            }
            status.ended.cancel();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{block_on, executor};
    use russh_sftp::client::RawSftpSession;
    use std::task::{Wake, Waker};
    use tokio::io::{AsyncReadExt, DuplexStream, duplex};

    fn transport(stream: DuplexStream) -> (SftpTransport<DuplexStream>, TransportStatus) {
        SftpTransport::new(stream, executor(), Stop::new())
    }

    async fn failed_request(malformed: bool) -> SshError {
        let (stream, mut peer) = duplex(128);
        let (stream, status) = transport(stream);
        let session = RawSftpSession::new(stream);
        session.set_timeout(2);
        let (reply, ()) = tokio::join!(session.init(), async {
            let mut init = [0; 9];
            peer.read_exact(&mut init).await.unwrap();
            if malformed {
                // An impossible frame length stops the decoder with the stream still open.
                peer.write_u32(u32::MAX).await.unwrap();
            } else {
                peer.shutdown().await.unwrap();
            }
        });
        let error = SshError::from(reply.unwrap_err());
        assert_eq!(
            error,
            SshError::Io {
                kind: IoKind::Reset
            }
        );
        status.classify(error, &Stop::new())
    }

    #[test]
    fn decoder_exit_preserves_malformed_packet_and_transport_eof_distinction() {
        block_on(async {
            assert!(matches!(
                failed_request(true).await,
                SshError::Protocol { .. }
            ));
            assert_eq!(
                failed_request(false).await,
                SshError::Io {
                    kind: IoKind::Reset
                }
            );
        });
    }

    #[test]
    fn a_failed_write_also_marks_the_transport_disconnected() {
        block_on(async {
            let (stream, peer) = duplex(32);
            let (mut stream, status) = transport(stream);
            drop(peer);
            assert!(stream.write_all(b"data").await.is_err());
            let reset = SshError::Io {
                kind: IoKind::Reset,
            };
            assert_eq!(status.classify(reset.clone(), &Stop::new()), reset);
        });
    }

    #[derive(Default)]
    struct Woken(AtomicBool);
    impl Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Release);
        }
    }

    /// The writer does not end by itself while it waits for the peer.
    #[test]
    fn closing_wakes_reader_and_writer_whichever_began_to_wait_last() {
        block_on(async {
            for writer_last in [true, false] {
                let (stream, _peer) = duplex(4);
                let (mut stream, status) = transport(stream);
                let (reader, writer) = (Arc::new(Woken::default()), Arc::new(Woken::default()));
                let wakers = [Waker::from(reader.clone()), Waker::from(writer.clone())];
                let [mut reading, mut writing] = wakers.each_ref().map(Context::from_waker);
                let mut bytes = [0; 4];
                let mut buffer = ReadBuf::new(&mut bytes);
                let mut stream = Pin::new(&mut stream);
                assert!(stream.as_mut().poll_write(&mut writing, b"full").is_ready());
                for write in [!writer_last, writer_last] {
                    let waits = if write {
                        stream
                            .as_mut()
                            .poll_write(&mut writing, b"more")
                            .is_pending()
                    } else {
                        stream
                            .as_mut()
                            .poll_read(&mut reading, &mut buffer)
                            .is_pending()
                    };
                    assert!(waits);
                }
                status.closed.cancel();
                let woken = [&reader, &writer].map(|w| w.0.load(Ordering::Acquire));
                assert_eq!(woken, [true, true], "writer last: {writer_last}");
                for _ in 0..2 {
                    let write = stream.as_mut().poll_write(&mut writing, b"more");
                    assert!(matches!(write, Poll::Ready(Err(_))));
                    let read = stream.as_mut().poll_read(&mut reading, &mut buffer);
                    assert!(matches!(read, Poll::Ready(Err(_))));
                }
            }
        });
    }

    /// As a connection whose reader waits for this channel to be read: what is
    /// sent, the end of it too, goes nowhere before that.
    struct Choked {
        unread: usize,
        sender: Option<Waker>,
    }
    impl AsyncRead for Choked {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            let n = buf.remaining().min(self.unread);
            if n == 0 {
                return Poll::Pending;
            }
            buf.put_slice(&vec![0; n]);
            self.unread -= n;
            if self.unread == 0
                && let Some(sender) = self.sender.take()
            {
                sender.wake();
            }
            Poll::Ready(Ok(()))
        }
    }
    impl AsyncWrite for Choked {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Pending
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Pending
        }
        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            if self.unread == 0 {
                return Poll::Ready(Ok(()));
            }
            self.sender = Some(cx.waker().clone());
            Poll::Pending
        }
    }

    /// The connection of a terminal stands still for as long.
    #[test]
    fn a_closed_channel_is_read_while_its_end_is_sent() {
        block_on(async {
            let stream = Choked {
                unread: 1 << 20,
                sender: None,
            };
            let (stream, status) = SftpTransport::new(stream, executor(), Stop::new());
            drop(stream);
            let ended = status.ended.cancelled();
            timeout(SETTLE / 2, ended).await.unwrap();
        });
    }
}
