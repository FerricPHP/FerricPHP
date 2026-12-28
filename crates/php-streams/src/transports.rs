// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Socket transports (`main/streams/transports.c`, `xp_socket.c`).
//!
//! A minimal client side: `stream_socket_client()` for `tcp://`, `udp://`
//! and `unix://` using `std::net` / `std::os::unix::net`, with TCP's
//! asynchronous connect (`STREAM_CLIENT_ASYNC_CONNECT`). Servers and crypto
//! (`ssl://`, `tls://`) live in the extension crates.

use std::io;
#[cfg(test)]
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs, UdpSocket};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::time::{Duration, Instant};

use crate::context::ContextRef;
use crate::stream::{
    CastAs, OpFailed, OrigPath, Stream, StreamOps, StreamOption, StreamState, OPT_ERR, OPT_NOTIMPL,
    OPT_OK,
};
use crate::sys;
use crate::value::Value;

/// `stream_get_transports()` for the transports implemented here.
pub fn transports() -> Vec<&'static str> {
    vec!["tcp", "udp", "unix", "udg"]
}

#[derive(Debug)]
enum Sock {
    Tcp(TcpStream),
    Udp(UdpSocket),
    Unix(UnixStream),
    Udg(UnixDatagram),
}

impl Sock {
    fn fd(&self) -> RawFd {
        match self {
            Sock::Tcp(s) => s.as_raw_fd(),
            Sock::Udp(s) => s.as_raw_fd(),
            Sock::Unix(s) => s.as_raw_fd(),
            Sock::Udg(s) => s.as_raw_fd(),
        }
    }

    fn set_nonblocking(&self, nb: bool) -> io::Result<()> {
        match self {
            Sock::Tcp(s) => s.set_nonblocking(nb),
            Sock::Udp(s) => s.set_nonblocking(nb),
            Sock::Unix(s) => s.set_nonblocking(nb),
            Sock::Udg(s) => s.set_nonblocking(nb),
        }
    }
}

/// Socket stream ops (`php_stream_socket_ops` and friends).
#[derive(Debug)]
pub struct SocketOps {
    sock: Option<Sock>,
    label: &'static str,
    timeout: Option<Duration>,
    timed_out: bool,
    is_blocked: bool,
}

impl StreamOps for SocketOps {
    fn label(&self) -> &'static str {
        self.label
    }

    fn read(&mut self, st: &mut StreamState, buf: &mut [u8]) -> Result<usize, OpFailed> {
        let fd = self.sock.as_ref().ok_or(OpFailed)?.fd();
        sys::sock_recv(
            fd,
            buf,
            self.is_blocked,
            st.has_buffered_data,
            self.timeout,
            &mut self.timed_out,
            &mut st.eof,
        )
        .ok_or(OpFailed)
    }

    fn write(&mut self, st: &mut StreamState, buf: &[u8]) -> Result<usize, OpFailed> {
        let fd = self.sock.as_ref().ok_or(OpFailed)?.fd();
        // `php_sockop_write()`: the wait for room ends with the timeout.
        match sys::sock_send(fd, buf, self.is_blocked, self.timeout, &mut self.timed_out) {
            Ok(n) => Ok(n),
            Err(errno) => {
                st.send_failed(buf.len(), errno);
                Err(OpFailed)
            }
        }
    }

    fn close(&mut self, _st: &mut StreamState, _preserve: bool) -> i32 {
        self.sock = None;
        0
    }

    fn set_option(&mut self, st: &mut StreamState, opt: &mut StreamOption<'_>) -> i64 {
        let Some(sock) = self.sock.as_ref() else {
            return OPT_ERR;
        };
        match opt {
            StreamOption::Blocking(b) => {
                let old = i64::from(self.is_blocked);
                if sock.set_nonblocking(!*b).is_err() {
                    return OPT_ERR;
                }
                self.is_blocked = *b;
                old
            }
            StreamOption::ReadTimeout(sec, usec) => {
                let micros = sec.saturating_mul(1_000_000).saturating_add(*usec);
                self.timeout = u64::try_from(micros).ok().map(Duration::from_micros);
                self.timed_out = false;
                OPT_OK
            }
            StreamOption::MetaData(out) => {
                out.push(("timed_out".into(), Value::Bool(self.timed_out)));
                out.push(("blocked".into(), Value::Bool(self.is_blocked)));
                out.push(("eof".into(), Value::Bool(st.eof)));
                OPT_OK
            }
            _ => OPT_NOTIMPL,
        }
    }

    fn cast(&mut self, _st: &mut StreamState, _kind: CastAs, _report: bool) -> Option<RawFd> {
        self.sock.as_ref().map(Sock::fd)
    }

    fn cast_for_copy(&self) -> Option<crate::io::IoFd> {
        let fd = self.sock.as_ref().map(Sock::fd)?;
        Some(crate::io::IoFd::socket(fd, self.timeout, self.is_blocked))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A connection failure: `(errno, errstr)` as returned through
/// `stream_socket_client()`'s by-reference arguments. The VM emits
/// `Unable to connect to {remote} ({errstr})`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    /// `$error_code`.
    pub errno: i32,
    /// `$error_message`.
    pub message: String,
}

