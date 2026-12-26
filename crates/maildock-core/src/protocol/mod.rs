pub mod imap;
pub mod smtp;

use std::fmt;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::net::BoxedStream;

/// Newtype around `Box<dyn BoxedStream>` implementing `fmt::Debug` so it can be used
/// directly with `async_imap::Client<T>` and `async_imap::Session<T>`.
pub struct DebugStream {
    inner: Box<dyn BoxedStream>,
}

impl DebugStream {
    pub fn new(inner: Box<dyn BoxedStream>) -> Self {
        Self { inner }
    }

    pub fn into_inner(self) -> Box<dyn BoxedStream> {
        self.inner
    }
}

impl fmt::Debug for DebugStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DebugStream(<boxed-async-stream>)")
    }
}

impl Unpin for DebugStream {}

impl AsyncRead for DebugStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(self.inner.as_mut()).poll_read(cx, buf)
    }
}

impl AsyncWrite for DebugStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(self.inner.as_mut()).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.inner.as_mut()).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(self.inner.as_mut()).poll_shutdown(cx)
    }
}
