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
use std::task::{Context, Poll};
use tokio::sync::mpsc;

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
}
