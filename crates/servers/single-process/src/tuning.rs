// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Protocol tuning: HTTP/2 flow control, stream and frame limits, and
//! HTTP/1 buffering and pipelining, as options for hyper's connection
//! builder. An unset option leaves hyper's default.

use hyper_util::rt::{TokioExecutor, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use std::time::Duration;

/// What `--help` says about these options.
pub const USAGE: &str =
    "      --h2-stream-window BYTES  HTTP/2 initial window of a stream (hyper's default;
                            a larger one speeds large uploads on a slow path)
      --h2-conn-window BYTES    HTTP/2 initial window of a connection
      --h2-adaptive-window  size HTTP/2 windows from measured bandwidth (BDP);
                            overrides the two window options
      --h2-max-streams N    concurrent HTTP/2 streams per connection (hyper's
                            default 200)
      --h2-max-frame BYTES  largest HTTP/2 frame accepted (16384..16777215)
      --h2-max-send-buf BYTES  HTTP/2 data buffered per stream for sending
      --h2-max-header-list BYTES  largest HTTP/2 header list accepted
      --h2-ping SEC         seconds between HTTP/2 keep-alive pings (default 30;
                            0 turns them off)
      --h2-idle-timeout SEC seconds an HTTP/2 connection may have no stream open
                            before it is closed (default 75; 0: never)
      --h1-max-buf BYTES    HTTP/1 read buffer limit (at least 8192; also bounds
                            the request head)
      --h1-max-headers N    most headers in an HTTP/1 request (hyper's default 100)
      --h1-pipeline-flush   HTTP/1: flush pipelined responses together (fewer
                            writes for clients that pipeline)
";

/// The tuning options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tuning {
    /// `--h2-stream-window`.
    pub h2_stream_window: Option<u32>,
    /// `--h2-conn-window`.
    pub h2_conn_window: Option<u32>,
    /// `--h2-adaptive-window`.
    pub h2_adaptive_window: bool,
    /// `--h2-max-streams`.
    pub h2_max_streams: Option<u32>,
    /// `--h2-max-frame`.
    pub h2_max_frame: Option<u32>,
    /// `--h2-max-send-buf`.
    pub h2_max_send_buf: Option<usize>,
    /// `--h2-max-header-list`.
    pub h2_max_header_list: Option<u32>,
    /// `--h2-ping`: seconds between keep-alive pings; 0 for none.
    pub h2_ping_secs: u64,
    /// `--h2-idle-timeout`: seconds a connection may have no stream open
    /// ([`crate::idle`]); 0 for no limit.
    pub h2_idle_secs: u64,
    /// `--h1-max-buf`.
    pub h1_max_buf: Option<usize>,
    /// `--h1-max-headers`.
    pub h1_max_headers: Option<usize>,
    /// `--h1-pipeline-flush`.
    pub h1_pipeline_flush: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            h2_stream_window: None,
            h2_conn_window: None,
            h2_adaptive_window: false,
            h2_max_streams: None,
            h2_max_frame: None,
            h2_max_send_buf: None,
            h2_max_header_list: None,
            h2_ping_secs: 30,
            h2_idle_secs: 75,
            h1_max_buf: None,
            h1_max_headers: None,
            h1_pipeline_flush: false,
        }
    }
}

/// hyper (and RFC 9113) refuse a read buffer under this.
const MIN_H1_BUF: usize = 8192;

/// A byte count: digits with an optional `K`, `M` or `G` suffix (powers of
/// 1024), or a plain number.
///
/// # Errors
/// A message when `v` is no such number or overflows.
pub fn parse_size(name: &str, v: &str) -> Result<u64, String> {
    let bad = || format!("{name} needs a size (bytes, or with a K, M or G suffix), got {v}");
    let v = v.trim();
    let (digits, shift) = match v.chars().last().map(|c| c.to_ascii_uppercase()) {
        Some('K') => (&v[..v.len() - 1], 10),
        Some('M') => (&v[..v.len() - 1], 20),
        Some('G') => (&v[..v.len() - 1], 30),
        _ => (v, 0),
    };
    let n: u64 = digits.trim().parse().map_err(|_| bad())?;
    n.checked_mul(1u64 << shift).ok_or_else(bad)
}

fn bounded_u32(name: &str, v: &str, min: u32, max: u32) -> Result<u32, String> {
    let n = parse_size(name, v)?;
    u32::try_from(n)
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("{name} must be between {min} and {max}, got {v}"))
}

