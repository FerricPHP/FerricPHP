// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The registry of open WebSockets, shared by the network threads and every
//! PHP thread: the connections and what is kept for each (its data, its
//! rooms), the rooms, each handler file's lifetime once known, and the
//! lanes events reach the PHP threads by.
//!
//! A connection is pinned to one lane (one PHP thread of the pool of its
//! handler's lifetime) when it opens: its events are handled one at a time,
//! in the order they came. All the connections of a persistent handler
//! share one lane, the one its path picks, so that they share its state. Any PHP thread, a page request's too, can send to
//! a connection or a room: the message goes to the connection's network
//! task through a bounded queue, and a full queue refuses it.

use bytes::Bytes;
use php_cli_server::request::Request;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, OwnedSemaphorePermit};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

/// A connection's id, as PHP sees it.
pub type ConnId = u64;

/// Messages a connection's network task may have waiting to be sent; one
/// more is refused (`php_server_ws_send()` returns `false`).
pub const OUT_QUEUE: usize = 256;

/// A handler file's lifetime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lifetime {
    /// Each event runs the handler file afresh, as a request of its own.
    PerEvent,
    /// The handler file runs once per PHP thread; its handlers stay.
    Persistent,
}

/// What a connection's network task is told to do.
#[derive(Debug)]
pub enum Out {
    /// Send this message.
    Message(Message),
    /// Close with this code and reason.
    Close(u16, String),
}

/// An open (or opening) connection, as the PHP threads and its network task
/// share it.
#[derive(Debug)]
pub struct Conn {
    /// Its id.
    pub id: ConnId,
    /// The handler file, absolute.
    pub handler: PathBuf,
    /// The opening handshake as the SAPI reads a request: each event runs
    /// as this request, so `$_SERVER`, `$_GET` and `$_COOKIE` are the
    /// handshake's.
    pub request: Request,
    /// The handshake's CGI variables.
    pub vars: Vec<(Vec<u8>, Vec<u8>)>,
    /// `$_SERVER['PHP_SELF']`.
    pub php_self: Vec<u8>,
    /// To its network task.
    out: mpsc::Sender<Out>,
    /// What PHP keeps for it (`php_server_ws_set()`).
    data: Mutex<HashMap<Vec<u8>, Vec<u8>>>,
    /// The rooms it is in.
    rooms: Mutex<HashSet<Vec<u8>>>,
    /// The lane its events go to.
    lane: Mutex<(Lifetime, usize)>,
}

/// The answer to an `open` event.
#[derive(Debug)]
pub struct OpenReply {
    /// The handler accepted the connection.
    pub accept: bool,
    /// What the handshake request wrote: a CGI response, head then body.
    pub cgi: Vec<u8>,
}

/// An event for a PHP thread.
#[derive(Debug)]
pub struct Event {
    /// The connection.
    pub conn: Arc<Conn>,
    /// What happened.
    pub kind: EventKind,
    /// The connection's place in its inbox, given back when the event has
    /// been handled: a connection with too many events waiting is not read.
    pub permit: Option<OwnedSemaphorePermit>,
    /// The event moved to the other pool once (its handler's lifetime was
    /// not the one expected): it is not moved again.
    pub moved: bool,
}

impl Event {
    /// An event of `conn`.
    #[must_use]
    pub fn new(conn: Arc<Conn>, kind: EventKind, permit: Option<OwnedSemaphorePermit>) -> Event {
        Event {
            conn,
            kind,
            permit,
            moved: false,
        }
    }
}

/// What happened to a connection.
#[derive(Debug)]
pub enum EventKind {
    /// The opening handshake: the handler decides, and the answer goes back.
    Open(oneshot::Sender<OpenReply>),
    /// A message came.
    Message {
        /// Its payload.
        data: Bytes,
        /// A binary message, not text.
        binary: bool,
    },
    /// The connection closed.
    Close {
        /// The close code (1005: none given, 1006: the connection was lost).
        code: u16,
        /// The reason.
        reason: String,
    },
}

impl EventKind {
    /// The handler's key for this event.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            EventKind::Open(_) => "open",
            EventKind::Message { .. } => "message",
            EventKind::Close { .. } => "close",
        }
    }
}

/// A PHP thread's queue. The thread starts with the first event for it
/// ([`Spawn`]): a pool's threads cost nothing until connections use them.
#[derive(Debug)]
struct Lane {
    tx: Mutex<Option<mpsc::UnboundedSender<Event>>>,
    /// Until the thread starts.
    rx: Mutex<Option<mpsc::UnboundedReceiver<Event>>>,
}

