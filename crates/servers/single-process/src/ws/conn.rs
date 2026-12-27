// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A WebSocket's network side: its opening handshake, which waits for the
//! `open` event's answer, and then a task on the network thread that reads
//! frames into events, writes what PHP sends, pings, and closes.
//!
//! The limits, raised from amphp's defaults (10 MiB messages, 1 MiB/s,
//! 100 frames/s), so that a stream of video frames or a game fits:
//! - messages and frames of 16 MiB at most (bigger: close 1009);
//! - 32 MiB and 2000 messages a second from one client: past that its
//!   connection is not read for the rest of the second;
//! - 64 events waiting for PHP: past that the connection is not read;
//! - a ping every 10 s; three unanswered (with the connection read) close
//!   it as lost (1006), as a client that vanished without a close does not
//!   send one;
//! - 5 s for the client's answer to a close the server sent.

use super::hub::{close_message, Conn, Event, EventKind, Hub, OpenReply, Out, OUT_QUEUE};
use bytes::Bytes;
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use php_cli_server::request::Request;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot, watch, Semaphore};
use tokio::time::{sleep_until, timeout, Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::WebSocketStream;

/// Events of one connection that may wait for PHP before it is not read.
pub const INBOX: usize = 64;
/// The largest message, and frame, a client may send.
pub const MAX_MESSAGE: usize = 16 << 20;
/// Bytes a client may send in a second before its connection is not read.
pub const BYTES_PER_SECOND: usize = 32 << 20;
/// Messages a client may send in a second before its connection is not
/// read.
pub const MESSAGES_PER_SECOND: usize = 2000;
/// How often the server pings.
pub const PING_EVERY: Duration = Duration::from_secs(10);
/// Pings without an answer after which the connection is lost.
pub const MISSED_PINGS: u32 = 3;
/// How long the client has to answer a close the server sent.
pub const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// How long the opening handshake waits for its `open` event's answer.
pub const OPEN_WAIT: Duration = Duration::from_secs(60);
/// Messages written before a flush when PHP sends faster than the client
/// reads.
const WRITE_BATCH: usize = 64;

/// What a connection reads at a time. Its read buffer is allocated at this
/// size when it opens (tungstenite's default, 128 KiB, would be most of an
/// idle connection's memory); a bigger message has its whole length
/// reserved once its header is read.
pub const READ_BUFFER: usize = 16 << 10;

/// The protocol settings of a server connection.
#[must_use]
pub fn config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(READ_BUFFER)
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE))
}

/// What the opening handshake came to.
#[derive(Debug)]
pub enum Opened {
    /// The handler accepted: the connection, the queue of what PHP sends
    /// it, and the CGI response its `open` event wrote (its headers go in
    /// the `101`).
    Accepted {
        /// The connection.
        conn: Arc<Conn>,
        /// What PHP sends it.
        out: mpsc::Receiver<Out>,
        /// The `open` event's CGI response.
        cgi: Vec<u8>,
    },
    /// The handler refused: its CGI response.
    Refused(Vec<u8>),
    /// No answer: the PHP thread failed, the wait ran out, or the server
    /// is shutting down.
    Failed,
}

/// Registers a connection for `handler` and runs its `open` event: the
/// handshake's answer. A connection refused or failed is forgotten.
pub async fn open(
    hub: &Hub,
    handler: PathBuf,
    request: Request,
    vars: Vec<(Vec<u8>, Vec<u8>)>,
    php_self: Vec<u8>,
) -> Opened {
    let (tx, out) = mpsc::channel(OUT_QUEUE);
    let conn = hub.open(handler, request, vars, php_self, tx);
    let (reply_tx, reply_rx) = oneshot::channel::<OpenReply>();
    hub.dispatch(Event::new(conn.clone(), EventKind::Open(reply_tx), None));
    match timeout(OPEN_WAIT, reply_rx).await {
        Ok(Ok(OpenReply { accept: true, cgi })) => Opened::Accepted { conn, out, cgi },
        Ok(Ok(OpenReply { cgi, .. })) => {
            hub.remove(conn.id);
            Opened::Refused(cgi)
        }
        _ => {
            hub.remove(conn.id);
            Opened::Failed
        }
    }
}

