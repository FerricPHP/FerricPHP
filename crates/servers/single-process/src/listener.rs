// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Listeners and the accept loops. With several network threads the kernel
//! spreads incoming connections itself: each network thread is a runtime of
//! its own (current-thread) with a listener of its own, all bound to the
//! one address with `SO_REUSEPORT`, as nginx's `reuseport` does. A
//! connection is accepted, served and finished on one thread, so there is no
//! work stealing and no wake-up from another thread on the way. (The kernel
//! picks the listener by a hash of the connection's addresses: the spread is
//! even over many connections, not over a few.)
//!
//! `--no-reuse-port` keeps the one listener on one multi-thread runtime, in
//! which tasks move between the threads to even the load out.
//!
//! The main thread only waits for SIGINT and SIGTERM. The first one stops the
//! accepting, tells every connection to finish its request and close, and
//! gives them `grace`; a second signal ends the process at once.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::signal::unix::{signal, SignalKind};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};

/// What `--help` says about these options.
pub const USAGE: &str =
    "      --no-reuse-port       one listener on one runtime for all network threads
                            (default with more than one: a listener per thread,
                            sharing the port with SO_REUSEPORT)
      --backlog N           pending connections the kernel queues (default 1024)
      --max-conns N         maximum concurrent client connections (default 4096)
";

/// The listener options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetConfig {
    /// A listener per network thread (`SO_REUSEPORT`) when there is more
    /// than one thread.
    pub reuse_port: bool,
    /// The `listen(2)` backlog.
    pub backlog: u32,
    /// Maximum concurrent client connections accepted across all listeners.
    pub max_conns: usize,
}

impl Default for NetConfig {
    fn default() -> Self {
        NetConfig {
            reuse_port: true,
            backlog: 1024,
            max_conns: 4096,
        }
    }
}