fn io_err(e: &io::Error) -> ConnectError {
    let errno = e.raw_os_error().unwrap_or(0);
    ConnectError {
        errno,
        message: if errno != 0 {
            sys::strerror(errno)
        } else {
            e.to_string()
        },
    }
}

/// `sizeof(((struct sockaddr_un *)0)->sun_path)`.
const SUN_PATH_LEN: usize = 108;

/// The address of a `unix://` socket name (`php_sockop_bind`/`connect`):
/// a leading NUL selects Linux's abstract namespace; names that do not fit
/// `sun_path` are truncated with PHP's notice.
pub fn unix_socket_addr(name: &[u8]) -> io::Result<std::os::unix::net::SocketAddr> {
    #[cfg(target_os = "linux")]
    use std::os::linux::net::SocketAddrExt;
    let abstract_ns = name.first() == Some(&0);
    let max = if abstract_ns {
        SUN_PATH_LEN
    } else {
        SUN_PATH_LEN - 1
    };
    let name = if name.len() > max {
        crate::diag::emit(
            crate::diag::Diagnostic::new(
                crate::diag::Severity::Notice,
                format!(
                    "socket path exceeded the maximum allowed length of {max} bytes and was truncated"
                ),
            )
            .with_code(crate::diag::StreamErrorCode::InvalidPath)
            .terminating(false),
        );
        &name[..max]
    } else {
        name
    };
    if abstract_ns {
        #[cfg(target_os = "linux")]
        {
            std::os::unix::net::SocketAddr::from_abstract_name(&name[1..])
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "abstract unix domain sockets are not supported on this platform",
            ))
        }
    } else {
        std::os::unix::net::SocketAddr::from_pathname(crate::util::os_path(name))
    }
}

/// `parse_port()`: `strtol()` semantics, rejecting values outside 0..=65535.
fn parse_port(p: &str) -> Option<u16> {
    let (v, _) = php_support::strtol(p.as_bytes());
    u16::try_from(v).ok()
}

/// `parse_ip_address_ex()`.
fn parse_host_port(addr: &str) -> Result<(String, u16), ConnectError> {
    let fail = |m: String| ConnectError {
        errno: 0,
        message: m,
    };
    if addr.contains('\0') {
        return Err(fail("The hostname must not contain null bytes".into()));
    }
    let b = addr.as_bytes();
    if b.first() == Some(&b'[') && b.len() > 1 {
        // memchr(str + 1, ']', len - 2): the last byte is not searched.
        let end = b[1..b.len() - 1]
            .iter()
            .position(|&c| c == b']')
            .map(|e| e + 1);
        let Some(end) = end.filter(|&e| b.get(e + 1) == Some(&b':')) else {
            return Err(fail(format!("Failed to parse IPv6 address \"{addr}\"")));
        };
        let port = parse_port(&addr[end + 2..])
            .ok_or_else(|| fail(format!("Failed to parse port of address \"{addr}\"")))?;
        return Ok((addr[1..end].to_string(), port));
    }
    let colon = b[..b.len().saturating_sub(1)]
        .iter()
        .position(|&c| c == b':');
    let Some(c) = colon else {
        return Err(fail(format!("Failed to parse address \"{addr}\"")));
    };
    let port = parse_port(&addr[c + 1..])
        .ok_or_else(|| fail(format!("Failed to parse port of address \"{addr}\"")))?;
    Ok((addr[..c].to_string(), port))
}