impl Tuning {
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
        const MAX_WINDOW: u32 = 0x7fff_ffff;
        match name {
            "--h2-stream-window" => {
                self.h2_stream_window = Some(bounded_u32(name, &value()?, 1, MAX_WINDOW)?);
            }
            "--h2-conn-window" => {
                self.h2_conn_window = Some(bounded_u32(name, &value()?, 1, MAX_WINDOW)?);
            }
            "--h2-adaptive-window" => self.h2_adaptive_window = true,
            "--h2-max-streams" => {
                self.h2_max_streams = Some(bounded_u32(name, &value()?, 1, u32::MAX)?);
            }
            "--h2-max-frame" => {
                self.h2_max_frame = Some(bounded_u32(name, &value()?, 16_384, 16_777_215)?);
            }
            "--h2-max-send-buf" => {
                let n = parse_size(name, &value()?)?;
                self.h2_max_send_buf = Some(
                    usize::try_from(n)
                        .ok()
                        .filter(|&n| n > 0 && u32::try_from(n).is_ok())
                        .ok_or_else(|| format!("{name} must be between 1 and {}", u32::MAX))?,
                );
            }
            "--h2-max-header-list" => {
                self.h2_max_header_list = Some(bounded_u32(name, &value()?, 1, u32::MAX)?);
            }
            "--h2-ping" => {
                let v = value()?;
                self.h2_ping_secs = v
                    .parse()
                    .map_err(|_| format!("{name} needs a number of seconds, got {v}"))?;
            }
            "--h2-idle-timeout" => {
                let v = value()?;
                self.h2_idle_secs = v
                    .parse()
                    .map_err(|_| format!("{name} needs a number of seconds, got {v}"))?;
            }
            "--h1-max-buf" => {
                let n = parse_size(name, &value()?)?;
                self.h1_max_buf = Some(
                    usize::try_from(n)
                        .ok()
                        .filter(|&n| n >= MIN_H1_BUF)
                        .ok_or_else(|| format!("{name} must be at least {MIN_H1_BUF}"))?,
                );
            }
            "--h1-max-headers" => {
                let v = value()?;
                self.h1_max_headers = Some(
                    v.parse::<usize>()
                        .ok()
                        .filter(|&n| n > 0)
                        .ok_or_else(|| format!("{name} needs a positive number, got {v}"))?,
                );
            }
            "--h1-pipeline-flush" => self.h1_pipeline_flush = true,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The connection builder for one connection: HTTP/1.x and HTTP/2
    /// detected from the first bytes, with these options. `header_timeout`
    /// drops a client slow to send its request head.
    pub fn builder(&self, header_timeout: Duration) -> Builder<TokioExecutor> {
        let mut builder = Builder::new(TokioExecutor::new());
        // Body buffers are written as they are (no copy into hyper's
        // buffer), which `sendfile` needs to see them. The timer lets a
        // client that is slow to send its request head be dropped.
        {
            let mut h1 = builder.http1();
            h1.timer(TokioTimer::new())
                .header_read_timeout(header_timeout)
                .writev(true)
                .pipeline_flush(self.h1_pipeline_flush);
            if let Some(n) = self.h1_max_buf {
                h1.max_buf_size(n);
            }
            if let Some(n) = self.h1_max_headers {
                h1.max_headers(n);
            }
        }
        let mut h2 = builder.http2();
        h2.timer(TokioTimer::new()).keep_alive_interval(
            (self.h2_ping_secs > 0).then_some(Duration::from_secs(self.h2_ping_secs)),
        );
        if let Some(n) = self.h2_stream_window {
            h2.initial_stream_window_size(n);
        }
        if let Some(n) = self.h2_conn_window {
            h2.initial_connection_window_size(n);
        }
        if self.h2_adaptive_window {
            h2.adaptive_window(true);
        }
        if let Some(n) = self.h2_max_streams {
            h2.max_concurrent_streams(n);
        }
        if let Some(n) = self.h2_max_frame {
            h2.max_frame_size(n);
        }
        if let Some(n) = self.h2_max_send_buf {
            h2.max_send_buf_size(n);
        }
        if let Some(n) = self.h2_max_header_list {
            h2.max_header_list_size(n);
        }
        builder
    }

    /// Standalone HTTP/1.x connection builder used after timed protocol
    /// detection (so slowloris clients cannot stall inside `auto::Builder`'s
    /// untimed `ReadVersion`).
    pub fn http1_builder(&self, header_timeout: Duration) -> hyper::server::conn::http1::Builder {
        let mut h1 = hyper::server::conn::http1::Builder::new();
        h1.timer(TokioTimer::new())
            .header_read_timeout(header_timeout)
            .writev(true)
            .pipeline_flush(self.h1_pipeline_flush);
        if let Some(n) = self.h1_max_buf {
            h1.max_buf_size(n);
        }
        if let Some(n) = self.h1_max_headers {
            h1.max_headers(n);
        }
        h1
    }

    /// Standalone HTTP/2 connection builder used after timed protocol
    /// detection or ALPN `h2` negotiation.
    pub fn http2_builder(&self) -> hyper::server::conn::http2::Builder<TokioExecutor> {
        let mut h2 = hyper::server::conn::http2::Builder::new(TokioExecutor::new());
        h2.timer(TokioTimer::new()).keep_alive_interval(
            (self.h2_ping_secs > 0).then_some(Duration::from_secs(self.h2_ping_secs)),
        );
        if let Some(n) = self.h2_stream_window {
            h2.initial_stream_window_size(n);
        }
        if let Some(n) = self.h2_conn_window {
            h2.initial_connection_window_size(n);
        }
        if self.h2_adaptive_window {
            h2.adaptive_window(true);
        }
        if let Some(n) = self.h2_max_streams {
            h2.max_concurrent_streams(n);
        }
        if let Some(n) = self.h2_max_frame {
            h2.max_frame_size(n);
        }
        if let Some(n) = self.h2_max_send_buf {
            h2.max_send_buf_size(n);
        }
        if let Some(n) = self.h2_max_header_list {
            h2.max_header_list_size(n);
        }
        h2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Tuning, String> {
        let mut t = Tuning::default();
        let mut it = args.iter().map(ToString::to_string);
        while let Some(name) = it.next() {
            let mut value = || it.next().ok_or_else(|| format!("{name} needs a value"));
            if !t.option(&name, &mut value)? {
                return Err(format!("unknown option: {name}"));
            }
        }
        Ok(t)
    }

    #[test]
    fn sizes_take_suffixes() {
        assert_eq!(parse_size("x", "4096"), Ok(4096));
        assert_eq!(parse_size("x", "64k"), Ok(64 << 10));
        assert_eq!(parse_size("x", "2M"), Ok(2 << 20));
        assert_eq!(parse_size("x", "1G"), Ok(1 << 30));
        assert!(parse_size("x", "").is_err());
        assert!(parse_size("x", "M").is_err());
        assert!(parse_size("x", "1.5M").is_err());
        assert!(parse_size("x", "99999999999999999999").is_err());
        assert!(parse_size("x", "17179869184G").is_err());
    }

    #[test]
    fn options_are_read() {
        let t = parse(&[
            "--h2-stream-window",
            "1M",
            "--h2-conn-window",
            "4M",
            "--h2-max-streams",
            "500",
            "--h2-max-frame",
            "64K",
            "--h2-ping",
            "0",
            "--h1-max-buf",
            "128K",
            "--h1-pipeline-flush",
            "--h2-adaptive-window",
        ])
        .unwrap();
        assert_eq!(t.h2_stream_window, Some(1 << 20));
        assert_eq!(t.h2_conn_window, Some(4 << 20));
        assert_eq!(t.h2_max_streams, Some(500));
        assert_eq!(t.h2_max_frame, Some(65_536));
        assert_eq!(t.h2_ping_secs, 0);
        assert_eq!(t.h1_max_buf, Some(131_072));
        assert!(t.h1_pipeline_flush && t.h2_adaptive_window);
        assert_eq!(parse(&[]).unwrap(), Tuning::default());
        assert_eq!(Tuning::default().h2_ping_secs, 30);
    }

    #[test]
    fn limits_the_protocols_forbid_are_refused() {
        assert!(parse(&["--h2-max-frame", "100"]).is_err());
        assert!(parse(&["--h2-max-frame", "16777216"]).is_err());
        assert!(parse(&["--h2-stream-window", "0"]).is_err());
        assert!(parse(&["--h2-stream-window", "2G"]).is_err());
        assert!(parse(&["--h2-max-streams", "0"]).is_err());
        assert!(parse(&["--h1-max-buf", "1000"]).is_err());
        assert!(parse(&["--h1-max-headers", "0"]).is_err());
        assert!(parse(&["--h2-ping"]).is_err());
        assert!(parse(&["--nope"]).is_err());
    }

    #[test]
    fn a_builder_is_made_from_any_options() {
        let t = parse(&[
            "--h2-stream-window",
            "1M",
            "--h2-max-frame",
            "32K",
            "--h1-max-buf",
            "64K",
            "--h2-max-send-buf",
            "256K",
            "--h2-max-header-list",
            "64K",
            "--h1-max-headers",
            "50",
        ])
        .unwrap();
        let builder = t.builder(Duration::from_secs(5));
        assert!(builder.is_http1_available() && builder.is_http2_available());
    }
}
