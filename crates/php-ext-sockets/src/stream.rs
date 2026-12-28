// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The socket stream `socket_export_stream()` creates
//! (`php_stream_sock_open_from_socket()` / the transport's socket ops).

use std::os::fd::RawFd;
use std::time::Duration;

use php_streams::stream::{
    flags, CastAs, OpFailed, Stream, StreamOps, StreamOption, StreamState, OPT_ERR, OPT_NOTIMPL,
    OPT_OK,
};
use php_streams::value::Value as SValue;

/// `php_netstream_data_t` over a descriptor the `Socket` object shares:
/// closing the stream closes the descriptor.
#[derive(Debug)]
pub(crate) struct SocketStreamOps {
    fd: RawFd,
    label: &'static str,
    timeout: Option<Duration>,
    timed_out: bool,
    blocked: bool,
}

/// A stream for `fd`; `protocol` is the library's
/// [`php_sockets::Socket::export_protocol`].
pub(crate) fn socket_stream(
    fd: RawFd,
    protocol: Option<&str>,
    blocked: bool,
    timeout_secs: i64,
) -> Stream {
    let label = match protocol {
        // The tcp transport is OpenSSL's once that extension is loaded
        // (`php_openssl_ssl_socket_factory` registers itself for "tcp").
        Some("tcp://") => "tcp_socket/ssl",
        Some("udp://") => "udp_socket",
        Some("unix://") => "unix_socket",
        Some("udg://") => "udg_socket",
        _ => "generic_socket",
    };
    let ops = SocketStreamOps {
        fd,
        label,
        timeout: u64::try_from(timeout_secs).ok().map(Duration::from_secs),
        timed_out: false,
        blocked,
    };
    let mut s = Stream::new(Box::new(ops), "r+");
    s.add_flags(flags::NO_SEEK);
    // `php_stream_xport_create(protocol, ...)` is given the protocol and
    // nothing else, and that name is the stream's `orig_path`: the `uri` of
    // `stream_get_meta_data()` ("udp://", "unix://"). A stream made by the
    // fallback (`php_stream_sock_open_from_socket`) has none.
    if let Some(protocol) = protocol {
        s.orig_path = Some(protocol.as_bytes().into());
    }
    s
}

impl StreamOps for SocketStreamOps {
    fn label(&self) -> &'static str {
        self.label
    }

    fn read(&mut self, st: &mut StreamState, buf: &mut [u8]) -> Result<usize, OpFailed> {
        if self.fd < 0 {
            return Err(OpFailed);
        }
        php_streams::sys::sock_recv(
            self.fd,
            buf,
            self.blocked,
            st.has_buffered_data,
            self.timeout,
            &mut self.timed_out,
            &mut st.eof,
        )
        .ok_or(OpFailed)
    }

    fn can_write(&self) -> bool {
        true
    }

    fn write(&mut self, st: &mut StreamState, buf: &[u8]) -> Result<usize, OpFailed> {
        if self.fd < 0 {
            return Err(OpFailed);
        }
        match php_streams::sys::sock_send(
            self.fd,
            buf,
            self.blocked,
            self.timeout,
            &mut self.timed_out,
        ) {
            Ok(n) => Ok(n),
            Err(errno) => {
                // `php_sockop_write()`'s warning.
                st.send_failed(buf.len(), errno);
                Err(OpFailed)
            }
        }
    }

    fn close(&mut self, _st: &mut StreamState, preserve: bool) -> i32 {
        if self.fd >= 0 && !preserve {
            // SAFETY: the descriptor belongs to this stream (the Socket
            // object was marked stream-owned when the stream was created).
            unsafe { libc::close(self.fd) };
        }
        self.fd = -1;
        0
    }

    fn set_option(&mut self, st: &mut StreamState, opt: &mut StreamOption<'_>) -> i64 {
        if self.fd < 0 {
            return OPT_ERR;
        }
        match opt {
            StreamOption::Blocking(b) => {
                let old = i64::from(self.blocked);
                if php_streams::sys::set_blocking(self.fd, *b).is_err() {
                    return OPT_ERR;
                }
                self.blocked = *b;
                old
            }
            StreamOption::ReadTimeout(sec, usec) => {
                let micros = sec.saturating_mul(1_000_000).saturating_add(*usec);
                self.timeout = u64::try_from(micros).ok().map(Duration::from_micros);
                self.timed_out = false;
                OPT_OK
            }
            StreamOption::MetaData(out) => {
                out.push(("timed_out".into(), SValue::Bool(self.timed_out)));
                out.push(("blocked".into(), SValue::Bool(self.blocked)));
                out.push(("eof".into(), SValue::Bool(st.eof)));
                OPT_OK
            }
            _ => OPT_NOTIMPL,
        }
    }

    fn cast(&mut self, _st: &mut StreamState, _kind: CastAs, _report: bool) -> Option<RawFd> {
        (self.fd >= 0).then_some(self.fd)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::UnixStream;

    /// php8.5: `socket_export_stream()` with `stream_set_timeout($s, 0, 0)`
    /// returns `""` with `timed_out = false`; `(0, 500)` returns `false` with
    /// `timed_out = true`; a partial read returns immediately without waiting.
    #[test]
    fn exported_socket_zero_and_positive_read_timeouts() {
        let (a, mut b) = UnixStream::pair().unwrap();
        let mut s = socket_stream(a.into_raw_fd(), Some("unix://"), true, 60);

        assert!(php_streams::file::stream_set_timeout(&mut s, 0, 0));
        assert_eq!(s.read_vec(10), Some(Vec::new()));
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), SValue::Bool(false)));
        assert_eq!(meta[2], ("eof".to_string(), SValue::Bool(false)));

        assert!(php_streams::file::stream_set_timeout(&mut s, 0, 500));
        assert_eq!(s.read_vec(10), None);
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), SValue::Bool(true)));
        assert_eq!(meta[2], ("eof".to_string(), SValue::Bool(false)));

        // Partial read with a long timeout does not stall on the supplemental read.
        assert!(php_streams::file::stream_set_timeout(&mut s, 5, 0));
        b.write_all(b"hi").unwrap();
        let t0 = std::time::Instant::now();
        assert_eq!(s.read_vec(10), Some(b"hi".to_vec()));
        assert!(t0.elapsed() < Duration::from_secs(1));
        let meta = s.meta_data();
        assert_eq!(meta[0], ("timed_out".to_string(), SValue::Bool(false)));
        assert_eq!(meta[2], ("eof".to_string(), SValue::Bool(false)));
    }
}
