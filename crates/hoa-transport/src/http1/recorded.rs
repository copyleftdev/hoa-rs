//! A connection with no socket: it accepts whatever is written and answers with one recorded
//! response (RFC-0019, HOA-049). Local-overhead benchmarks and tests run the whole client
//! stack over it, so a figure never includes network time.

use alloc::sync::Arc;
use core::pin::Pin;
use core::task::{Context, Poll, Waker};
use std::io;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// One recorded exchange: reads return `response` once the client has written something.
#[derive(Debug)]
pub(super) struct Recorded {
    response: Arc<[u8]>,
    read: usize,
    written: bool,
    waiting: Option<Waker>,
}

impl Recorded {
    pub(super) const fn new(response: Arc<[u8]>) -> Self {
        Self {
            response,
            read: 0,
            written: false,
            waiting: None,
        }
    }
}

impl AsyncRead for Recorded {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        // A response never comes before its request: hold reads until the first write.
        if !self.written {
            self.waiting = Some(cx.waker().clone());
            return Poll::Pending;
        }
        let rest = self.response.get(self.read..).unwrap_or_default();
        let take = rest.len().min(buf.remaining());
        if let Some(chunk) = rest.get(..take) {
            buf.put_slice(chunk);
        }
        self.read = self.read.saturating_add(take);
        debug_assert!(self.read <= self.response.len(), "read past the recording");
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Recorded {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        if !data.is_empty() && !self.written {
            self.written = true;
            if let Some(waker) = self.waiting.take() {
                waker.wake();
            }
        }
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