/// `stream_socket_client($remote, ..., $timeout)`: connects and returns a
/// socket stream. `timeout` defaults to `default_socket_timeout`.
pub fn socket_client(remote: &[u8], timeout: Option<Duration>) -> Result<Stream, ConnectError> {
    socket_client_ex(remote, timeout, false, None)
}

/// `PHP_TIMEOUT_ERROR_VALUE`.
const TIMEOUT_ERROR: i32 = libc::ETIMEDOUT;

/// `IP_BIND_ADDRESS_NO_PORT` (linux/in.h), which C sets before binding a
/// client socket so that the port is picked at `connect()`.
const IP_BIND_ADDRESS_NO_PORT: i32 = 24;

fn errno_err(errno: i32) -> ConnectError {
    ConnectError {
        errno,
        message: sys::strerror(errno),
    }
}

/// `php_network_connect_socket()` (main/network.c): `connect()` on the
/// descriptor made non-blocking, then, unless `asynchronous`, a poll for
/// the outcome bounded by `timeout` (`None` waits forever) and
/// `SO_ERROR`. An asynchronous connect that is still pending is success.
/// The descriptor is left non-blocking.
fn connect_socket(
    fd: RawFd,
    addr: &std::net::SocketAddr,
    asynchronous: bool,
    timeout: Option<Duration>,
) -> Result<(), ConnectError> {
    let _ = sys::set_blocking(fd, false);
    match sys::connect_addr(fd, addr) {
        Ok(false) => return Ok(()),
        Ok(true) if asynchronous => return Ok(()),
        Ok(true) => {}
        Err(e) => return Err(errno_err(e)),
    }
    // PHP_POLLREADABLE | POLLOUT.
    let events = libc::POLLIN | libc::POLLERR | libc::POLLHUP | libc::POLLOUT;
    let deadline = timeout.and_then(|t| Instant::now().checked_add(t));
    loop {
        // php_tvtoto_ms(): whole milliseconds, truncated.
        let ms = match (timeout, deadline) {
            (None, _) | (Some(_), None) => -1,
            (Some(_), Some(d)) => {
                i32::try_from(d.saturating_duration_since(Instant::now()).as_millis())
                    .unwrap_or(i32::MAX)
            }
        };
        match sys::poll_fds(&[(fd, events)], ms) {
            Err(libc::EINTR) => {
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    return Err(errno_err(TIMEOUT_ERROR));
                }
            }
            // C: `ret = -1` with no error code or text.
            Err(_) => {
                return Err(ConnectError {
                    errno: 0,
                    message: String::new(),
                })
            }
            Ok(r) if r.first().copied().unwrap_or(0) == 0 => {
                return Err(errno_err(TIMEOUT_ERROR));
            }
            Ok(_) => {
                return match sys::socket_error(fd) {
                    Ok(0) => Ok(()),
                    Ok(e) => Err(errno_err(e)),
                    Err(_) => Err(ConnectError {
                        errno: 0,
                        message: String::new(),
                    }),
                };
            }
        }
    }
}

/// Binds a client socket to the `bindto` context option's address before
/// it connects, warning as C does when that fails; the connection is
/// attempted either way.
fn bind_local(fd: RawFd, v6: bool, host: &str, port: u16) {
    let ip: Option<std::net::IpAddr> = if v6 {
        host.parse::<std::net::Ipv6Addr>().ok().map(Into::into)
    } else {
        host.parse::<std::net::Ipv4Addr>().ok().map(Into::into)
    };
    let Some(ip) = ip else {
        crate::diag::warning(format!("Invalid IP Address: {host}"));
        return;
    };
    sys::setsockopt_int(fd, libc::SOL_IP, IP_BIND_ADDRESS_NO_PORT, 1);
    if let Err(e) = sys::bind_addr(fd, &std::net::SocketAddr::new(ip, port)) {
        crate::diag::warning(format!(
            "Failed to bind to '{host}:{port}', system said: {}",
            sys::strerror(e)
        ));
    }
}