/// Starts the PHP thread of lane `index` of the `Lifetime` pool, taking its
/// events from the receiver.
pub type Spawn = Box<dyn Fn(Lifetime, usize, mpsc::UnboundedReceiver<Event>) + Send + Sync>;

/// The registry.
pub struct Hub {
    next_id: AtomicU64,
    next_lane: AtomicUsize,
    conns: Mutex<HashMap<ConnId, Arc<Conn>>>,
    rooms: Mutex<HashMap<Vec<u8>, HashSet<ConnId>>>,
    lifetimes: Mutex<HashMap<PathBuf, Lifetime>>,
    per_event: Vec<Lane>,
    persistent: Vec<Lane>,
    spawn: Spawn,
    /// PHP threads running, and the signal that one ended.
    live: Mutex<usize>,
    ended: Condvar,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub")
            .field("conns", &lock(&self.conns).len())
            .field("threads", &self.per_event.len())
            .finish_non_exhaustive()
    }
}

/// Locks `m`; a lock a panicking thread poisoned still guards good data.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

static HUB: OnceLock<Arc<Hub>> = OnceLock::new();

/// The server's registry, once WebSockets are on.
#[must_use]
pub fn hub() -> Option<&'static Arc<Hub>> {
    HUB.get()
}

/// Makes `hub` the server's registry (once).
pub fn install(hub: Arc<Hub>) {
    let _ = HUB.set(hub);
}

/// A close frame, or a plain close for code 1005 (none given).
#[must_use]
pub fn close_message(code: u16, reason: &str) -> Message {
    if code == 1005 {
        return Message::Close(None);
    }
    Message::Close(Some(CloseFrame {
        code: CloseCode::from(code),
        reason: reason.into(),
    }))
}

/// Whether PHP may close with `code` (RFC 6455 §7.4): 1000, 1001, 1003,
/// 1007 to 1011, or the 3000 to 4999 left to applications.
#[must_use]
pub fn valid_close_code(code: i64) -> bool {
    matches!(code, 1000 | 1001 | 1003 | 1007..=1011 | 3000..=4999)
}

impl Hub {
    /// A registry with `threads` PHP threads for each lifetime, started by
    /// `spawn` as events come for them.
    #[must_use]
    pub fn new(threads: usize, spawn: Spawn) -> Hub {
        let lanes = || {
            (0..threads.max(1))
                .map(|_| {
                    let (tx, rx) = mpsc::unbounded_channel();
                    Lane {
                        tx: Mutex::new(Some(tx)),
                        rx: Mutex::new(Some(rx)),
                    }
                })
                .collect()
        };
        Hub {
            next_id: AtomicU64::new(1),
            next_lane: AtomicUsize::new(0),
            conns: Mutex::new(HashMap::new()),
            rooms: Mutex::new(HashMap::new()),
            lifetimes: Mutex::new(HashMap::new()),
            per_event: lanes(),
            persistent: lanes(),
            spawn,
            live: Mutex::new(0),
            ended: Condvar::new(),
        }
    }

    fn lanes(&self, life: Lifetime) -> &[Lane] {
        match life {
            Lifetime::PerEvent => &self.per_event,
            Lifetime::Persistent => &self.persistent,
        }
    }

    /// The lane of the `life` pool for a connection to `handler`: for a
    /// persistent handler the one its file's path picks, so that all its
    /// connections share the one copy of its state; per event, the next
    /// one, round robin.
    fn pick(&self, life: Lifetime, handler: &Path) -> (Lifetime, usize) {
        let n = self.lanes(life).len().max(1);
        let i = match life {
            Lifetime::Persistent => {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                handler.hash(&mut h);
                usize::try_from(h.finish() % n as u64).unwrap_or(0)
            }
            Lifetime::PerEvent => self.next_lane.fetch_add(1, Ordering::Relaxed) % n,
        };
        (life, i)
    }

    /// A PHP thread started (it calls [`Hub::thread_ended`] when its queue
    /// has closed).
    pub fn thread_started(&self) {
        *lock(&self.live) += 1;
    }

    /// A PHP thread ended.
    pub fn thread_ended(&self) {
        let mut live = lock(&self.live);
        *live = live.saturating_sub(1);
        self.ended.notify_all();
    }

