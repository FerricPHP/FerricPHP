// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Small PHP responses with a length. A script that has ended by the time
//! its response head is sent has produced the whole body, so the response
//! can go out with `Content-Length` in one write instead of chunked (and an
//! HTTP/1.0 client keeps its connection). A script that is still running
//! (a `flush()` between chunks, a long page) keeps streaming.
//!
//! The output arrives in records on a bounded channel and the sender drops
//! it when the request ends; a script that wrote less than one record sends
//! it, and ends, back to back. [`collect`] therefore drains what is queued,
//! and when the channel is empty but not yet closed it waits briefly
//! ([`END_WAIT`]) asynchronously before concluding that the script is
//! still running.

use bytes::Bytes;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;

/// The largest response sent with a length of its own making when the
/// script has ended; bigger ones stream chunked (HTTP/1.1, HTTP/2).
/// Matches `php::OUTPUT_RECORD` (128 KiB) so responses up to 128 KiB arrive
/// in one record and go out with `Content-Length` without an extra copy.
pub const SMALL_BODY: usize = 128 << 10;

/// Total async grace window an empty, still-open channel waits for its sender
/// to finish before concluding that the script is streaming. Uses a single
/// cooperative Tokio deadline rather than a synchronous CPU spin loop so the
/// network reactor yields to other connections.
const END_WAIT: Duration = Duration::from_micros(200);

/// What [`collect`] found.
#[derive(Debug)]
pub enum Collected {
    /// The script ended: the whole body.
    Whole(Bytes),
    /// The script runs on (or the body outgrew the limit): what was read,
    /// and the channel to stream the rest from.
    Streaming(Bytes, mpsc::Receiver<Bytes>),
}

/// Collected output: the common case is one record, kept as it is.
enum Acc {
    One(Bytes),
    Many(Vec<u8>),
}

impl Acc {
    fn len(&self) -> usize {
        match self {
            Acc::One(b) => b.len(),
            Acc::Many(v) => v.len(),
        }
    }

    fn push(&mut self, chunk: &Bytes) {
        if chunk.is_empty() {
            return;
        }
        match self {
            Acc::One(b) if b.is_empty() => *b = chunk.clone(),
            Acc::One(b) => {
                let mut v = Vec::with_capacity(b.len() + chunk.len());
                v.extend_from_slice(b);
                v.extend_from_slice(chunk);
                *self = Acc::Many(v);
            }
            Acc::Many(v) => v.extend_from_slice(chunk),
        }
    }

    fn into_bytes(self) -> Bytes {
        match self {
            Acc::One(b) => b,
            Acc::Many(v) => Bytes::from(v),
        }
    }
}

/// Whether a response of `status` may carry a `Content-Length` of its body
/// (1xx, 204 and 304 have none).
pub fn allows_length(status: u16) -> bool {
    !(100..200).contains(&status) && status != 204 && status != 304
}