/// `php_network_connect_socket_to_host_ex()` (main/network.c): tries each
/// resolved address in turn with a socket of `ty` until one connects,
/// within one `timeout` for all of them. With a `bindto` address, IPv6
/// addresses are skipped for an IPv4 one, and an IPv6 (or `"0"`) one is
/// dropped for IPv4 addresses. Every attempt that fails is reported by the
/// next one; when no address could even be tried the error is empty
/// ("Unknown error").
fn connect_to_host(
    addrs: &[std::net::SocketAddr],
    ty: i32,
    asynchronous: bool,
    timeout: Option<Duration>,
    bindto: Option<(&str, u16)>,
) -> Result<std::os::fd::OwnedFd, ConnectError> {
    let deadline = timeout.and_then(|t| Instant::now().checked_add(t));
    let mut bindto = bindto;
    let mut error = ConnectError {
        errno: 0,
        message: String::new(),
    };
    for a in addrs {
        if let Some((h, _)) = bindto {
            if a.is_ipv6() && !h.contains(':') {
                // Expect an IPv4 address: skip to the next.
                continue;
            }
            if !a.is_ipv6() && (h.contains(':') || h == "0") {
                // An IPv4 socket cannot bind to an IPv6 address.
                bindto = None;
            }
        }
        let Ok(fd) = sys::ip_socket(a, ty) else {
            continue;
        };
        if let Some((h, p)) = bindto {
            bind_local(fd.as_raw_fd(), a.is_ipv6(), h, p);
        }
        let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
        match connect_socket(fd.as_raw_fd(), a, asynchronous, left.or(timeout)) {
            Ok(()) => return Ok(fd),
            Err(e) => error = e,
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            // Time limit expired: no further attempts.
            break;
        }
    }
    Err(error)
}

/// The `socket` context option `bindto` (`php_tcp_sockop_connect()`):
/// `host:port` or `[host6]:port`; one that does not parse is ignored.
///
/// # Errors
/// A value that is not a string fails the connect.
fn bindto_option(ctx: Option<&ContextRef>) -> Result<Option<(String, u16)>, ConnectError> {
    let Some(ctx) = ctx else {
        return Ok(None);
    };
    match ctx.get("socket", "bindto") {
        None => Ok(None),
        Some(Value::Str(b)) => Ok(parse_host_port(&String::from_utf8_lossy(&b)).ok()),
        Some(_) => Err(ConnectError {
            errno: 0,
            message: "local_addr context option is not a string.".into(),
        }),
    }
}

