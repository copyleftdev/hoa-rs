//! Glue between tokio streams and hyper, in safe code, and a way to drive a connection inside
//! the caller's own future.

use core::future::{Future, poll_fn};
use core::pin::{Pin, pin};
use core::task::{Context, Poll};
use std::io;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Bytes read from the socket per call. Reading through a stack buffer costs one copy and keeps
/// the adapter free of `unsafe`; hyper-util's adapter avoids the copy with `unsafe`.
const READ_CHUNK: usize = 8192;

/// A tokio stream as hyper's I/O traits.
#[derive(Debug)]
pub(super) struct Io<S>(pub(super) S);

impl<S: AsyncRead + Unpin> hyper::rt::Read for Io<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        let mut scratch = [0_u8; READ_CHUNK];
        let room = buf.remaining().min(READ_CHUNK);
        let Some(window) = scratch.get_mut(..room) else {
            return Poll::Ready(Ok(()));
        };
        let mut read = ReadBuf::new(window);
        match Pin::new(&mut self.0).poll_read(cx, &mut read) {
            Poll::Ready(Ok(())) => {
                buf.put_slice(read.filled());
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<S: AsyncWrite + Unpin> hyper::rt::Write for Io<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, data)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// Runs `work` while polling `conn`, which carries its bytes. Returns `None` if the connection
/// ended in an error before `work` finished. Nothing is spawned.
pub(super) async fn drive<C, F, T>(conn: &mut Pin<alloc::boxed::Box<C>>, work: F) -> Option<T>
where
    C: Future<Output = hyper::Result<()>>,
    F: Future<Output = T>,
{
    let mut work = pin!(work);
    let mut conn_done = false;
    poll_fn(|cx| {
        if let Poll::Ready(value) = work.as_mut().poll(cx) {
            return Poll::Ready(Some(value));
        }
        if !conn_done {
            match conn.as_mut().poll(cx) {
                Poll::Ready(Ok(())) => conn_done = true,
                // What arrived before the error still counts: a TLS server may send a whole
                // response and then close without `close_notify`.
                Poll::Ready(Err(_)) => {
                    return match work.as_mut().poll(cx) {
                        Poll::Ready(value) => Poll::Ready(Some(value)),
                        Poll::Pending => Poll::Ready(None),
                    };
                }
                Poll::Pending => return Poll::Pending,
            }
            // The connection ended cleanly; `work` now resolves from what it left behind.
            if let Poll::Ready(value) = work.as_mut().poll(cx) {
                return Poll::Ready(Some(value));
            }
        }
        Poll::Pending
    })
    .await
}