/// Why a connection ended, as its `close` event tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    /// The close code: the client's, the one the server sent, 1005 for a
    /// close without one, 1006 for a connection lost without a close.
    pub code: u16,
    /// The reason.
    pub reason: String,
}

impl Ended {
    fn new(code: u16, reason: &str) -> Ended {
        Ended {
            code,
            reason: reason.to_string(),
        }
    }

    /// A connection lost without a close (1006).
    #[must_use]
    pub fn lost() -> Ended {
        Ended::new(1006, "")
    }
}

/// The reading budget of a second.
#[derive(Debug)]
struct Rate {
    window: Instant,
    bytes: usize,
    messages: usize,
    paused: Option<Instant>,
}

impl Rate {
    fn new() -> Rate {
        Rate {
            window: Instant::now(),
            bytes: 0,
            messages: 0,
            paused: None,
        }
    }

    /// Counts a message of `len` bytes; over the budget, reading pauses
    /// until the second is over.
    fn count(&mut self, len: usize) {
        let now = Instant::now();
        if now >= self.window + Duration::from_secs(1) {
            self.window = now;
            self.bytes = 0;
            self.messages = 0;
        }
        self.bytes = self.bytes.saturating_add(len);
        self.messages += 1;
        if self.bytes > BYTES_PER_SECOND || self.messages > MESSAGES_PER_SECOND {
            self.paused = Some(self.window + Duration::from_secs(1));
        }
    }

    fn resume(&mut self) {
        self.paused = None;
        self.window = Instant::now();
        self.bytes = 0;
        self.messages = 0;
    }
}

/// Serves an accepted connection on `io` (the upgraded socket) until it
/// ends, then queues its `close` event.
pub async fn run<I>(
    io: I,
    hub: &Hub,
    conn: Arc<Conn>,
    out: mpsc::Receiver<Out>,
    stop: watch::Receiver<bool>,
) where
    I: AsyncRead + AsyncWrite + Unpin,
{
    let ws = WebSocketStream::from_raw_socket(io, Role::Server, Some(config())).await;
    let ended = serve(ws, hub, &conn, out, stop).await;
    lost(hub, conn, ended);
}

/// Queues the `close` event of `conn`.
pub fn lost(hub: &Hub, conn: Arc<Conn>, ended: Ended) {
    let kind = EventKind::Close {
        code: ended.code,
        reason: ended.reason,
    };
    hub.dispatch(Event::new(conn, kind, None));
}

/// Writes `first` and what else is queued, up to [`WRITE_BATCH`], then
/// flushes. A close among them is sent and returned: nothing after it is.
async fn write<S>(
    sink: &mut SplitSink<WebSocketStream<S>, Message>,
    first: Message,
    out: &mut mpsc::Receiver<Out>,
) -> Result<Option<Ended>, WsError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    sink.feed(first).await?;
    let mut closed = None;
    for _ in 1..WRITE_BATCH {
        match out.try_recv() {
            Ok(Out::Message(m)) => sink.feed(m).await?,
            Ok(Out::Close(code, reason)) => {
                sink.feed(close_message(code, &reason)).await?;
                closed = Some(Ended { code, reason });
                break;
            }
            Err(_) => break,
        }
    }
    sink.flush().await?;
    Ok(closed)
}