impl NetConfig {
    /// Takes `name` (with its value from `value`) when it is one of these
    /// options; `Ok(false)` when it is not.
    ///
    /// # Errors
    /// A message for a missing or invalid value.
    pub fn option(
        &mut self,
        name: &str,
        value: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<bool, String> {
        match name {
            "--no-reuse-port" => self.reuse_port = false,
            "--backlog" => {
                let v = value()?;
                self.backlog = v
                    .parse::<u32>()
                    .ok()
                    .filter(|&n| n > 0 && i32::try_from(n).is_ok())
                    .ok_or_else(|| format!("{name} needs a positive number, got {v}"))?;
            }
            "--max-conns" => {
                let v = value()?;
                self.max_conns = v
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| format!("{name} needs a positive number, got {v}"))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// How the network threads are arranged: how many runtimes (each with a
/// listener), and how many threads each has.
///
/// With `SO_REUSEPORT`, one single-thread runtime per network thread;
/// otherwise one runtime with all of them.
pub fn layout(threads: usize, reuse_port: bool) -> (usize, usize) {
    let threads = threads.max(1);
    if reuse_port && threads > 1 {
        (threads, 1)
    } else {
        (1, threads)
    }
}

/// A listening socket on `addr`, bound with `SO_REUSEADDR`, and with
/// `SO_REUSEPORT` when `reuse_port` (the other listeners on `addr` have to
/// set it too). Call it inside a runtime.
///
/// # Errors
/// The socket, bind or listen error.
pub fn bind(addr: SocketAddr, reuse_port: bool, backlog: u32) -> std::io::Result<TcpListener> {
    let socket = if addr.is_ipv6() {
        TcpSocket::new_v6()?
    } else {
        TcpSocket::new_v4()?
    };
    socket.set_reuseaddr(true)?;
    if reuse_port {
        socket.set_reuseport(true)?;
    }
    socket.bind(addr)?;
    socket.listen(backlog)
}

/// An accepted connection, with what it needs to end with the server.
#[derive(Debug)]
pub struct Conn {
    /// The socket (`TCP_NODELAY` is set).
    pub stream: TcpStream,
    /// The client.
    pub peer: SocketAddr,
    /// The address the connection came in on.
    pub local: SocketAddr,
    /// Turns `true` when the server shuts down: finish the request, close.
    pub stop: watch::Receiver<bool>,
    /// Held until the connection ends, so the server sees the last go.
    pub done: mpsc::Sender<()>,
    /// Connection concurrency permit, released when the connection closes.
    pub permit: OwnedSemaphorePermit,
}

/// What serves a connection: it runs inside the accepting thread's runtime
/// and spawns the connection's task there.
pub type OnConn = Arc<dyn Fn(Conn) + Send + Sync>;

/// What the listeners are made from.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The address.
    pub addr: SocketAddr,
    /// The network threads.
    pub threads: usize,
    /// The listener options.
    pub net: NetConfig,
    /// The time in-flight requests get at shutdown.
    pub grace: Duration,
}

/// Binds the listeners [`serve`] takes: one per network runtime, sharing
/// the port with `SO_REUSEPORT` when there are several. Done before
/// anything else starts, so a server started as root can give root up
/// (`crate::user`) once its port is bound.
///
/// # Errors
/// The address and the bind or listen error.
pub fn bind_all(plan: &Plan) -> Result<Vec<std::net::TcpListener>, String> {
    let (runtimes, _) = layout(plan.threads, plan.net.reuse_port);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        (0..runtimes)
            .map(|_| {
                bind(plan.addr, runtimes > 1, plan.net.backlog)
                    .and_then(TcpListener::into_std)
                    .map_err(|e| format!("{}: {e}", plan.addr))
            })
            .collect()
    })
}

/// Accepts connections until `stop`, bounded by `limit`, then waits up to
/// `grace` for them to end.
async fn accept_loop(
    listener: TcpListener,
    addr: SocketAddr,
    on_conn: OnConn,
    mut stop: watch::Receiver<bool>,
    grace: Duration,
    limit: Arc<Semaphore>,
) {
    let (done_tx, mut done_rx) = mpsc::channel::<()>(1);
    loop {
        let permit = tokio::select! {
            biased;
            _ = stop.changed() => break,
            permit = limit.clone().acquire_owned() => match permit {
                Ok(p) => p,
                Err(_) => break,
            },
        };
        let (stream, peer) = tokio::select! {
            biased;
            _ = stop.changed() => break,
            accepted = listener.accept() => match accepted {
                Ok(a) => a,
                Err(e) => {
                    drop(permit);
                    eprintln!("php-server: accept: {e}");
                    // A descriptor shortage would otherwise spin.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        let local = stream.local_addr().unwrap_or(addr);
        let _ = stream.set_nodelay(true);
        on_conn(Conn {
            stream,
            peer,
            local,
            stop: stop.clone(),
            done: done_tx.clone(),
            permit,
        });
    }
    drop(listener);
    drop(done_tx);
    // `recv` returns once every connection has dropped its sender.
    if tokio::time::timeout(grace, done_rx.recv()).await.is_err() {
        eprintln!("php-server: requests still running after {grace:?}; stopping them");
    }
}

/// One network thread's runtime and listener, until `stop`.
fn network_thread(
    plan: &Plan,
    runtime_threads: usize,
    listener: std::net::TcpListener,
    on_conn: OnConn,
    stop: watch::Receiver<bool>,
    ready: &mpsc::UnboundedSender<Result<(), String>>,
    limit: Arc<Semaphore>,
) {
    let built = if runtime_threads > 1 {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(runtime_threads)
            .thread_name("php-server-net")
            .enable_all()
            .build()
    } else {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
    };
    let rt = match built {
        Ok(rt) => rt,
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    rt.block_on(async {
        let listener = match TcpListener::from_std(listener) {
            Ok(l) => l,
            Err(e) => {
                let _ = ready.send(Err(format!("{}: {e}", plan.addr)));
                return;
            }
        };
        let _ = ready.send(Ok(()));
        accept_loop(listener, plan.addr, on_conn, stop, plan.grace, limit).await;
    });
    // The tasks still running (a client that never reads) must not hold the
    // process: the grace period is over.
    rt.shutdown_timeout(Duration::from_secs(2));
}

/// Starts the network threads on `listeners` (from [`bind_all`], one per
/// runtime) and serves until SIGINT or SIGTERM; prints `banner` once every
/// network thread runs. Returns the exit status.
pub fn serve(
    plan: &Plan,
    on_conn: &OnConn,
    banner: &str,
    listeners: Vec<std::net::TcpListener>,
) -> i32 {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("php-server: {e}");
            return 1;
        }
    };
    rt.block_on(async {
        let (Ok(mut sigint), Ok(mut sigterm)) = (
            signal(SignalKind::interrupt()),
            signal(SignalKind::terminate()),
        ) else {
            eprintln!("php-server: cannot install the signal handlers");
            return 1;
        };
        let (runtimes, runtime_threads) = layout(plan.threads, plan.net.reuse_port);
        let limit = Arc::new(Semaphore::new(plan.net.max_conns.max(1)));
        let (stop_tx, stop_rx) = watch::channel(false);
        let (ready_tx, mut ready_rx) = mpsc::unbounded_channel::<Result<(), String>>();
        let (ended_tx, mut ended_rx) = mpsc::unbounded_channel::<()>();
        if listeners.len() != runtimes {
            eprintln!(
                "php-server: {} listeners for {runtimes} network runtimes",
                listeners.len()
            );
            return 1;
        }
        for (i, listener) in listeners.into_iter().enumerate() {
            let (plan, on_conn, stop, limit) = (
                plan.clone(),
                on_conn.clone(),
                stop_rx.clone(),
                limit.clone(),
            );
            let (ready, ended) = (ready_tx.clone(), ended_tx.clone());
            let spawned = std::thread::Builder::new()
                .name(format!("php-server-net-{i}"))
                .spawn(move || {
                    network_thread(
                        &plan,
                        runtime_threads,
                        listener,
                        on_conn,
                        stop,
                        &ready,
                        limit,
                    );
                    let _ = ended.send(());
                });
            if let Err(e) = spawned {
                eprintln!("php-server: cannot start a network thread: {e}");
                let _ = stop_tx.send(true);
                return 1;
            }
        }
        drop((ready_tx, ended_tx));
        for _ in 0..runtimes {
            match ready_rx.recv().await {
                Some(Ok(())) => {}
                Some(Err(e)) => {
                    eprintln!("php-server: {e}");
                    let _ = stop_tx.send(true);
                    return 1;
                }
                None => return 1,
            }
        }
        eprintln!("{banner}");
        tokio::select! {
            _ = sigint.recv() => {}
            _ = sigterm.recv() => {}
        }
        eprintln!("php-server: shutting down");
        let _ = stop_tx.send(true);
        let drained = async {
            for _ in 0..runtimes {
                if ended_rx.recv().await.is_none() {
                    break;
                }
            }
        };
        tokio::select! {
            () = drained => {}
            _ = sigint.recv() => {}
            _ = sigterm.recv() => {}
        }
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_are_arranged_by_reuse_port() {
        assert_eq!(layout(4, true), (4, 1));
        assert_eq!(layout(4, false), (1, 4));
        assert_eq!(layout(1, true), (1, 1));
        assert_eq!(layout(0, true), (1, 1));
    }

    #[test]
    fn options_are_read() {
        let mut n = NetConfig::default();
        assert!(n.reuse_port);
        assert_eq!(
            n.option("--no-reuse-port", &mut || Err(String::new())),
            Ok(true)
        );
        assert!(!n.reuse_port);
        assert_eq!(
            n.option("--backlog", &mut || Ok("4096".to_string())),
            Ok(true)
        );
        assert_eq!(n.backlog, 4096);
        assert!(n.option("--backlog", &mut || Ok("0".to_string())).is_err());
        assert!(n.option("--backlog", &mut || Ok("x".to_string())).is_err());
        assert_eq!(n.max_conns, 4096);
        assert_eq!(
            n.option("--max-conns", &mut || Ok("1024".to_string())),
            Ok(true)
        );
        assert_eq!(n.max_conns, 1024);
        assert!(n
            .option("--max-conns", &mut || Ok("0".to_string()))
            .is_err());
        assert_eq!(n.option("--other", &mut || Err(String::new())), Ok(false));
    }

    #[test]
    fn listeners_share_a_port_with_reuse_port_only() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let first = bind(SocketAddr::from(([127, 0, 0, 1], 0)), true, 16).unwrap();
            let addr = first.local_addr().unwrap();
            let second = bind(addr, true, 16).unwrap();
            assert_eq!(second.local_addr().unwrap(), addr);
            // Without the option the port is taken.
            assert!(bind(addr, false, 16).is_err());
            // Both listeners accept: connections land on one of them.
            let mut seen = 0;
            for _ in 0..20 {
                let client = tokio::spawn(TcpStream::connect(addr));
                tokio::select! {
                    r = first.accept() => { r.unwrap(); seen += 1; }
                    r = second.accept() => { r.unwrap(); seen += 1; }
                }
                client.await.unwrap().unwrap();
            }
            assert_eq!(seen, 20);
        });
    }

    #[test]
    fn the_accept_loop_hands_out_connections_and_drains() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = bind(SocketAddr::from(([127, 0, 0, 1], 0)), false, 16).unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop_tx, stop_rx) = watch::channel(false);
            let (seen_tx, mut seen_rx) = mpsc::unbounded_channel::<SocketAddr>();
            let on_conn: OnConn = Arc::new(move |conn: Conn| {
                let _ = seen_tx.send(conn.local);
                // The connection lives (holding `done` and `permit`) until it is told to stop.
                tokio::spawn(async move {
                    let mut stop = conn.stop;
                    let _done = conn.done;
                    let _permit = conn.permit;
                    let _ = stop.changed().await;
                });
            });
            let server = tokio::spawn(accept_loop(
                listener,
                addr,
                on_conn,
                stop_rx,
                Duration::from_secs(5),
                Arc::new(Semaphore::new(16)),
            ));
            let _client = TcpStream::connect(addr).await.unwrap();
            assert_eq!(seen_rx.recv().await, Some(addr));
            stop_tx.send(true).unwrap();
            // The loop ends once the connection's task has let go.
            tokio::time::timeout(Duration::from_secs(5), server)
                .await
                .unwrap()
                .unwrap();
        });
    }
}
