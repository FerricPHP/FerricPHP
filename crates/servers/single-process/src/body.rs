// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A streamed response body: the chunks a PHP thread (or a file reader)
//! sends, as they come. The channel is bounded, so a client that reads
//! slowly holds back its own sender only; one that goes away closes the
//! channel, and the sender's next write reports the abort.

use bytes::Bytes;
use http_body::{Body, Frame};
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::sync::mpsc;

/// Global byte budget shared across all in-flight and queued request bodies
/// (mitigates concurrent HTTP/2 stream / HTTP/1.1 upload memory amplification).
#[derive(Debug)]
pub struct BodyBudget {
    used: AtomicUsize,
    limit: usize,
}

/// RAII reservation against a [`BodyBudget`]; releases its reserved bytes on drop.
#[derive(Debug)]
pub struct BodyPermit {
    budget: Arc<BodyBudget>,
    bytes: usize,
}

impl BodyBudget {
    /// Creates a budget capping total buffered request-body bytes at `limit`.
    pub fn new(limit: usize) -> Arc<Self> {
        Arc::new(BodyBudget {
            used: AtomicUsize::new(0),
            limit,
        })
    }

    /// Currently reserved bytes.
    pub fn used(&self) -> usize {
        self.used.load(Ordering::Relaxed)
    }

    /// Acquires an empty permit bound to this budget.
    pub fn permit(self: &Arc<Self>) -> BodyPermit {
        BodyPermit {
            budget: self.clone(),
            bytes: 0,
        }
    }

    fn try_add(&self, delta: usize) -> bool {
        if delta == 0 {
            return true;
        }
        let mut cur = self.used.load(Ordering::Relaxed);
        loop {
            let Some(next) = cur.checked_add(delta).filter(|&n| n <= self.limit) else {
                return false;
            };
            match self
                .used
                .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Relaxed)
            {
                Ok(_) => return true,
                Err(actual) => cur = actual,
            }
        }
    }
}

impl BodyPermit {
    /// Reserves `delta` more bytes from the global budget, returning `false`
    /// when the budget would be exceeded.
    pub fn try_grow(&mut self, delta: usize) -> bool {
        if self.budget.try_add(delta) {
            self.bytes = self.bytes.saturating_add(delta);
            true
        } else {
            false
        }
    }
}

impl Drop for BodyPermit {
    fn drop(&mut self) {
        if self.bytes > 0 {
            self.budget.used.fetch_sub(self.bytes, Ordering::AcqRel);
        }
    }
}

/// The body: what was read past the response's head, then the channel.
#[derive(Debug)]
pub struct ChannelBody {
    first: Option<Bytes>,
    rx: mpsc::Receiver<Bytes>,
}

impl ChannelBody {
    /// A body starting with `first` (may be empty), then `rx` to its end.
    pub fn new(first: Bytes, rx: mpsc::Receiver<Bytes>) -> Self {
        ChannelBody {
            first: (!first.is_empty()).then_some(first),
            rx,
        }
    }
}

impl Body for ChannelBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        if let Some(b) = self.first.take() {
            return Poll::Ready(Some(Ok(Frame::data(b))));
        }
        self.rx
            .poll_recv(cx)
            .map(|chunk| chunk.map(|b| Ok(Frame::data(b))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;

    #[test]
    fn chunks_arrive_in_order_after_the_first() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let (tx, rx) = mpsc::channel(4);
            tx.send(Bytes::from_static(b" world")).await.unwrap();
            tx.send(Bytes::from_static(b"!")).await.unwrap();
            drop(tx);
            let body = ChannelBody::new(Bytes::from_static(b"hello"), rx);
            let all = body.collect().await.unwrap().to_bytes();
            assert_eq!(&all[..], b"hello world!");
        });
    }

    #[test]
    fn body_budget_caps_concurrent_reservations_and_releases_on_drop() {
        let budget = BodyBudget::new(100);
        let mut a = budget.permit();
        let mut b = budget.permit();
        assert!(a.try_grow(60));
        assert!(b.try_grow(40));
        assert_eq!(budget.used(), 100);
        assert!(!b.try_grow(1));
        drop(a);
        assert_eq!(budget.used(), 40);
        assert!(b.try_grow(60));
        drop(b);
        assert_eq!(budget.used(), 0);
    }
}