/// The connection's loop; what ended it.
// One state machine over the connection's sources: the stop signal, what
// PHP sends, the inbox, the socket, the ping clock, the rate limit and the
// close handshake's deadline.
#[allow(clippy::too_many_lines)]
async fn serve<S>(
    ws: WebSocketStream<S>,
    hub: &Hub,
    conn: &Arc<Conn>,
    mut out: mpsc::Receiver<Out>,
    mut stop: watch::Receiver<bool>,
) -> Ended
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut sink, mut stream) = ws.split();
    let inbox = Arc::new(Semaphore::new(INBOX));
    let mut permit = None;
    let mut ping = tokio::time::interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut missed = 0u32;
    let mut rate = Rate::new();
    // Once the server sent a close: until when it waits for the answer, and
    // what the close event tells unless the answer says otherwise.
    let mut closing: Option<(Instant, Ended)> = None;
    if *stop.borrow() {
        let _ = sink.send(close_message(1001, "")).await;
        closing = Some((Instant::now() + CLOSE_WAIT, Ended::new(1001, "")));
    }
    loop {
        let paused = rate.paused;
        let reading = (permit.is_some() || closing.is_some()) && paused.is_none();
        let close_by = closing.as_ref().map(|c| c.0);
        tokio::select! {
            biased;
            r = stop.changed(), if closing.is_none() => {
                // The server is shutting down (or its signal is gone, which
                // means the same).
                let _ = r;
                let _ = sink.send(close_message(1001, "")).await;
                closing = Some((Instant::now() + CLOSE_WAIT, Ended::new(1001, "")));
            }
            m = out.recv(), if closing.is_none() => match m {
                Some(Out::Message(m)) => match write(&mut sink, m, &mut out).await {
                    Ok(None) => {}
                    Ok(Some(ended)) => closing = Some((Instant::now() + CLOSE_WAIT, ended)),
                    Err(_) => return Ended::lost(),
                },
                Some(Out::Close(code, reason)) => {
                    if sink.send(close_message(code, &reason)).await.is_err() {
                        return Ended { code, reason };
                    }
                    closing = Some((Instant::now() + CLOSE_WAIT, Ended { code, reason }));
                }
                // The registry forgot the connection: nothing can reach it.
                None => return Ended::lost(),
            },
            p = inbox.clone().acquire_owned(), if permit.is_none() && closing.is_none() => {
                permit = p.ok();
            }
            m = stream.next(), if reading => {
                let Some(m) = m else {
                    return closing.map_or_else(Ended::lost, |c| c.1);
                };
                let m = match m {
                    Ok(m) => m,
                    Err(e) => {
                        if let Some((_, ended)) = closing {
                            return ended;
                        }
                        let code = match e {
                            WsError::Capacity(_) => 1009,
                            WsError::Utf8(_) => 1007,
                            // The socket closed without a close frame.
                            WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => {
                                return Ended::lost();
                            }
                            WsError::Protocol(_) | WsError::AttackAttempt => 1002,
                            _ => return Ended::lost(),
                        };
                        let _ = timeout(CLOSE_WAIT, sink.send(close_message(code, ""))).await;
                        return Ended::new(code, "");
                    }
                };
                // Any frame shows the client is there.
                missed = 0;
                let (data, binary) = match m {
                    Message::Text(t) => (Bytes::from(t), false),
                    Message::Binary(b) => (b, true),
                    Message::Close(frame) => {
                        // tungstenite queued the answer; send it.
                        let _ = timeout(CLOSE_WAIT, sink.flush()).await;
                        // A close the server began is told as it was sent;
                        // the client's answer only echoes it.
                        if let Some((_, ours)) = closing {
                            return ours;
                        }
                        return frame.map_or_else(
                            || Ended::new(1005, ""),
                            |f| Ended {
                                code: u16::from(f.code),
                                reason: f.reason.to_string(),
                            },
                        );
                    }
                    Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
                };
                if closing.is_some() {
                    continue;
                }
                rate.count(data.len());
                let kind = EventKind::Message { data, binary };
                hub.dispatch(Event::new(conn.clone(), kind, permit.take()));
            }
            _ = ping.tick(), if closing.is_none() => {
                // Not read while PHP is behind: an answer could not be seen.
                if permit.is_none() || paused.is_some() {
                    missed = 0;
                    continue;
                }
                if missed >= MISSED_PINGS {
                    return Ended::lost();
                }
                missed += 1;
                if sink.send(Message::Ping(Bytes::new())).await.is_err() {
                    return Ended::lost();
                }
            }
            () = sleep_until(paused.unwrap_or_else(Instant::now)), if paused.is_some() => {
                rate.resume();
            }
            () = sleep_until(close_by.unwrap_or_else(Instant::now)), if close_by.is_some() => {
                return closing.map_or_else(Ended::lost, |c| c.1);
            }
        }
    }
}