/// Reads `rx` after `first` while the script has produced no more than
/// `limit` bytes: [`Collected::Whole`] when the channel closes, otherwise
/// [`Collected::Streaming`]. With `wait_for_end` the channel is awaited to
/// its end (up to `limit`), for a client that needs the length however long
/// the script takes (HTTP/1.0).
pub async fn collect(
    mut rx: mpsc::Receiver<Bytes>,
    first: Bytes,
    limit: usize,
    wait_for_end: bool,
) -> Collected {
    let mut acc = Acc::One(first);
    let mut deadline: Option<tokio::time::Instant> = None;
    loop {
        if acc.len() > limit {
            return Collected::Streaming(acc.into_bytes(), rx);
        }
        match rx.try_recv() {
            Ok(chunk) => {
                acc.push(&chunk);
                continue;
            }
            Err(TryRecvError::Disconnected) => return Collected::Whole(acc.into_bytes()),
            Err(TryRecvError::Empty) => {}
        }
        if wait_for_end {
            match rx.recv().await {
                Some(chunk) => acc.push(&chunk),
                None => return Collected::Whole(acc.into_bytes()),
            }
            continue;
        }
        // Open and empty: yield cooperatively to Tokio up to a single bounded
        // cumulative deadline so streaming/flushing PHP endpoints can never
        // pin the `current_thread` reactor in a busy-wait loop.
        let until = *deadline.get_or_insert_with(|| tokio::time::Instant::now() + END_WAIT);
        match tokio::time::timeout_at(until, rx.recv()).await {
            Ok(Some(chunk)) => acc.push(&chunk),
            Ok(None) => return Collected::Whole(acc.into_bytes()),
            Err(_) => return Collected::Streaming(acc.into_bytes(), rx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    }

    fn b(s: &'static str) -> Bytes {
        Bytes::from_static(s.as_bytes())
    }

    #[test]
    fn a_finished_script_gives_the_whole_body() {
        rt().block_on(async {
            let (tx, rx) = mpsc::channel(4);
            tx.send(b("-two")).await.unwrap();
            tx.send(b("-three")).await.unwrap();
            drop(tx);
            match collect(rx, b("one"), 100, false).await {
                Collected::Whole(all) => assert_eq!(&all[..], b"one-two-three"),
                Collected::Streaming(..) => panic!("the script had ended"),
            }
        });
    }

    #[test]
    fn a_single_record_is_not_copied() {
        rt().block_on(async {
            let (tx, rx) = mpsc::channel(1);
            drop(tx);
            let first = Bytes::from(vec![7u8; 32]);
            let at = first.as_ptr();
            match collect(rx, first, 100, false).await {
                Collected::Whole(all) => assert_eq!(all.as_ptr(), at),
                Collected::Streaming(..) => panic!("the script had ended"),
            }
        });
    }

    #[test]
    fn a_running_script_keeps_streaming() {
        rt().block_on(async {
            let (tx, rx) = mpsc::channel(4);
            match collect(rx, b("head"), 100, false).await {
                Collected::Streaming(first, mut rx) => {
                    assert_eq!(&first[..], b"head");
                    tx.send(b("tail")).await.unwrap();
                    assert_eq!(rx.recv().await.unwrap(), b("tail"));
                }
                Collected::Whole(_) => panic!("the sender is alive"),
            }
        });
    }

    #[test]
    fn a_body_over_the_limit_streams() {
        rt().block_on(async {
            let (tx, rx) = mpsc::channel(4);
            tx.send(Bytes::from(vec![0u8; 50])).await.unwrap();
            drop(tx);
            match collect(rx, Bytes::from(vec![0u8; 80]), 100, false).await {
                Collected::Streaming(first, mut rx) => {
                    assert_eq!(first.len(), 130);
                    assert!(rx.recv().await.is_none());
                }
                Collected::Whole(_) => panic!("130 bytes are over a limit of 100"),
            }
        });
    }

    #[test]
    fn waiting_for_the_end_collects_a_slow_script() {
        rt().block_on(async {
            let (tx, rx) = mpsc::channel(4);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                tx.send(b("late")).await.unwrap();
            });
            match collect(rx, b("early-"), 100, true).await {
                Collected::Whole(all) => assert_eq!(&all[..], b"early-late"),
                Collected::Streaming(..) => panic!("waited for the end"),
            }
        });
    }

    #[test]
    fn bodiless_statuses_take_no_length() {
        assert!(allows_length(200));
        assert!(allows_length(404));
        assert!(!allows_length(204));
        assert!(!allows_length(304));
        assert!(!allows_length(101));
    }

    #[test]
    fn collect_yields_cooperatively_instead_of_busy_spinning() {
        // ASYNCBLOCK-007: while `collect` waits on an open empty channel on a
        // current_thread Tokio runtime, sibling tasks MUST be able to run.
        rt().block_on(async {
            let (tx, rx) = mpsc::channel(4);
            let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let ran_flag = ran.clone();
            let sibling = tokio::spawn(async move {
                ran_flag.store(true, std::sync::atomic::Ordering::Release);
            });
            let result = collect(rx, b("head"), 1024, false).await;
            assert!(matches!(result, Collected::Streaming(..)));
            assert!(
                ran.load(std::sync::atomic::Ordering::Acquire),
                "sibling task must run while collect awaits END_WAIT"
            );
            sibling.await.unwrap();
            drop(tx);
        });
    }
}