/// [`socket_client`] with C's connect options: `asynchronous` is
/// `STREAM_CLIENT_ASYNC_CONNECT` (`STREAM_XPORT_OP_CONNECT_ASYNC`,
/// `main/streams/xp_socket.c`), where a TCP connection is started but not
/// waited for and `timeout` does not apply; `ctx` supplies the `socket`
/// option `bindto` for `tcp://` and `udp://`.
///
/// The stream is a blocking one, as in C. C leaves an asynchronously
/// connected descriptor non-blocking and makes a blocking stream's reads
/// and writes wait with `poll()`; these socket ops rely on the descriptor's
/// mode instead, so it is put back into blocking mode: a pending
/// connection carries on in the background, and a blocking `send()` waits
/// for it as C's `poll()` would.
pub fn socket_client_ex(
    remote: &[u8],
    timeout: Option<Duration>,
    asynchronous: bool,
    ctx: Option<&ContextRef>,
) -> Result<Stream, ConnectError> {
    let remote_s = String::from_utf8_lossy(remote).into_owned();
    let n = crate::wrapper::scheme_len(remote);
    let (proto, name) = if remote.get(n..n + 3) == Some(b"://") && n > 1 {
        (&remote_s[..n], &remote_s[n + 3..])
    } else {
        ("tcp", remote_s.as_str())
    };
    let default_secs = crate::state::with_settings(|s| s.default_socket_timeout);
    let default_timeout = u64::try_from(default_secs).ok().map(Duration::from_secs);
    let connect_timeout = timeout.or(default_timeout);
    let (sock, label) = match proto {
        "tcp" | "udp" => {
            let (host, port) = parse_host_port(name)?;
            let bindto = bindto_option(ctx)?;
            let addrs: Vec<_> = (host.as_str(), port)
                .to_socket_addrs()
                .map_err(|e| {
                    // `gai_strerror()` text, without std's prefix.
                    let e = e.to_string();
                    let reason = e
                        .strip_prefix("failed to lookup address information: ")
                        .unwrap_or(&e);
                    let message = format!(
                        "php_network_getaddresses: getaddrinfo for {host} failed: {reason}"
                    );
                    // php_network_getaddresses() also warns directly.
                    crate::diag::warning(message.clone());
                    ConnectError { errno: 0, message }
                })?
                .collect();
            let bindto = bindto.as_ref().map(|(h, p)| (h.as_str(), *p));
            let ty = if proto == "tcp" {
                libc::SOCK_STREAM
            } else {
                libc::SOCK_DGRAM
            };
            let fd = connect_to_host(&addrs, ty, asynchronous, connect_timeout, bindto)?;
            let _ = sys::set_blocking(fd.as_raw_fd(), true);
            if proto == "tcp" {
                (Sock::Tcp(TcpStream::from(fd)), "tcp_socket")
            } else {
                (Sock::Udp(UdpSocket::from(fd)), "udp_socket")
            }
        }
        "unix" => {
            let raw = if remote.get(n..n + 3) == Some(b"://") {
                &remote[n + 3..]
            } else {
                remote
            };
            let addr = unix_socket_addr(raw).map_err(|e| io_err(&e))?;
            (
                Sock::Unix(UnixStream::connect_addr(&addr).map_err(|e| io_err(&e))?),
                "unix_socket",
            )
        }
        "udg" => {
            let addr = unix_socket_addr(&remote[n + 3..]).map_err(|e| io_err(&e))?;
            let s = UnixDatagram::unbound().map_err(|e| io_err(&e))?;
            s.connect_addr(&addr).map_err(|e| io_err(&e))?;
            (Sock::Udg(s), "udg_socket")
        }
        other => {
            let shown: String = other.chars().take(31).collect();
            return Err(ConnectError {
                errno: 0,
                message: format!(
                    "Unable to find the socket transport \"{shown}\" - did you forget to enable it when you configured PHP?"
                ),
            });
        }
    };
    let ops = SocketOps {
        sock: Some(sock),
        label,
        timeout: default_timeout,
        timed_out: false,
        is_blocked: true,
    };
    let mut s = Stream::new(Box::new(ops), "r+");
    s.add_flags(crate::stream::flags::NO_SEEK);
    s.position = 0;
    s.orig_path = Some(OrigPath::new(remote));
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::os::fd::FromRawFd;

    #[test]
    fn tcp_roundtrip_and_short_reads() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut b = [0u8; 4];
            c.read_exact(&mut b).unwrap();
            c.write_all(b"pong").unwrap();
        });
        let mut s = socket_client(format!("tcp://127.0.0.1:{port}").as_bytes(), None).unwrap();
        assert_eq!(s.ops_label(), "tcp_socket");
        s.write(b"ping").unwrap();
        // socket reads are not greedy: fread returns what is available
        let got = s.read_vec(100).unwrap();
        assert!(!got.is_empty() && b"pong".starts_with(&got));
        t.join().unwrap();
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), Value::Bool(false)));
        assert!(!s.is_seekable());
    }

    #[test]
    fn connect_errors() {
        let e = socket_client(b"tcp://127.0.0.1:1", Some(Duration::from_secs(1))).unwrap_err();
        assert_eq!(e.errno, libc::ECONNREFUSED);
        assert_eq!(e.message, "Connection refused");
        let e = socket_client(b"foo://x", None).unwrap_err();
        assert_eq!(
            e.message,
            "Unable to find the socket transport \"foo\" - did you forget to enable it when you configured PHP?"
        );
        let e = socket_client(b"unix:///nonexist-php-streams", None).unwrap_err();
        assert_eq!(
            (e.errno, e.message.as_str()),
            (2, "No such file or directory")
        );
        let e = socket_client(b"tcp://localhost", None).unwrap_err();
        assert_eq!(e.message, "Failed to parse address \"localhost\"");
    }

    /// `STREAM_CLIENT_ASYNC_CONNECT` alone still connects (C's
    /// `php_stream_xport_create()` connects for `STREAM_XPORT_CONNECT` or
    /// `STREAM_XPORT_CONNECT_ASYNC`); the socket becomes writable once the
    /// connection is up, and then carries data both ways.
    #[test]
    fn async_connect_connects() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let mut s = socket_client_ex(
            format!("tcp://127.0.0.1:{port}").as_bytes(),
            Some(Duration::from_secs(5)),
            true,
            None,
        )
        .unwrap();
        assert_eq!(s.ops_label(), "tcp_socket");
        let fd = s.cast(CastAs::FdForSelect, false).unwrap();
        let ready = sys::poll_fds(&[(fd, libc::POLLOUT)], 5000).unwrap();
        assert_ne!(ready[0] & libc::POLLOUT, 0);
        let (mut c, _) = l.accept().unwrap();
        assert_eq!(s.write(b"ping").unwrap(), 4);
        let mut b = [0u8; 4];
        c.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"ping");
        c.write_all(b"pong").unwrap();
        let got = s.read_vec(100).unwrap();
        assert!(!got.is_empty() && b"pong".starts_with(&got));
        // The stream is a blocking one, as in C (`"blocked" => true`).
        let meta = s.meta_data();
        assert_eq!(meta[1], ("blocked".to_string(), Value::Bool(true)));
    }

    /// A refused asynchronous connect is reported by the socket (readable
    /// and writable, with the error pending), not by the connect.
    #[test]
    fn async_connect_refused_later() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        match socket_client_ex(
            format!("tcp://127.0.0.1:{port}").as_bytes(),
            None,
            true,
            None,
        ) {
            Ok(mut s) => {
                let fd = s.cast(CastAs::FdForSelect, false).unwrap();
                let ready = sys::poll_fds(&[(fd, libc::POLLOUT)], 5000).unwrap();
                assert_ne!(
                    ready[0] & (libc::POLLOUT | libc::POLLERR | libc::POLLHUP),
                    0
                );
            }
            // Loopback may refuse at once, as C's connect() would see.
            Err(e) => assert_eq!(e.errno, libc::ECONNREFUSED),
        }
    }

    fn bindto(v: &Value) -> ContextRef {
        let c = crate::context::StreamContext::new();
        c.set("socket", "bindto", v);
        c.shared()
    }

    fn local_ip(s: &mut Stream) -> std::net::IpAddr {
        let fd = s.cast(CastAs::FdForSelect, false).unwrap();
        // SAFETY: test-only borrow of the stream's descriptor; `forget`
        // keeps it open.
        let sock = unsafe { std::net::TcpStream::from_raw_fd(fd) };
        let ip = sock.local_addr().unwrap().ip();
        std::mem::forget(sock);
        ip
    }

    /// `socket` `bindto` binds the client before it connects (php8.5:
    /// `stream_socket_get_name($c, false)` is the bound address).
    #[test]
    fn bindto_binds_the_client() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let ctx = bindto(&Value::Str(b"127.0.0.2:0".to_vec()));
        let remote = format!("tcp://127.0.0.1:{port}");
        let mut s = socket_client_ex(remote.as_bytes(), None, false, Some(&ctx)).unwrap();
        assert_eq!(local_ip(&mut s).to_string(), "127.0.0.2");
        // An address that does not parse is ignored.
        let ctx = bindto(&Value::Str(b"bogus".to_vec()));
        assert!(socket_client_ex(remote.as_bytes(), None, false, Some(&ctx)).is_ok());
        // One that is not an address of this host warns, and the connect
        // goes ahead.
        let ctx = bindto(&Value::Str(b"128.0.0.1:0".to_vec()));
        assert!(socket_client_ex(remote.as_bytes(), None, false, Some(&ctx)).is_ok());
    }

    /// php8.5: `Unable to connect to tcp://..:1 (local_addr context option
    /// is not a string.)` with `$error_code` 0; an IPv4 `bindto` skips the
    /// IPv6 addresses, and none left is "Unknown error" (an empty text).
    #[test]
    fn bindto_errors() {
        let ctx = bindto(&Value::Int(5));
        let e = socket_client_ex(b"tcp://127.0.0.1:1", None, false, Some(&ctx)).unwrap_err();
        assert_eq!(
            (e.errno, e.message.as_str()),
            (0, "local_addr context option is not a string.")
        );
        let ctx = bindto(&Value::Str(b"127.0.0.1:0".to_vec()));
        let e = socket_client_ex(b"tcp://[::1]:1", None, false, Some(&ctx)).unwrap_err();
        assert_eq!((e.errno, e.message.as_str()), (0, ""));
    }

    /// A timed-out connect is `ETIMEDOUT`, "Connection timed out", as C's
    /// `PHP_TIMEOUT_ERROR_VALUE` (php8.5: `$error_code` 110).
    #[test]
    fn timeout_error_text() {
        let e = errno_err(TIMEOUT_ERROR);
        assert_eq!((e.errno, e.message.as_str()), (110, "Connection timed out"));
    }

    /// A zero timeout polls once (C: `php_pollfd_for()` with 0): a loopback
    /// connection is up by then (php8.5 connects).
    #[test]
    fn zero_timeout_loopback_connects() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let remote = format!("tcp://127.0.0.1:{port}");
        assert!(socket_client_ex(remote.as_bytes(), Some(Duration::ZERO), false, None).is_ok());
    }

    #[test]
    fn read_timeout() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let mut s = socket_client(format!("127.0.0.1:{port}").as_bytes(), None).unwrap();
        let _c = l.accept().unwrap();
        assert!(crate::file::stream_set_timeout(&mut s, 0, 50_000));
        assert!(s.read_vec(10).is_none());
        let meta = s.meta_data();
        assert_eq!(meta[0].1, Value::Bool(true));
    }

    /// php8.5: after `stream_set_timeout($s, 0, 0)` with nothing to read,
    /// `fread()` returns `""` immediately with `timed_out = false` and
    /// `eof = false`; `(0, 500)` times out with `false` and `timed_out = true`;
    /// a non-blocking read after a timeout leaves `timed_out = true`.
    #[test]
    fn zero_read_timeout_returns_empty_without_timing_out() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let mut s = socket_client(format!("127.0.0.1:{port}").as_bytes(), None).unwrap();
        let (mut peer, _) = l.accept().unwrap();
        // Keep a safety writer so a regression that blocks forever fails
        // instead of hanging the test runner.
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            let _ = peer.write_all(b"late");
            std::thread::sleep(Duration::from_millis(250));
            peer
        });

        assert!(crate::file::stream_set_timeout(&mut s, 0, 0));
        assert_eq!(s.read_vec(10), Some(Vec::new()));
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), Value::Bool(false)));
        assert_eq!(meta[2], ("eof".to_string(), Value::Bool(false)));

        // Non-zero sub-millisecond timeout polls with 0ms and sets timed_out.
        assert!(crate::file::stream_set_timeout(&mut s, 0, 500));
        assert_eq!(s.read_vec(10), None);
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), Value::Bool(true)));
        assert_eq!(meta[2], ("eof".to_string(), Value::Bool(false)));

        // Switching to non-blocking and reading does not clear timed_out.
        assert!(crate::file::stream_set_blocking(&mut s, false));
        assert_eq!(s.read_vec(10), Some(Vec::new()));
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), Value::Bool(true)));

        let peer = writer.join().unwrap();
        assert!(crate::file::stream_set_blocking(&mut s, true));
        assert!(crate::file::stream_set_timeout(&mut s, 0, 0));
        assert_eq!(s.read_vec(10), Some(b"late".to_vec()));
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), Value::Bool(false)));
        assert_eq!(meta[2], ("eof".to_string(), Value::Bool(false)));

        drop(peer);
        assert_eq!(s.read_vec(10), Some(Vec::new()));
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), Value::Bool(false)));
        assert_eq!(meta[2], ("eof".to_string(), Value::Bool(true)));
    }
}