/// The headers of the `101` an accepted `open` event's CGI response `cgi`
/// gives: the script's, without what frames a body or belongs to the
/// connection, and with the handshake's own (`Sec-WebSocket-Accept` for
/// the client's `key`). No extension is agreed to: the script cannot add
/// one.
#[must_use]
pub fn accept_headers(head: Vec<(String, Vec<u8>)>, key: &str) -> Vec<(String, Vec<u8>)> {
    const DROPPED: [&str; 4] = [
        "content-type",
        "content-length",
        "sec-websocket-accept",
        "sec-websocket-extensions",
    ];
    let mut headers = crate::cgi::without_hop_by_hop(head);
    headers.retain(|(k, _)| !DROPPED.iter().any(|d| k.eq_ignore_ascii_case(d)));
    headers.push(("Upgrade".to_string(), b"websocket".to_vec()));
    headers.push(("Connection".to_string(), b"Upgrade".to_vec()));
    headers.push((
        "Sec-WebSocket-Accept".to_string(),
        tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes()).into_bytes(),
    ));
    headers
}

#[cfg(test)]
mod tests {
    use super::super::hub::Lifetime;
    use super::*;
    use std::sync::Mutex;
    use tokio::io::DuplexStream;
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;

    type Lanes = Arc<Mutex<Vec<mpsc::UnboundedReceiver<Event>>>>;

    fn hub() -> (Arc<Hub>, Lanes) {
        let lanes: Lanes = Arc::default();
        let keep = lanes.clone();
        let hub = Hub::new(
            1,
            Box::new(move |_: Lifetime, _, rx| keep.lock().unwrap().push(rx)),
        );
        (Arc::new(hub), lanes)
    }