    /// Closes the PHP threads' queues and waits up to `wait` for them to
    /// handle what is queued (the close events of the connections the
    /// shutdown closed) and end.
    pub fn shutdown(&self, wait: Duration) {
        for lane in self.per_event.iter().chain(&self.persistent) {
            drop(lock(&lane.tx).take());
            drop(lock(&lane.rx).take());
        }
        let deadline = Instant::now() + wait;
        let mut live = lock(&self.live);
        while *live > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            live = self
                .ended
                .wait_timeout(live, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Registers a connection opening for `handler`, with what its events
    /// run as and the queue to its network task; it goes to a lane of the
    /// handler's lifetime (per-event until known).
    pub fn open(
        &self,
        handler: PathBuf,
        request: Request,
        vars: Vec<(Vec<u8>, Vec<u8>)>,
        php_self: Vec<u8>,
        out: mpsc::Sender<Out>,
    ) -> Arc<Conn> {
        let life = self.lifetime(&handler).unwrap_or(Lifetime::PerEvent);
        let lane = self.pick(life, &handler);
        let conn = Arc::new(Conn {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            handler,
            request,
            vars,
            php_self,
            out,
            data: Mutex::new(HashMap::new()),
            rooms: Mutex::new(HashSet::new()),
            lane: Mutex::new(lane),
        });
        lock(&self.conns).insert(conn.id, conn.clone());
        conn
    }

    /// The lifetime of `handler`, once an event has run it.
    pub fn lifetime(&self, handler: &Path) -> Option<Lifetime> {
        lock(&self.lifetimes).get(handler).copied()
    }

    /// Queues `event` for its connection's lane, starting the lane's PHP
    /// thread if it has none yet. Once the server is shutting down, the
    /// event is dropped.
    pub fn dispatch(&self, event: Event) {
        let (life, i) = *lock(&event.conn.lane);
        let Some(lane) = self.lanes(life).get(i) else {
            return;
        };
        let tx = lock(&lane.tx);
        let Some(tx) = tx.as_ref() else {
            return;
        };
        if let Some(rx) = lock(&lane.rx).take() {
            (self.spawn)(life, i, rx);
        }
        let _ = tx.send(event);
    }

    /// `event` reached a thread of the wrong lifetime: its handler's is
    /// `life`. The connection moves to a lane of that pool, for good, and
    /// the event goes there.
    pub fn relane(&self, mut event: Event, life: Lifetime) {
        self.learn(&event.conn.handler, life);
        *lock(&event.conn.lane) = self.pick(life, &event.conn.handler);
        event.moved = true;
        self.dispatch(event);
    }

    /// Records the lifetime of `handler`: its next connections go to that
    /// pool.
    pub fn learn(&self, handler: &Path, life: Lifetime) {
        lock(&self.lifetimes).insert(handler.to_path_buf(), life);
    }

    /// The connection `id`, while it is open.
    pub fn get(&self, id: ConnId) -> Option<Arc<Conn>> {
        lock(&self.conns).get(&id).cloned()
    }

    /// Forgets connection `id`: it leaves its rooms, its data goes.
    pub fn remove(&self, id: ConnId) {
        let Some(conn) = lock(&self.conns).remove(&id) else {
            return;
        };
        let rooms: Vec<Vec<u8>> = lock(&conn.rooms).drain().collect();
        let mut all = lock(&self.rooms);
        for room in rooms {
            if let Some(members) = all.get_mut(&room) {
                members.remove(&id);
                if members.is_empty() {
                    all.remove(&room);
                }
            }
        }
    }

    /// Queues `message` for connection `id`: `false` when it is not open or
    /// its queue is full.
    pub fn send(&self, id: ConnId, message: Message) -> bool {
        self.get(id)
            .is_some_and(|c| c.out.try_send(Out::Message(message)).is_ok())
    }

    /// Asks connection `id` to close: `false` when it is not open (or its
    /// queue is full).
    pub fn close(&self, id: ConnId, code: u16, reason: String) -> bool {
        self.get(id)
            .is_some_and(|c| c.out.try_send(Out::Close(code, reason)).is_ok())
    }

    /// Puts connection `id` in `room`: `false` when it is not open.
    pub fn join(&self, id: ConnId, room: &[u8]) -> bool {
        let Some(conn) = self.get(id) else {
            return false;
        };
        lock(&conn.rooms).insert(room.to_vec());
        lock(&self.rooms)
            .entry(room.to_vec())
            .or_default()
            .insert(id);
        true
    }

    /// Takes connection `id` out of `room`: `false` when it was not in it.
    pub fn leave(&self, id: ConnId, room: &[u8]) -> bool {
        let Some(conn) = self.get(id) else {
            return false;
        };
        if !lock(&conn.rooms).remove(room) {
            return false;
        }
        let mut all = lock(&self.rooms);
        if let Some(members) = all.get_mut(room) {
            members.remove(&id);
            if members.is_empty() {
                all.remove(room);
            }
        }
        true
    }

    /// The connections in `room`, in ascending order.
    pub fn members(&self, room: &[u8]) -> Vec<ConnId> {
        let mut ids: Vec<ConnId> = lock(&self.rooms)
            .get(room)
            .map(|m| m.iter().copied().collect())
            .unwrap_or_default();
        ids.sort_unstable();
        ids
    }

    /// Sends `message` to everyone in `room` but `exclude`: how many it was
    /// queued for.
    pub fn publish(&self, room: &[u8], message: &Message, exclude: &[ConnId]) -> usize {
        let ids = self.members(room);
        let conns = lock(&self.conns);
        ids.iter()
            .filter(|id| !exclude.contains(id))
            .filter_map(|id| conns.get(id))
            .filter(|c| c.out.try_send(Out::Message(message.clone())).is_ok())
            .count()
    }

    /// Keeps `value` for connection `id` under `key` (`None` removes it):
    /// `false` when it is not open.
    pub fn set(&self, id: ConnId, key: &[u8], value: Option<Vec<u8>>) -> bool {
        let Some(conn) = self.get(id) else {
            return false;
        };
        let mut data = lock(&conn.data);
        match value {
            Some(v) => {
                data.insert(key.to_vec(), v);
            }
            None => {
                data.remove(key);
            }
        }
        true
    }

    /// What is kept for connection `id` under `key`.
    pub fn get_data(&self, id: ConnId, key: &[u8]) -> Option<Vec<u8>> {
        self.get(id).and_then(|c| lock(&c.data).get(key).cloned())
    }

    /// Connections open now.
    pub fn len(&self) -> usize {
        lock(&self.conns).len()
    }

    /// No connection is open.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The receivers of the lanes whose threads were started, by pool and
    /// index.
    type Started = Arc<Mutex<Vec<(Lifetime, usize, mpsc::UnboundedReceiver<Event>)>>>;

    fn hub_with_lanes(n: usize) -> (Hub, Started) {
        let started: Started = Arc::default();
        let keep = started.clone();
        let hub = Hub::new(
            n,
            Box::new(move |life, i, rx| lock(&keep).push((life, i, rx))),
        );
        (hub, started)
    }

    /// The events queued on started lanes, as (pool, lane) pairs.
    fn queued(started: &Started) -> Vec<(Lifetime, usize)> {
        let mut got = Vec::new();
        for (life, i, rx) in lock(started).iter_mut() {
            while rx.try_recv().is_ok() {
                got.push((*life, *i));
            }
        }
        got
    }

    fn conn(hub: &Hub, file: &str) -> (Arc<Conn>, mpsc::Receiver<Out>) {
        let (tx, rx) = mpsc::channel(OUT_QUEUE);
        let c = hub.open(
            PathBuf::from(file),
            Request::default(),
            Vec::new(),
            Vec::new(),
            tx,
        );
        (c, rx)
    }

    fn text(s: &str) -> Message {
        Message::Text(s.into())
    }

    #[test]
    fn rooms_publish_to_their_members_but_the_excluded() {
        let (hub, _lanes) = hub_with_lanes(1);
        let (a, mut ra) = conn(&hub, "/ws/chat.php");
        let (b, mut rb) = conn(&hub, "/ws/chat.php");
        let (c, mut rc) = conn(&hub, "/ws/chat.php");
        assert!(hub.join(a.id, b"lobby") && hub.join(b.id, b"lobby"));
        assert!(hub.join(c.id, b"other"));
        assert_eq!(hub.members(b"lobby"), vec![a.id, b.id]);
        assert_eq!(hub.publish(b"lobby", &text("hi"), &[a.id]), 1);
        assert!(ra.try_recv().is_err());
        assert!(matches!(rb.try_recv(), Ok(Out::Message(m)) if m == text("hi")));
        assert!(rc.try_recv().is_err());
        assert!(hub.leave(b.id, b"lobby"));
        assert!(!hub.leave(b.id, b"lobby"), "not in it any more");
        assert_eq!(hub.members(b"lobby"), vec![a.id]);
        hub.remove(a.id);
        assert!(hub.members(b"lobby").is_empty(), "an empty room goes");
        assert!(
            !hub.send(a.id, text("late")),
            "a removed connection refuses"
        );
        assert_eq!(hub.len(), 2);
    }

    #[test]
    fn a_full_queue_refuses_a_message() {
        let (hub, _lanes) = hub_with_lanes(1);
        let (a, _ra) = conn(&hub, "/ws/x.php");
        for _ in 0..OUT_QUEUE {
            assert!(hub.send(a.id, text("x")));
        }
        assert!(!hub.send(a.id, text("x")));
    }

    #[test]
    fn data_is_kept_per_connection() {
        let (hub, _lanes) = hub_with_lanes(1);
        let (a, _ra) = conn(&hub, "/ws/x.php");
        let (b, _rb) = conn(&hub, "/ws/x.php");
        assert!(hub.set(a.id, b"name", Some(b"ann".to_vec())));
        assert_eq!(hub.get_data(a.id, b"name"), Some(b"ann".to_vec()));
        assert_eq!(hub.get_data(b.id, b"name"), None);
        assert!(hub.set(a.id, b"name", None));
        assert_eq!(hub.get_data(a.id, b"name"), None);
        hub.remove(b.id);
        assert!(!hub.set(b.id, b"name", Some(Vec::new())));
    }

    #[test]
    fn events_follow_their_connection_lane_and_lifetime() {
        let (hub, started) = hub_with_lanes(2);
        assert!(lock(&started).is_empty(), "no thread before an event");
        let (a, _ra) = conn(&hub, "/ws/game.php");
        let close = || EventKind::Close {
            code: 1000,
            reason: String::new(),
        };
        hub.dispatch(Event::new(a.clone(), close(), None));
        hub.dispatch(Event::new(a.clone(), close(), None));
        let got = queued(&started);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], got[1], "a connection's events share one lane");
        assert_eq!(
            got[0].0,
            Lifetime::PerEvent,
            "an unknown handler runs per event"
        );
        assert_eq!(lock(&started).len(), 1, "only that lane's thread started");
        hub.relane(Event::new(a.clone(), close(), None), Lifetime::Persistent);
        let got = queued(&started);
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].0,
            Lifetime::Persistent,
            "moved to the persistent pool"
        );
        assert_eq!(
            hub.lifetime(Path::new("/ws/game.php")),
            Some(Lifetime::Persistent)
        );
        let (b, _rb) = conn(&hub, "/ws/game.php");
        assert_eq!(lock(&b.lane).0, Lifetime::Persistent, "known from now on");
        hub.shutdown(Duration::ZERO);
        hub.dispatch(Event::new(b, close(), None));
        assert!(queued(&started).is_empty(), "dropped after the shutdown");
    }

    #[test]
    fn a_persistent_handler_keeps_all_its_connections_on_one_thread() {
        let (hub, _started) = hub_with_lanes(8);
        hub.learn(Path::new("/ws/chat.php"), Lifetime::Persistent);
        let lanes: HashSet<(Lifetime, usize)> = (0..16)
            .map(|_| *lock(&conn(&hub, "/ws/chat.php").0.lane))
            .collect();
        assert_eq!(lanes.len(), 1, "one copy of its state");
        let spread: HashSet<(Lifetime, usize)> = (0..16)
            .map(|_| *lock(&conn(&hub, "/ws/echo.php").0.lane))
            .collect();
        assert_eq!(spread.len(), 8, "per event: round robin");
    }

    #[test]
    fn the_shutdown_waits_for_the_threads_to_end() {
        let (hub, _started) = hub_with_lanes(1);
        let hub = Arc::new(hub);
        hub.thread_started();
        let h = hub.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            h.thread_ended();
        });
        let begun = Instant::now();
        hub.shutdown(Duration::from_secs(10));
        assert!(begun.elapsed() < Duration::from_secs(5));
        assert_eq!(*lock(&hub.live), 0);
        t.join().unwrap();
        hub.thread_started();
        let begun = Instant::now();
        hub.shutdown(Duration::from_millis(20));
        assert!(
            begun.elapsed() >= Duration::from_millis(20),
            "gives up after the wait"
        );
    }

    #[test]
    fn close_codes_php_may_use() {
        assert!(valid_close_code(1000) && valid_close_code(4999) && valid_close_code(1011));
        assert!(!valid_close_code(1005) && !valid_close_code(1006) && !valid_close_code(999));
        assert!(!valid_close_code(2000) && !valid_close_code(5000) && !valid_close_code(1015));
    }
}
