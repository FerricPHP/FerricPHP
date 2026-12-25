// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The idle time of an HTTP/2 connection: how long it has had no stream
//! open. hyper keeps such a connection for as long as the client answers
//! its keep-alive pings, so without this a client could hold every
//! connection slot (`--max-conns`) while sending nothing. nginx closes
//! one after `keepalive_timeout` (75 s); `--h2-idle-timeout` does the
//! same here. An HTTP/1 connection is closed by `--header-timeout` while
//! it waits for its next request.

use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::Notify;

/// The streams open on one connection.
#[derive(Debug, Default)]
pub struct Activity {
    open: AtomicUsize,
    changed: Notify,
}

/// One open stream: from the request's arrival until its response body is
/// sent or dropped.
#[derive(Debug)]
pub struct Stream(Arc<Activity>);

impl Activity {
    /// A stream opens; it is open until the [`Stream`] is dropped.
    pub fn enter(self: &Arc<Self>) -> Stream {
        self.open.fetch_add(1, Ordering::AcqRel);
        self.changed.notify_waiters();
        Stream(self.clone())
    }

    /// The streams open now.
    pub fn open(&self) -> usize {
        self.open.load(Ordering::Acquire)
    }

    /// Returns once no stream has been open for `limit`.
    pub async fn idle_for(&self, limit: Duration) {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            // Registered before the count is read: a stream that opens or
            // closes after the read wakes this.
            changed.as_mut().enable();
            if self.open() == 0 {
                if tokio::time::timeout(limit, changed).await.is_err() {
                    return;
                }
            } else {
                changed.await;
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::AcqRel);
        self.0.changed.notify_waiters();
    }
}

/// A response body that keeps its stream open until it is done.
#[derive(Debug)]
pub struct Tracked<B> {
    inner: B,
    _stream: Stream,
}

impl<B> Tracked<B> {
    /// `inner`, keeping `stream` open while it lives.
    pub fn new(inner: B, stream: Stream) -> Self {
        Tracked {
            inner,
            _stream: stream,
        }
    }
}

impl<B: Body<Data = Bytes> + Unpin> Body for Tracked<B> {
    type Data = Bytes;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        Pin::new(&mut self.inner).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::{BodyExt, Full};

    #[tokio::test(start_paused = true)]
    async fn a_connection_with_no_stream_is_idle_after_the_limit() {
        let a = Arc::new(Activity::default());
        let start = tokio::time::Instant::now();
        a.idle_for(Duration::from_secs(75)).await;
        assert_eq!(start.elapsed(), Duration::from_secs(75));
    }

    #[tokio::test(start_paused = true)]
    async fn an_open_stream_keeps_the_connection_and_its_end_restarts_the_clock() {
        let a = Arc::new(Activity::default());
        let start = tokio::time::Instant::now();
        let stream = a.enter();
        let closer = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(200)).await;
            drop(stream);
        });
        a.idle_for(Duration::from_secs(75)).await;
        // Open for 200 s, then 75 s with none.
        assert_eq!(start.elapsed(), Duration::from_secs(275));
        assert_eq!(a.open(), 0);
        closer.await.unwrap();
    }

    #[tokio::test]
    async fn a_body_holds_its_stream_until_dropped() {
        let a = Arc::new(Activity::default());
        let body = Tracked::new(Full::new(Bytes::from_static(b"hi")), a.enter());
        assert_eq!(a.open(), 1);
        assert_eq!(body.size_hint().exact(), Some(2));
        let bytes = body.collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], b"hi");
        assert_eq!(a.open(), 0);
    }
}