    /// The next event queued for PHP, waiting for it.
    async fn event(lanes: &Lanes) -> Event {
        for _ in 0..500 {
            if let Some(e) = lanes
                .lock()
                .unwrap()
                .iter_mut()
                .find_map(|rx| rx.try_recv().ok())
            {
                return e;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("no event");
    }

    /// A served connection and the client's end of it.
    async fn connected(
        hub: &Arc<Hub>,
    ) -> (
        Arc<Conn>,
        WebSocketStream<DuplexStream>,
        watch::Sender<bool>,
        tokio::task::JoinHandle<()>,
    ) {
        let (tx, out) = mpsc::channel(OUT_QUEUE);
        let conn = hub.open(
            PathBuf::from("/ws/t.php"),
            Request::default(),
            Vec::new(),
            Vec::new(),
            tx,
        );
        let (server, client) = tokio::io::duplex(1 << 20);
        let (stop_tx, stop) = watch::channel(false);
        let h = hub.clone();
        let c = conn.clone();
        let task = tokio::spawn(async move { run(server, &h, c, out, stop).await });
        let client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        (conn, client, stop_tx, task)
    }

    #[tokio::test]
    async fn messages_become_events_and_php_sends_come_out() {
        let (hub, lanes) = hub();
        let (conn, mut client, _stop, task) = connected(&hub).await;
        client.send(Message::Text("hi".into())).await.unwrap();
        client
            .send(Message::Binary(Bytes::from_static(b"\0\x01")))
            .await
            .unwrap();
        let e = event(&lanes).await;
        assert!(
            matches!(&e.kind, EventKind::Message { data, binary: false } if &data[..] == b"hi")
        );
        assert!(e.permit.is_some(), "an event holds its place in the inbox");
        let e = event(&lanes).await;
        assert!(
            matches!(&e.kind, EventKind::Message { data, binary: true } if &data[..] == b"\0\x01")
        );
        assert!(hub.send(conn.id, Message::Text("back".into())));
        assert_eq!(
            client.next().await.unwrap().unwrap(),
            Message::Text("back".into())
        );
        client
            .send(Message::Close(Some(CloseFrame {
                code: CloseCode::Away,
                reason: "bye".into(),
            })))
            .await
            .unwrap();
        let e = event(&lanes).await;
        assert!(
            matches!(&e.kind, EventKind::Close { code: 1001, reason } if reason == "bye"),
            "{:?}",
            e.kind
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_close_from_php_is_answered_then_reported() {
        let (hub, lanes) = hub();
        let (conn, mut client, _stop, task) = connected(&hub).await;
        assert!(hub.close(conn.id, 4000, "done".to_string()));
        let m = client.next().await.unwrap().unwrap();
        assert!(
            matches!(m, Message::Close(Some(ref f)) if u16::from(f.code) == 4000 && f.reason == "done")
        );
        // The client's answer completes the handshake.
        while client.next().await.is_some() {}
        let e = event(&lanes).await;
        assert!(
            matches!(&e.kind, EventKind::Close { code: 4000, reason } if reason == "done"),
            "{:?}",
            e.kind
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn the_shutdown_closes_with_going_away() {
        let (hub, lanes) = hub();
        let (_conn, mut client, stop, task) = connected(&hub).await;
        stop.send(true).unwrap();
        let m = client.next().await.unwrap().unwrap();
        assert!(matches!(m, Message::Close(Some(ref f)) if u16::from(f.code) == 1001));
        while client.next().await.is_some() {}
        let e = event(&lanes).await;
        assert!(
            matches!(&e.kind, EventKind::Close { code: 1001, .. }),
            "{:?}",
            e.kind
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_vanished_client_is_lost() {
        let (hub, lanes) = hub();
        let (_conn, client, _stop, task) = connected(&hub).await;
        drop(client);
        let e = event(&lanes).await;
        assert!(
            matches!(&e.kind, EventKind::Close { code: 1006, .. }),
            "{:?}",
            e.kind
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_message_too_big_closes_with_1009() {
        let (hub, lanes) = hub();
        let (_conn, mut client, _stop, task) = connected(&hub).await;
        let _ = client
            .send(Message::Binary(Bytes::from(vec![0u8; MAX_MESSAGE + 1])))
            .await;
        let m = client.next().await.unwrap().unwrap();
        assert!(
            matches!(m, Message::Close(Some(ref f)) if u16::from(f.code) == 1009),
            "{m:?}"
        );
        let e = event(&lanes).await;
        assert!(
            matches!(&e.kind, EventKind::Close { code: 1009, .. }),
            "{:?}",
            e.kind
        );
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_full_inbox_stops_reading() {
        let (hub, lanes) = hub();
        let (_conn, mut client, _stop, _task) = connected(&hub).await;
        for i in 0..INBOX + 8 {
            client
                .send(Message::Text(i.to_string().into()))
                .await
                .unwrap();
        }
        let mut held = Vec::new();
        for _ in 0..INBOX {
            held.push(event(&lanes).await);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            lanes
                .lock()
                .unwrap()
                .iter_mut()
                .all(|rx| rx.try_recv().is_err()),
            "no more events while 64 wait"
        );
        held.truncate(INBOX - 1);
        let e = event(&lanes).await;
        assert!(
            matches!(&e.kind, EventKind::Message { data, .. } if &data[..] == INBOX.to_string().as_bytes())
        );
    }

    #[test]
    fn the_101_has_the_scripts_headers_and_the_handshakes() {
        let head = vec![
            ("Set-Cookie".to_string(), b"a=1".to_vec()),
            (
                "Content-type".to_string(),
                b"text/html; charset=UTF-8".to_vec(),
            ),
            ("Sec-WebSocket-Protocol".to_string(), b"chat".to_vec()),
            (
                "Sec-WebSocket-Extensions".to_string(),
                b"permessage-deflate".to_vec(),
            ),
            ("Connection".to_string(), b"close".to_vec()),
        ];
        let got = accept_headers(head, "dGhlIHNhbXBsZSBub25jZQ==");
        let names: Vec<&str> = got.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            names,
            [
                "Set-Cookie",
                "Sec-WebSocket-Protocol",
                "Upgrade",
                "Connection",
                "Sec-WebSocket-Accept"
            ]
        );
        // RFC 6455 §1.3's example.
        assert_eq!(got[4].1, b"s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }
}
